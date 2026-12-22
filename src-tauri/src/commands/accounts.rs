use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::{
    commands::bootstrap::{get_bootstrap_state, BootstrapState},
    providers::{
        antigravity,
        api_key::ApiKeyStore,
        cli_login,
        codex::{browser, profiles::CodexProfiles},
        copilot::{
            accounts::Profile as CopilotProfile, login as github, organization::Organization,
        },
        cursor,
        devin::{accounts::Profile as DevinProfile, login as devin_login},
        grok, is_account_provider_id,
        key_profiles::KeyProfile,
        opencode::{login, workspaces::Workspace},
        provider_family, ProviderRefresh,
    },
    service::ProviderService,
    settings::{ProfileSource, SettingsService},
    storage::Storage,
    tray_presentation,
};

#[tauri::command]
pub async fn save_copilot_organization(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    organization: Option<String>,
    token: String,
    provider_id: Option<String>,
) -> Result<BootstrapState, String> {
    let token = zeroize::Zeroizing::new(token);
    let registry = settings.registry();
    let previous = provider_id
        .as_deref()
        .map(|id| {
            registry
                .runtime(id)
                .filter(|p| provider_family(id) == "copilot" && p.is_key_profile())
                .ok_or("Unknown organization.")
        })
        .transpose()?;
    let login = match (&previous, organization) {
        (None, Some(login)) => login,
        (Some(p), None) => p.billing_organization().ok_or("Unknown organization.")?,
        _ => return Err("Check the organization.".into()),
    };
    let db = app.state::<Arc<Storage>>().inner().clone();
    let (org, reading, token) = tauri::async_runtime::spawn_blocking(move || {
        let (org, reading) =
            Organization::connect(&db, &login, token.trim(), provider_id.as_deref())?;
        Ok::<_, String>((Arc::new(org), reading, token))
    })
    .await
    .map_err(|_| "Could not verify the GitHub token.")??;
    {
        let _credential = settings.lock_credential_mutation().await;
        let _guard = settings.lock_command_mutation().await;
        match (&previous, registry.runtime(&org.id)) {
            (None, None) if !registry.snapshot().has_profile("copilot", &org.identity) => {}
            (Some(old), Some(current)) if Arc::ptr_eq(old, &current) => {}
            _ => return Err("Organization changed. Try again.".into()),
        }
        let service = service.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            org.save_token(token.trim(), || {
                service.change_profile(
                    &org.id,
                    &org.identity,
                    Some((
                        org.clone(),
                        ProfileSource::GitHubOrganization(&org.login),
                        reading,
                    )),
                )
            })
        })
        .await
        .map_err(|_| "Could not save the GitHub token.")??;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub async fn list_copilot_logins(
    settings: State<'_, Arc<SettingsService>>,
) -> Result<Vec<String>, String> {
    if settings.get().hide_account_names {
        return Ok(Vec::new());
    }
    let names =
        tauri::async_runtime::spawn_blocking(crate::providers::copilot::accounts::saved_logins)
            .await
            .map_err(|_| "Could not list GitHub CLI accounts.")?;
    Ok(if settings.get().hide_account_names {
        Vec::new()
    } else {
        names
    })
}

