use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::{
    commands::bootstrap::{get_bootstrap_state, BootstrapState},
    providers::{
        codex::{browser, profiles::CodexProfiles},
        is_account_provider_id,
        opencode::workspaces::Workspace,
        provider_family, ProviderRefresh,
    },
    service::ProviderService,
    settings::{ProfileSource, SettingsService},
    storage::Storage,
    tray_presentation,
};

#[tauri::command]
pub async fn add_opencode_workspace(
    app: AppHandle,
    storage: State<'_, Arc<Storage>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    key: String,
    provider_id: Option<String>,
) -> Result<BootstrapState, String> {
    let db = storage.inner().clone();
    let key = zeroize::Zeroizing::new(key);
    let previous = provider_id
        .as_deref()
        .map(|id| {
            settings
                .registry()
                .runtime(id)
                .filter(|runtime| runtime.is_key_profile() && provider_family(id) == "opencode")
                .ok_or("Unknown OpenCode workspace.")
        })
        .transpose()?;
    let (workspace, reading, key) = tauri::async_runtime::spawn_blocking(move || {
        let workspace = Arc::new(Workspace::prepare(&db, key.trim(), provider_id.as_deref())?);
        let snapshot = workspace
            .check(key.trim())
            .map_err(|error| error.to_string())?;
        let reading = ProviderRefresh {
            snapshot,
            cache_identity: Some(workspace.identity.clone()),
            source: crate::models::SnapshotSource::Live,
            account_label: None,
            account: None,
        };
        Ok::<_, String>((workspace, reading, key))
    })
    .await
    .map_err(|_| "Could not verify the Go key.")??;
    {
        let _guard = settings.lock_command_mutation().await;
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
            if Workspace::prepare(&db, key.trim(), target)?.id != id {
                return Err("Workspace changed. Try again.".into());
            }
            let source = match &previous {
                Some(old) => {
                    ProfileSource::ReplaceKey(old.account_identity().ok_or("Unknown workspace.")?)
                }
                None => ProfileSource::SavedKey,
            };
            Workspace::change_key(&id, Some(key.trim()), || {
                service.change_profile(&id, &identity, Some((workspace, source, reading)))
            })
        })
        .await
        .map_err(|_| "Could not save the workspace.")??;
    }
    refresh_covered_opencode(&service, &settings).await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

async fn refresh_covered_opencode(service: &Arc<ProviderService>, settings: &SettingsService) {
    if service
        .state()
        .providers
        .get("opencode")
        .is_some_and(|s| s.covered)
        && settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == "opencode")
    {
        service.refresh("opencode", true).await;
    }
}

#[tauri::command]
pub async fn remove_opencode_workspace(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    {
        let _guard = settings.lock_command_mutation().await;
        if !settings.catalog().key_profile_ids.contains(&provider_id)
            || provider_family(&provider_id) != "opencode"
        {
            return Err("Unknown OpenCode workspace.".into());
        }
        let identity = settings
            .active_account_identity(&provider_id)
            .ok_or("Unknown workspace.")?;
        let service = service.inner().clone();
        tauri::async_runtime::spawn_blocking(move || {
            Workspace::change_key(&provider_id, None, || {
                service.change_profile(&provider_id, &identity, None)
            })
        })
        .await
        .map_err(|_| "Could not remove the workspace.")??;
    }
    refresh_covered_opencode(&service, &settings).await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(get_bootstrap_state(app, service, settings))
}

#[tauri::command]
pub fn cancel_account_sign_in(pending: State<'_, crate::providers::AccountSignIn>) {
    pending.cancel();
}

fn show_login(app: &AppHandle, url: &str, code: Option<&str>) -> bool {
    if let Some(code) = code {
        if app
            .emit_to(crate::window::MAIN_WINDOW, "account-device-code", code)
            .is_err()
        {
            return false;
        }
    }
    app.opener().open_url(url, None::<&str>).is_ok()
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
    let mut cancel = app.state::<crate::providers::AccountSignIn>().begin()?;
    let home = profiles.login_home()?;
    let Some(reading) = browser::sign_in(
        home.path(),
        &mut cancel,
        device_code.unwrap_or_default(),
        |url, code| show_login(&app, url, code),
    )
    .await
    .map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };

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
