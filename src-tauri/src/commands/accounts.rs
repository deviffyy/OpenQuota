use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::{
    commands::bootstrap::{get_bootstrap_state, BootstrapState},
    providers::{codex::profiles::CodexProfiles, is_account_provider_id, provider_family},
    service::ProviderService,
    settings::SettingsService,
    tray_presentation,
};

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
        service.change_profile(&id, &identity, Some((runtime, path, reading)))?;
    }
    service.refresh_shared_usage().await;
    tray_presentation::update(&app, &service.state(), &settings.get(), settings.registry());
    Ok(Some(get_bootstrap_state(app, service, settings)))
}

#[tauri::command]
pub async fn remove_codex_profile(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    if provider_family(&provider_id) != "codex" || !is_account_provider_id(&provider_id) {
        return Err("Only a connected Codex profile can be removed.".into());
    }
    {
        let _scan = service.history_scan.lock().await;
        let _guard = settings.lock_command_mutation().await;
        let identity = settings
            .active_account_identity(&provider_id)
            .ok_or("Unknown account.")?;
        service.change_profile(&provider_id, &identity, None)?;
    }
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
    Ok(get_bootstrap_state(app, service, settings))
}