#[tauri::command]
pub async fn add_copilot_account(
    app: AppHandle,
    storage: State<'_, Arc<Storage>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    login: String,
) -> Result<BootstrapState, String> {
    let db = storage.inner().clone();
    let catalog = settings.registry().snapshot();
    let (profile, reading) = tauri::async_runtime::spawn_blocking(move || {
        CopilotProfile::connect(&db, &login, &catalog)
    })
    .await
    .map_err(|_| "Could not verify the GitHub login.")??;
    let profile = Arc::new(profile);
    {
        let _guard = settings.lock_command_mutation().await;
        service.change_profile(
            &profile.id,
            &profile.identity,
            Some((
                profile.clone(),
                ProfileSource::GitHub(&profile.login),
                reading,
            )),
        )?;
    }
    // A first connection makes the previously anonymous automatic reading ambiguous.
    if settings
        .enabled_provider_ids()
        .iter()
        .any(|id| id == "copilot")
    {
        service.refresh("copilot", true).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub async fn link_devin_profile(
    app: AppHandle,
    storage: State<'_, Arc<Storage>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: Option<String>,
) -> Result<Option<BootstrapState>, String> {
    let previous = provider_id
        .as_deref()
        .map(|id| {
            settings
                .registry()
                .runtime(id)
                .filter(|p| {
                    p.is_connected_profile()
                        && !p.is_browser_profile()
                        && provider_family(id) == "devin"
                })
                .ok_or("Unknown Devin account.")
        })
        .transpose()?;
    let popup = app.state::<crate::popup::PopupDismissGuard>();
    let guard = popup.native_dialog();
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Choose a Devin CLI credentials.toml file")
        .add_filter("Devin CLI", &["toml"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    drop(guard);
    let db = storage.inner().clone();
    let expected = previous
        .as_ref()
        .and_then(|p| p.account_identity())
        .map(str::to_owned);
    let (profile, reading) = tauri::async_runtime::spawn_blocking(move || {
        DevinProfile::connect(
            &db,
            file.path(),
            provider_id.as_deref().zip(expected.as_deref()),
        )
    })
    .await
    .map_err(|_| "Could not verify the Devin login.")??;
    let profile = Arc::new(profile);
    {
        let _guard = settings.lock_command_mutation().await;
        match (&previous, settings.registry().runtime(&profile.id)) {
            (None, None) => {}
            (Some(old), Some(current)) if Arc::ptr_eq(old, &current) => {}
            _ => return Err("Account changed. Try again.".into()),
        }
        service.change_profile(
            &profile.id,
            &profile.identity,
            Some((
                profile.clone(),
                ProfileSource::File(profile.path.as_deref().ok_or("Missing credentials path.")?),
                reading,
            )),
        )?;
    }
    if previous.is_none()
        && settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == "devin")
    {
        service.refresh("devin", true).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app, service, settings)))
}

#[tauri::command]
pub async fn sign_in_cli(
    family: String,
    use_code: Option<bool>,
    host: Option<String>,
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: Option<String>,
) -> Result<Option<BootstrapState>, String> {
    let previous = provider_id
        .as_deref()
        .map(|id| {
            settings
                .registry()
                .runtime(id)
                .filter(|p| provider_family(id) == family && p.is_browser_profile())
                .ok_or("Unknown linked account.")
        })
        .transpose()?;
    let expected = previous
        .as_ref()
        .and_then(|p| p.account_identity())
        .map(str::to_owned);
    let popup = app.state::<crate::popup::PopupDismissGuard>();
    let _dialog = popup.native_dialog();
    let (mut cancel, link) = app.state::<crate::providers::AccountSignIn>().begin()?;
    let db = app.state::<Arc<Storage>>().inner().clone();
    let pricing = app
        .state::<Arc<crate::pricing::PricingStore>>()
        .inner()
        .clone();
    let use_code = use_code.unwrap_or_default();
    if use_code && !matches!(family.as_str(), "grok" | "antigravity") {
        return Err("Unknown code sign-in provider.".into());
    }
    let check = if use_code && family == "grok" {
        let session = tokio::select! {
            biased;
            _ = &mut cancel => return Ok(None),
            result = grok::device::sign_in(|url, code| show_login(&app, &link, url, Some(code))) => result?,
        };
        tauri::async_runtime::spawn_blocking(move || {
            grok::profiles::device_login(db, pricing, session, expected.as_deref())
        })
    } else if family == "copilot" {
        let domain = github::domain(host.as_deref(), expected.as_deref())?;
        let token = tokio::select! {
            biased;
            _ = &mut cancel => return Ok(None),
            result = github::sign_in(&domain, |url, code| show_login(&app, &link, url, Some(code))) => result?,
        };
        let catalog = settings.registry().snapshot();
        tauri::async_runtime::spawn_blocking(move || {
            CopilotProfile::device_login(&db, &domain, token, expected.as_deref(), &catalog)
        })
    } else if family == "devin" && !cli_login::has_devin_cli() {
        let auth = tokio::select! {
            biased;
            _ = &mut cancel => return Ok(None),
            result = devin_login::sign_in(|url| show_login(&app, &link, url, None)) => result?,
        };
        tauri::async_runtime::spawn_blocking(move || {
            DevinProfile::browser_login(&db, auth, expected.as_deref())
        })
    } else if family == "cursor" {
        let token = tokio::select! {
            biased;
            _ = &mut cancel => return Ok(None),
            result = cursor::login::sign_in(|url| show_login(&app, &link, url, None)) => result?,
        };
        tauri::async_runtime::spawn_blocking(move || {
            cursor::CursorProvider::new(pricing)
                .map_err(|e| e.to_string())?
                .connect(&db, token, expected.as_deref())
        })
    } else {
        let home = if use_code {
            antigravity::code::login(&mut cancel, |url| {
                let code = app
                    .state::<crate::providers::AccountSignIn>()
                    .request_code(&link)?;
                show_login(&app, &link, url, None).then_some(code)
            })
            .await?
        } else {
            cli_login::login(&family, &mut cancel).await?
        };
        let Some(home) = home else {
            return Ok(None);
        };
        let expected_family = family.clone();
        tauri::async_runtime::spawn_blocking(move || {
            cli_login::prepare(
                &expected_family,
                &db,
                &pricing,
                home.path(),
                expected.as_deref(),
            )
        })
    };
    drop(link);
    let (profile, reading, session) = tokio::select! {
        biased;
        _ = &mut cancel => return Ok(None),
        result = check => result.map_err(|_| "Could not verify the new login.")??,
    };
    {
        let _guard = settings.lock_command_mutation().await;
        if cancel.try_recv().is_ok() {
            return Ok(None);
        }
        let id = reading.snapshot.provider_id.clone();
        match (&previous, settings.registry().runtime(&id)) {
            (None, None) => {}
            (None, Some(_)) => return Err("This account is already connected.".into()),
            (Some(old), Some(current)) if Arc::ptr_eq(old, &current) => {}
            _ => return Err("Account changed. Try again.".into()),
        }
        let service = service.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let identity = reading
                .cache_identity
                .clone()
                .ok_or("Unknown linked account.")?;
            let login = reading.account_label.clone();
            let source = if provider_family(&id) == "copilot" {
                ProfileSource::GitHub(login.as_deref().ok_or("Missing GitHub account.")?)
            } else {
                ProfileSource::CliLogin
            };
            cli_login::change(&id, Some(&session), || {
                service.change_profile(&id, &identity, Some((profile, source, reading)))
            })
        })
        .await
        .map_err(|_| "Could not save the new session.")??;
    }
    if previous.is_none()
        && family != "antigravity"
        && settings.enabled_provider_ids().contains(&family)
    {
        service.refresh(&family, true).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app.clone(), service, settings)))
}

#[tauri::command]
pub async fn remove_linked_account(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    let family = provider_family(&provider_id);
    if !matches!(
        family,
        "copilot" | "devin" | "antigravity" | "grok" | "cursor"
    ) || !is_account_provider_id(&provider_id)
    {
        return Err("Unknown linked account.".into());
    }
    {
        let _guard = settings.lock_command_mutation().await;
        if settings.catalog().key_profile_ids.contains(&provider_id)
            || (matches!(family, "grok" | "cursor")
                && !settings
                    .catalog()
                    .browser_profile_ids
                    .contains(&provider_id))
        {
            return Err("Unknown linked account.".into());
        }
        let identity = settings
            .active_account_identity(&provider_id)
            .ok_or("Unknown account.")?;
        if settings
            .catalog()
            .browser_profile_ids
            .contains(&provider_id)
        {
            let service = service.inner().clone();
            let id = provider_id.clone();
            tauri::async_runtime::spawn_blocking(move || {
                cli_login::change(&id, None, || service.change_profile(&id, &identity, None))
            })
            .await
            .map_err(|_| "Could not remove the saved session.")??;
        } else {
            service.change_profile(&provider_id, &identity, None)?;
        }
    }
    if family != "antigravity" {
        refresh_covered_default(&service, &settings, family).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

// A key pasted into both fields must never become a plain-text account name.
fn initial_key_name(name: Option<&str>, key: &str) -> Option<String> {
    let name = name?.trim().chars().take(48).collect::<String>();
    let key = key.trim();
    if name.is_empty()
        || name.contains(key)
        || (name.chars().count() == 48 && key.starts_with(&name))
    {
        return None;
    }
    Some(name)
}

#[tauri::command]
pub async fn add_opencode_workspace(
    app: AppHandle,
    storage: State<'_, Arc<Storage>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    key: Option<String>,
    provider_id: Option<String>,
    name: Option<String>,
) -> Result<Option<BootstrapState>, String> {
    let db = storage.inner().clone();
    let key = key.map(zeroize::Zeroizing::new);
    let name = key
        .as_ref()
        .and_then(|key| initial_key_name(name.as_deref(), key));
    let previous = provider_id
        .as_deref()
        .map(|id| {
            settings
                .registry()
                .runtime(id)
                .filter(|runtime| {
                    runtime.is_key_profile()
                        && provider_family(id) == "opencode"
                        && (key.is_none() || !runtime.is_browser_profile())
                })
                .ok_or("Unknown OpenCode workspace.")
        })
        .transpose()?;
    let popup = app.state::<crate::popup::PopupDismissGuard>();
    let _dialog = key.is_none().then(|| popup.native_dialog());
    let mut cancel = None;
    let credential = if let Some(key) = key {
        WorkspaceLogin::Key(key)
    } else {
        let (mut receiver, link) = app.state::<crate::providers::AccountSignIn>().begin()?;
        let Some(session) = login::sign_in(&mut receiver, |url, code| {
            show_login(&app, &link, url, Some(code))
        })
        .await?
        else {
            return Ok(None);
        };
        cancel = Some(receiver);
        WorkspaceLogin::Console(session)
    };
    let previous_key = previous
        .as_ref()
        .filter(|p| !p.is_browser_profile())
        .map(|p| {
            p.account_identity()
                .map(str::to_owned)
                .ok_or("Unknown workspace.")
        })
        .transpose()?;
    let verification = tauri::async_runtime::spawn_blocking(move || {
        let workspace = Arc::new(credential.prepare(&db, provider_id.as_deref())?);
        let reading = match &credential {
            WorkspaceLogin::Console(session) => workspace
                .verify_console(session, previous_key.as_deref())
                .map_err(|e| e.to_string())?,
            WorkspaceLogin::Key(key) => ProviderRefresh {
                snapshot: workspace.check(key.trim()).map_err(|e| e.to_string())?,
                cache_identity: Some(workspace.identity.clone()),
                source: crate::models::SnapshotSource::Live,
                account_label: None,
                account: None,
            },
        };
        Ok::<_, String>((workspace, reading, credential))
    });
    {
        let Some(((workspace, reading, credential), _guard)) =
            before_workspace_commit(cancel, async {
                let verified = verification
                    .await
                    .map_err(|_| "Could not verify the OpenCode workspace.")??;
                Ok((verified, settings.lock_command_mutation().await))
            })
            .await?
        else {
            return Ok(None);
        };
        let id = workspace.id.clone();
        let identity = workspace.identity.clone();
        // The workspace may have been removed or edited during the network read.
        match (&previous, settings.registry().runtime(&id)) {
            (None, None) => {}
            (Some(old), Some(current)) if Arc::ptr_eq(old, &current) => {}
            _ => return Err("Workspace changed. Try again.".into()),
        }
        let service = service.inner().clone();
        let db = storage.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let target = previous.as_ref().map(|_| id.as_str());
            if credential.prepare(&db, target)?.id != id {
                return Err("Workspace changed. Try again.".into());
            }
            let key = match credential {
                WorkspaceLogin::Key(key) => key,
                WorkspaceLogin::Console(session) => session.encode()?,
            };
            let source = match &previous {
                Some(old) => {
                    ProfileSource::ReplaceKey(old.account_identity().ok_or("Unknown workspace.")?)
                }
                None => ProfileSource::SavedKey(name.as_deref()),
            };
            Workspace::change_key(&id, Some(key.trim()), || {
                service.change_profile(&id, &identity, Some((workspace, source, reading)))
            })
        })
        .await
        .map_err(|_| "Could not save the workspace.")??;
    }
    refresh_covered_default(&service, &settings, "opencode").await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app.clone(), service, settings)))
}

// The blocking network read may finish after cancellation. Only this task
// may commit its result, and only after it has acquired the settings lock.
async fn before_workspace_commit<T>(
    cancel: Option<tokio::sync::oneshot::Receiver<()>>,
    check: impl std::future::Future<Output = Result<T, String>>,
) -> Result<Option<T>, String> {
    let Some(mut cancel) = cancel else {
        return check.await.map(Some);
    };
    let result = tokio::select! {
        biased;
        _ = &mut cancel => return Ok(None),
        result = check => result,
    };
    // An accepted cancellation must win even if it arrived with the result.
    cancel.close();
    if cancel.try_recv().is_ok() {
        return Ok(None);
    }
    result.map(Some)
}

enum WorkspaceLogin {
    Key(zeroize::Zeroizing<String>),
    Console(login::Session),
}

impl WorkspaceLogin {
    fn prepare(&self, storage: &Storage, target: Option<&str>) -> Result<Workspace, String> {
        match self {
            Self::Key(key) => Workspace::prepare(storage, key.trim(), target),
            Self::Console(session) => Workspace::for_session(storage, session, target),
        }
    }
}

async fn refresh_covered_default(
    service: &Arc<ProviderService>,
    settings: &SettingsService,
    family: &str,
) {
    if service
        .state()
        .providers
        .get(family)
        .is_some_and(|s| s.covered)
        && settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == family)
    {
        service.refresh(family, true).await;
    }
}

#[tauri::command]
pub async fn save_key_profile(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    family: String,
    provider_id: Option<String>,
    key: String,
    name: Option<String>,
) -> Result<BootstrapState, String> {
    let storage = app.state::<Arc<Storage>>();
    let key = zeroize::Zeroizing::new(key);
    let name = initial_key_name(name.as_deref(), &key);
    let registry = settings.registry();
    let primary = registry
        .runtime(&family)
        .filter(|p| p.key_source().is_some())
        .ok_or("Unknown API key provider.")?;
    let previous = provider_id
        .as_deref()
        .map(|id| {
            registry
                .runtime(id)
                .filter(|p| p.is_key_profile() && provider_family(id) == family)
                .ok_or("Unknown account.")
        })
        .transpose()?;
    // Keep the network request outside both mutation locks.
    let db = storage.inner().clone();
    let (profile, reading, primary, key) = tauri::async_runtime::spawn_blocking(move || {
        let profile = Arc::new(KeyProfile::prepare(
            &db,
            primary.clone(),
            key.trim(),
            provider_id.as_deref(),
        )?);
        let reading = profile.verify(key.trim())?;
        Ok::<_, String>((profile, reading, primary, key))
    })
    .await
    .map_err(|_| "Could not verify the API key.")??;
    {
        let _credential = settings.lock_credential_mutation().await;
        let _guard = settings.lock_command_mutation().await;
        match (&previous, registry.runtime(&profile.id)) {
            (None, None) => {}
            (Some(old), Some(current)) if Arc::ptr_eq(old, &current) => {}
            _ => return Err("Account changed. Try again.".into()),
        }
        let db = storage.inner().clone();
        let service = service.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let target = previous.as_ref().map(|_| profile.id.as_str());
            if KeyProfile::prepare(&db, primary, key.trim(), target)?.id != profile.id {
                return Err("Account changed. Try again.".into());
            }
            let source = match &previous {
                Some(old) => {
                    ProfileSource::ReplaceKey(old.account_identity().ok_or("Unknown account.")?)
                }
                None => ProfileSource::SavedKey(name.as_deref()),
            };
            profile.change_key(key.trim(), || {
                service.change_profile(
                    &profile.id,
                    &profile.identity,
                    Some((profile.clone(), source, reading)),
                )
            })
        })
        .await
        .map_err(|_| "Could not save the API key.")??;
    }
    refresh_covered_default(&service, &settings, &family).await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub async fn remove_key_profile(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    let family = provider_family(&provider_id).to_owned();
    {
        let _credential = settings.lock_credential_mutation().await;
        let _guard = settings.lock_command_mutation().await;
        if !settings.catalog().key_profile_ids.contains(&provider_id) {
            return Err("Unknown account.".into());
        }
        let identity = settings
            .active_account_identity(&provider_id)
            .ok_or("Unknown account.")?;
        let service = service.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            let commit = || service.change_profile(&provider_id, &identity, None);
            if provider_family(&provider_id) == "opencode" {
                Workspace::change_key(&provider_id, None, commit)
            } else {
                ApiKeyStore::new_with_sources(&provider_id, &[], &[]).change_with(None, commit)
            }
        })
        .await
        .map_err(|_| "Could not remove the account.")??;
    }
    // A billing token never covers a personal GitHub login.
    if family != "copilot" {
        refresh_covered_default(&service, &settings, &family).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub fn cancel_account_sign_in(pending: State<'_, crate::providers::AccountSignIn>) -> bool {
    pending.cancel()
}

#[tauri::command]
pub fn submit_sign_in_code(
    window: tauri::WebviewWindow,
    pending: State<'_, crate::providers::AccountSignIn>,
    id: String,
    code: String,
) -> Result<(), String> {
    let code = zeroize::Zeroizing::new(code);
    if window.label() != crate::window::MAIN_WINDOW || !antigravity::code::valid_code(&code) {
        return Err("Invalid sign-in code.".into());
    }
    pending
        .submit_code(&id, code)
        .ok_or_else(|| "This sign-in has ended.".into())
}

fn show_login(
    app: &AppHandle,
    link: &crate::providers::SignInLink,
    url: &str,
    code: Option<&str>,
) -> bool {
    if link
        .url
        .set(zeroize::Zeroizing::new(url.to_owned()))
        .is_err()
    {
        return false;
    }
    let opened = app.opener().open_url(url, None::<&str>).is_ok();
    app.emit_to(
        crate::window::MAIN_WINDOW,
        "account-login-prompt",
        serde_json::json!({
            "id": link.id, "code": code, "opened": opened,
        }),
    )
    .is_ok()
}

// Only the active provider can supply the URL. The webview passes an attempt ID.
#[tauri::command]
pub fn account_sign_in_link(
    window: tauri::WebviewWindow,
    pending: State<'_, crate::providers::AccountSignIn>,
    id: String,
    open: bool,
) -> Result<Option<String>, String> {
    if window.label() != crate::window::MAIN_WINDOW {
        return Err("Sign-in unavailable.".into());
    }
    let link = pending.link(&id).ok_or("This sign-in has ended.")?;
    let url = link.url.get().ok_or("This sign-in has ended.")?;
    if open {
        window
            .opener()
            .open_url(url.as_str(), None::<&str>)
            .map_err(|_| "Could not open your browser. Copy the link instead.")?;
        Ok(None)
    } else {
        Ok(Some(url.to_string()))
    }
}

#[tauri::command]
pub async fn sign_in_codex(
    app: AppHandle,
    popup: State<'_, crate::popup::PopupDismissGuard>,
    profiles: State<'_, Arc<CodexProfiles>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: Option<String>,
    device_code: Option<bool>,
) -> Result<Option<BootstrapState>, String> {
    let _dialog = popup.native_dialog();
    let (mut cancel, link) = app.state::<crate::providers::AccountSignIn>().begin()?;
    let home = profiles.login_home()?;
    let Some(reading) = browser::sign_in(
        home.path(),
        &mut cancel,
        device_code.unwrap_or_default(),
        |url, code| show_login(&app, &link, url, code),
    )
    .await
    .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };

    drop(link);
    // Commit only after verifying the new session. A failed reconnect must
    // leave the old session, card, pins and history intact.
    let saved = {
        let _scan = service.history_scan.lock().await;
        let _guard = settings.lock_command_mutation().await;
        (|| {
            if cancel.try_recv().is_ok() {
                return Ok(None);
            }
            let name = home
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("Invalid Codex folder.")?;
            let runtime = profiles.prepare_browser(&reading, name, provider_id.as_deref())?;
            let id = runtime.definition().id;
            let identity = reading.identity.clone();
            let old = profiles.browser_home(&id, &identity)?;
            service.change_profile(
                &id,
                &identity,
                Some((
                    runtime,
                    ProfileSource::Browser(name),
                    reading.into_refresh(&id),
                )),
            )?;
            profiles.summaries.clear(Some(&id));
            Ok::<_, String>(Some(old))
        })()
    };
    let mut warning = None;
    match saved {
        Ok(Some(previous)) => {
            let _ = home.keep();
            if let Some(path) = previous {
                if !browser::disconnect(&path).await {
                    warning = Some("Account reconnected. Codex could not confirm cleanup of the previous sign-in.");
                }
            }
        }
        other => {
            browser::disconnect(home.path()).await;
            return other.map(|_| None);
        }
    }
    service.refresh_shared_usage().await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(BootstrapState {
        account_warning: warning,
        ..get_bootstrap_state(app, service, settings)
    }))
}

#[tauri::command]
pub fn claude_statusline_settings() -> Result<String, String> {
    let executable = std::env::current_exe().map_err(|_| "OpenQuota path unavailable.")?;
    #[cfg(target_os = "linux")]
    let executable = std::env::var_os("APPIMAGE")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file())
        .unwrap_or(executable);
    let command = crate::providers::claude::statusline::setup_command(
        executable
            .to_str()
            .ok_or("OpenQuota path is not valid Unicode.")?,
        cfg!(windows),
    )
    .ok_or("This install path needs a custom status line command.")?;
    serde_json::to_string_pretty(&serde_json::json!({
        "statusLine": { "type": "command", "command": command }
    }))
    .map_err(|_| "Could not format the status line settings.".into())
}

#[tauri::command]
pub async fn launch_claude_profile(
    window: tauri::WebviewWindow,
    pending: State<'_, crate::providers::AccountSignIn>,
    settings: State<'_, Arc<SettingsService>>,
    id: String,
    open: bool,
) -> Result<Option<String>, String> {
    use crate::providers::claude::statusline;
    if window.label() != crate::window::MAIN_WINDOW {
        return Err("Profile unavailable.".into());
    }
    if let Some(link) = pending.link(&id) {
        return tauri::async_runtime::spawn_blocking(move || {
            let dir = link
                .claude_profile
                .get()
                .ok_or("Profile unavailable.")?
                .launch_path()?;
            #[cfg(windows)]
            if open {
                statusline::open_new_profile(dir, &claude_statusline_settings()?)?;
                return Ok(None);
            }
            Ok(Some(statusline::profile_command(dir)?))
        })
        .await
        .map_err(|_| "Could not prepare the Claude Code profile.")?;
    }
    if open || provider_family(&id) != "claude" {
        return Err("This setup has ended.".into());
    }
    let runtime = settings.registry().runtime(&id).ok_or("Unknown profile.")?;
    let dir = runtime
        .local_profile_directory()
        .ok_or("Unknown profile.")?;
    Ok(Some(statusline::profile_command(dir)?))
}

#[derive(serde::Deserialize, Clone, Copy)]
#[serde(rename_all = "camelCase")]
pub enum ClaudeSetup {
    SignIn,
    Create,
    ChooseEmpty,
}

#[tauri::command]
pub async fn link_local_profile(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    family: String,
    provider_id: Option<String>,
    setup: Option<ClaudeSetup>,
) -> Result<Option<BootstrapState>, String> {
    use crate::providers::claude;
    if setup.is_some() && (family != "claude" || provider_id.is_some()) {
        return Err("Choose a new Claude Code profile.".into());
    }
    let (family, title) = match family.as_str() {
        "claude" if setup.is_some() => (
            "claude",
            "Choose an empty folder for the new Claude Code settings.json",
        ),
        "claude" => ("claude", "Select a Claude Code configuration folder"),
        "cursor" => ("cursor", "Select a Cursor user data folder"),
        "grok" => ("grok", "Select a Grok home containing auth.json"),
        _ => return Err("Unknown profile type.".into()),
    };
    let previous = provider_id
        .as_ref()
        .map(|id| {
            settings
                .registry()
                .runtime(id)
                .filter(|p| {
                    p.is_local_profile() && !p.is_browser_profile() && provider_family(id) == family
                })
                .ok_or("Unknown local profile.")
        })
        .transpose()?;
    let mut attempt = if setup.is_some() {
        Some(app.state::<crate::providers::AccountSignIn>().begin()?)
    } else {
        None
    };
    let folder = if matches!(setup, Some(ClaudeSetup::Create | ClaudeSetup::SignIn)) {
        None
    } else {
        let popup = app.state::<crate::popup::PopupDismissGuard>();
        let _dialog = popup.native_dialog();
        let Some(folder) = rfd::AsyncFileDialog::new()
            .set_title(title)
            .pick_folder()
            .await
        else {
            return Ok(None);
        };
        Some(folder.path().to_owned())
    };
    // Only make a new browser profile permanent after the account transaction
    // succeeds. Existing and manually launched CLI folders are user-owned.
    let mut new_profile = None;
    let folder = if let (Some(ClaudeSetup::SignIn), Some((cancel, _))) = (setup, attempt.as_mut()) {
        let root = app
            .path()
            .home_dir()
            .map_err(|_| "Could not locate your home folder.")?;
        let Some(profile) =
            claude::login::sign_in(&root, &claude_statusline_settings()?, cancel).await?
        else {
            return Ok(None);
        };
        let path = profile.path.clone();
        new_profile = Some(profile);
        path
    } else if let Some((cancel, link)) = attempt.as_mut() {
        if cancel.try_recv().is_ok() {
            return Ok(None);
        }
        let app_handle = app.clone();
        let profile = tauri::async_runtime::spawn_blocking(move || {
            use claude::statusline::ProfileSetup;
            let settings = claude_statusline_settings()?;
            let Some(target) = folder else {
                let root = app_handle
                    .path()
                    .home_dir()
                    .map_err(|_| "Could not locate your home folder.")?;
                return Ok(ProfileSetup::automatic(root, settings));
            };
            let home = target
                .canonicalize()
                .map_err(|_| "Cannot read that folder.")?;
            claude::statusline::initialize(&home, &settings)?;
            Ok::<_, String>(ProfileSetup::Selected(home))
        })
        .await
        .map_err(|_| "Could not set up a Claude Code profile.")??;
        if cancel.try_recv().is_ok() {
            return Ok(None);
        }
        link.claude_profile
            .set(profile)
            .map_err(|_| "Profile already prepared.")?;
        #[cfg(windows)]
        let can_open = claude::statusline::installed_cli().is_some();
        #[cfg(not(windows))]
        let can_open = false;
        app.emit_to(
            crate::window::MAIN_WINDOW,
            "account-login-prompt",
            serde_json::json!({"id":link.id, "code":null,"opened":false,"canOpenClaude":can_open}),
        )
        .map_err(|_| "Could not show the Claude Code instructions.")?;
        let profile = link.claude_profile.get().ok_or("Profile unavailable.")?;
        if !claude::statusline::wait_for_report(profile, cancel).await? {
            return Ok(None);
        }
        profile
            .prepared_path()
            .ok_or("Profile unavailable.")?
            .to_owned()
    } else {
        folder.ok_or("Choose a profile folder.")?
    };
    let storage = app.state::<Arc<Storage>>().inner().clone();
    let pricing = app
        .state::<Arc<crate::pricing::PricingStore>>()
        .inner()
        .clone();
    let expected = new_profile
        .as_ref()
        .map(|p| p.identity.clone())
        .or_else(|| {
            previous
                .as_ref()
                .and_then(|profile| profile.account_identity())
                .map(str::to_owned)
        });
    let (home, runtime, reading) = tauri::async_runtime::spawn_blocking(move || {
        let home = folder
            .canonicalize()
            .map_err(|_| "Cannot read that folder.")?;
        let runtime = match family {
            "cursor" => cursor::profiles::prepare(&storage, pricing, &home)?,
            "grok" => grok::profiles::prepare(storage, pricing, &home)?,
            _ => claude::prepare_local_profile(storage, pricing, home.clone())?,
        };
        if expected.is_some() && expected.as_deref() != runtime.account_identity() {
            return Err("Select the same account to reconnect.".into());
        }
        let reading = runtime.refresh_for_service().map_err(|e| e.to_string())?;
        Ok::<_, String>((home, runtime, reading))
    })
    .await
    .map_err(|_| "Could not check that profile.")??;
    let id = runtime.definition().id;
    let identity = runtime
        .account_identity()
        .ok_or("Missing account identity.")?
        .to_owned();
    let path = home.to_str().ok_or("This folder path is not supported.")?;
    {
        let _guard = settings.lock_command_mutation().await;
        if let Some((cancel, link)) = attempt.as_mut() {
            if cancel.try_recv().is_ok() {
                return Ok(None);
            }
            let prepared = new_profile
                .as_ref()
                .map(|p| p.path.as_path())
                .or_else(|| link.claude_profile.get()?.prepared_path());
            if prepared != Some(home.as_path()) {
                return Err("The Claude Code folder changed. Try again.".into());
            }
        }
        match (previous, settings.registry().runtime(&id)) {
            (None, None) => {}
            (None, Some(_)) => return Err("This account is already connected.".into()),
            (Some(old), Some(current))
                if Arc::ptr_eq(&old, &current) && old.account_identity() == Some(&identity) => {}
            _ => return Err("Select the same account to reconnect.".into()),
        }
        if family == "claude" && !claude::local_profile_matches(&home, &identity) {
            return Err("Check your default Claude login and choose a separate profile.".into());
        }
        service.change_profile(
            &id,
            &identity,
            Some((runtime, ProfileSource::Folder(path), reading)),
        )?;
        if let Some(profile) = new_profile {
            let _ = profile.folder.keep();
        }
    }
    if matches!(family, "cursor" | "grok")
        && settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == family)
    {
        service.refresh(family, true).await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app, service, settings)))
}

#[tauri::command]
pub async fn remove_local_profile(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    {
        let _guard = settings.lock_command_mutation().await;
        let profile = settings
            .registry()
            .runtime(&provider_id)
            .filter(|p| {
                p.is_local_profile()
                    && !p.is_browser_profile()
                    && matches!(provider_family(&provider_id), "claude" | "cursor" | "grok")
            })
            .ok_or("Unknown local profile.")?;
        service.change_profile(
            &provider_id,
            profile
                .account_identity()
                .ok_or("Missing Claude identity.")?,
            None,
        )?;
    }
    refresh_covered_default(&service, &settings, provider_family(&provider_id)).await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub async fn add_codex_profile(
    app: AppHandle,
    popup: State<'_, crate::popup::PopupDismissGuard>,
    profiles: State<'_, Arc<CodexProfiles>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
) -> Result<Option<BootstrapState>, String> {
    let dialog = popup.native_dialog();
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("Select a Codex home containing auth.json")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    drop(dialog);
    let profiles = profiles.inner().clone();
    let (home, runtime, reading) = tauri::async_runtime::spawn_blocking(move || {
        let home = folder
            .path()
            .canonicalize()
            .map_err(|_| "Cannot read that folder.")?;
        let runtime = profiles.prepare(&home)?;
        let reading = runtime.refresh_for_service().map_err(|e| e.to_string())?;
        Ok::<_, String>((home, runtime, reading))
    })
    .await
    .map_err(|_| "Could not check that Codex profile.")??;
    let id = runtime.definition().id;
    let identity = runtime
        .account_identity()
        .ok_or("Missing Codex identity.")?
        .to_owned();
    let path = home.to_str().ok_or("This folder path is not supported.")?;
    {
        let _scan = service.history_scan.lock().await;
        let _guard = settings.lock_command_mutation().await;
        service.change_profile(
            &id,
            &identity,
            Some((runtime, ProfileSource::Folder(path), reading)),
        )?;
        app.state::<Arc<CodexProfiles>>().summaries.clear(Some(&id));
    }
    service.refresh_shared_usage().await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app, service, settings)))
}

#[tauri::command]
pub async fn remove_codex_profile(
    app: AppHandle,
    profiles: State<'_, Arc<CodexProfiles>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    if provider_family(&provider_id) != "codex" || !is_account_provider_id(&provider_id) {
        return Err("Only a connected Codex profile can be removed.".into());
    }
    let previous = {
        let _scan = service.history_scan.lock().await;
        let _guard = settings.lock_command_mutation().await;
        let identity = settings
            .active_account_identity(&provider_id)
            .ok_or("Unknown account.")?;
        let previous = profiles.browser_home(&provider_id, &identity)?;
        service.change_profile(&provider_id, &identity, None)?;
        profiles.summaries.clear(Some(&provider_id));
        previous
    };
    let warning = match previous {
        Some(path) if !browser::disconnect(&path).await => {
            Some("Account removed. Codex could not confirm sign-out and cleanup on this device.")
        }
        _ => None,
    };
    if service
        .state()
        .providers
        .get("codex")
        .is_some_and(|s| s.covered)
        && settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == "codex")
    {
        service.refresh("codex", true).await;
        service.refresh_shared_usage().await;
    } else {
        service.refresh_family_history("codex").await;
    }
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(BootstrapState {
        account_warning: warning,
        ..get_bootstrap_state(app, service, settings)
    })
}

#[cfg(test)]
mod tests {
    use super::{before_workspace_commit, initial_key_name};
    use crate::providers::AccountSignIn;

    #[test]
    fn cancelling_a_pending_workspace_check_releases_the_attempt_without_waiting_for_io() {
        tauri::async_runtime::block_on(async {
            let pending = AccountSignIn::default();
            let (cancel, _link) = pending.begin().unwrap();
            let (finish, verification) = tokio::sync::oneshot::channel::<()>();
            let check = before_workspace_commit(Some(cancel), async {
                assert!(pending.cancel());
                verification.await.map_err(|_| "check failed".to_string())
            });
            let result = tokio::time::timeout(std::time::Duration::from_secs(1), check)
                .await
                .unwrap();
            assert_eq!(result, Ok(None));
            assert!(finish.send(()).is_err());
            assert!(pending.begin().is_ok());
        });
    }

    #[test]
    fn workspace_cancellation_wins_until_the_commit_boundary() {
        tauri::async_runtime::block_on(async {
            let pending = AccountSignIn::default();
            for result in [Ok("ready"), Err("late error".to_string())] {
                let (cancel, _link) = pending.begin().unwrap();
                let checked = before_workspace_commit(Some(cancel), async {
                    assert!(pending.cancel());
                    result
                })
                .await;
                assert_eq!(checked, Ok(None));
            }
            let (cancel, _link) = pending.begin().unwrap();
            assert_eq!(
                before_workspace_commit(Some(cancel), async { Ok("ready") }).await,
                Ok(Some("ready"))
            );
            assert!(!pending.cancel());
            assert_eq!(
                before_workspace_commit(None, async { Ok("key") }).await,
                Ok(Some("key"))
            );
        });
    }

    #[test]
    fn account_name_excludes_the_key_even_if_the_field_truncated_it() {
        let key = "k".repeat(70);
        for name in [None, Some("  "), Some(key.as_str()), Some(&key[..48])] {
            assert_eq!(initial_key_name(name, &key), None);
        }
        assert_eq!(
            initial_key_name(Some("Team: sample-key"), "sample-key"),
            None
        );
        assert_eq!(
            initial_key_name(Some("  Work  "), &key).as_deref(),
            Some("Work")
        );
    }
}
