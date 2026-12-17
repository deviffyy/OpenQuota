use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use crate::{
    apply_shortcut_change, autostart_is_enabled, child_process,
    desktop_integration::DesktopIntegration,
    models::{AppSettings, SettingsViewState},
    notifications::{finish_refresh, permission as notification_permission},
    pacing::NotificationEvaluator,
    providers::{detect_local_credentials, ProviderRegistry},
    service::ProviderService,
    set_autostart,
    settings::{CredentialDetectionPlan, SettingsService},
    tray_presentation,
    window::PanelResizeSession,
};

#[derive(Clone, Copy)]
enum SettingsSaveMode {
    Normal { launch_at_login_changed: bool },
    ResetAll,
}

impl SettingsSaveMode {
    fn reconcile_autostart(self, settings: &mut AppSettings, current: bool) -> bool {
        // The installer can remove the startup entry while keeping the settings database.
        // Only a deliberate toggle or a full reset should change the system setting.
        if let Self::Normal {
            launch_at_login_changed: false,
        } = self
        {
            settings.launch_at_login = current;
        }
        settings.launch_at_login != current
    }
}

#[tauri::command]
pub fn get_app_settings(
    app: AppHandle,
    settings: State<'_, Arc<SettingsService>>,
) -> SettingsViewState {
    settings_view_state(&app, &settings)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn save_app_settings(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings_service: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    settings: AppSettings,
    expected_settings_revision: u64,
    expected_account_revision: u64,
    launch_at_login_changed: bool,
) -> Result<SettingsViewState, String> {
    let (state, _, _) = save_app_settings_inner(
        app,
        service.inner().clone(),
        settings_service.inner().clone(),
        notifications.inner().clone(),
        settings,
        expected_settings_revision,
        expected_account_revision,
        SettingsSaveMode::Normal {
            launch_at_login_changed,
        },
    )
    .await?;
    Ok(state)
}

#[allow(clippy::too_many_arguments)]
async fn save_app_settings_inner(
    app: AppHandle,
    service: Arc<ProviderService>,
    settings_service: Arc<SettingsService>,
    notifications: Arc<NotificationEvaluator>,
    mut settings: AppSettings,
    expected_settings_revision: u64,
    expected_account_revision: u64,
    mode: SettingsSaveMode,
) -> Result<(SettingsViewState, Vec<String>, CredentialDetectionPlan), String> {
    let command_guard = settings_service.lock_command_mutation().await;
    let previous = settings_service.get();
    let next_shortcut = settings.global_shortcut.clone();
    let previous_autostart = autostart_is_enabled(&app).unwrap_or(previous.launch_at_login);
    let autostart_changed = mode.reconcile_autostart(&mut settings, previous_autostart);
    let window_mode_changed = previous.window_mode != settings.window_mode;
    apply_shortcut_change(
        &app,
        previous.global_shortcut.as_deref(),
        settings.global_shortcut.as_deref(),
    )?;
    if autostart_changed {
        if let Err(error) = set_autostart(&app, settings.launch_at_login) {
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err(error);
        }
    }
    if window_mode_changed {
        let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) else {
            if autostart_changed {
                let _ = set_autostart(&app, previous_autostart);
            }
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err("OpenQuota window is unavailable.".to_owned());
        };
        if let Err(error) = crate::window::apply_window_mode(&window, settings.window_mode, true) {
            if autostart_changed {
                let _ = set_autostart(&app, previous_autostart);
            }
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err(error);
        }
    }
    let persisted = match mode {
        SettingsSaveMode::Normal { .. } => settings_service.update_from_view(
            settings,
            expected_settings_revision,
            expected_account_revision,
        ),
        SettingsSaveMode::ResetAll => settings_service.reset_all_from_view(
            settings,
            expected_settings_revision,
            expected_account_revision,
        ),
    };
    let updated = match persisted {
        Ok(settings) => settings,
        Err(error) => {
            crate::app_error!("config", "settings could not be persisted");
            if autostart_changed {
                let _ = set_autostart(&app, previous_autostart);
            }
            let _ = apply_shortcut_change(
                &app,
                next_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            if window_mode_changed {
                if let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) {
                    let _ = crate::window::apply_window_mode(&window, previous.window_mode, false);
                }
            }
            return Err(error);
        }
    };
    if previous.log_level != updated.log_level {
        crate::logging::set_level(updated.log_level);
        crate::app_info!(
            "config",
            "log level changed to {}",
            updated.log_level.log_label()
        );
    }
    if previous.theme != updated.theme {
        if let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) {
            if crate::window::apply_panel_surface(&window, updated.theme).is_err() {
                crate::app_warn!("window", "panel surface theme could not be applied");
            }
        }
    }
    crate::app_debug!("config", "application settings persisted");
    tray_presentation::update(
        &app,
        &service.state(),
        &updated,
        settings_service.registry(),
    );
    let _ = app.emit(
        "settings-state",
        settings_view_state(&app, &settings_service),
    );

    let newly_enabled = newly_enabled_provider_ids(&previous, &updated);
    let credential_detection_plan = settings_service.reset_detection_plan();
    drop(command_guard);
    if matches!(mode, SettingsSaveMode::Normal { .. }) && !newly_enabled.is_empty() {
        let progress_app = app.clone();
        service
            .refresh_enabled_with_progress(
                &newly_enabled,
                crate::service::RefreshReason::ProviderEnabled,
                move |state| {
                    let _ = progress_app.emit("usage-state", state);
                },
            )
            .await;
        let state = service.state();
        let _ = app.emit("usage-state", &state);
        finish_refresh(&app, &state, &settings_service, &notifications);
    } else if !settings_service
        .registry()
        .snapshot()
        .catalog()
        .profile_provider_ids
        .is_empty()
        && !newly_enabled_provider_ids(&updated, &previous).is_empty()
    {
        service.refresh_shared_usage().await;
        let _ = app.emit("usage-state", service.state());
    }
    Ok((
        settings_view_state(&app, &settings_service),
        newly_enabled,
        credential_detection_plan,
    ))
}

#[tauri::command]
pub async fn reset_customization(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "reset all customization requested");
    let command_guard = settings.lock_command_mutation().await;
    let previous = settings.get();
    let mut next = previous.clone();
    let detected_before_reset = next
        .providers
        .iter()
        .filter(|provider| provider.detected)
        .map(|provider| provider.id.clone())
        .collect::<HashSet<_>>();
    next.providers = settings.default_settings(&detected_before_reset).providers;
    next.detection_notice_dismissed = false;
    let next =
        settings.update_from_view(next, expected_settings_revision, expected_account_revision)?;
    let newly_enabled = newly_enabled_provider_ids(&previous, &next);
    let credential_detection_plan = settings.reset_detection_plan();
    tray_presentation::update(&app, &service.state(), &next, settings.registry());
    let state = settings_view_state(&app, &settings);
    let _ = app.emit("settings-state", &state);
    drop(command_guard);
    spawn_provider_reseed(
        app,
        registry.inner().clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        credential_detection_plan,
        newly_enabled,
    );
    Ok(state)
}

#[tauri::command]
pub async fn reset_all_settings(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "reset all settings requested");
    let panel = app.state::<Arc<PanelResizeSession>>().inner().clone();
    let panel_reset = panel.begin_automatic_reset()?;
    let defaults = settings.reset_defaults();

    let result = save_app_settings_inner(
        app.clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        defaults,
        expected_settings_revision,
        expected_account_revision,
        SettingsSaveMode::ResetAll,
    )
    .await;
    let (state, newly_enabled, credential_detection_plan) = match result {
        Ok(result) => result,
        Err(error) => {
            if let Err(rollback_error) = panel.rollback_automatic_reset(panel_reset) {
                crate::app_error!(
                    "config",
                    "panel state could not be restored after reset failure"
                );
                return Err(format!("{error} {rollback_error}"));
            }
            return Err(error);
        }
    };

    spawn_provider_reseed(
        app,
        registry.inner().clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        credential_detection_plan,
        newly_enabled,
    );
    Ok(state)
}

fn spawn_provider_reseed(
    app: AppHandle,
    registry: Arc<ProviderRegistry>,
    service: Arc<ProviderService>,
    settings: Arc<SettingsService>,
    notifications: Arc<NotificationEvaluator>,
    plan: CredentialDetectionPlan,
    mut refresh_provider_ids: Vec<String>,
) {
    tauri::async_runtime::spawn(async move {
        let detected = detect_local_credentials(registry, plan.provider_ids()).await;
        let command_guard = settings.lock_command_mutation().await;
        let outcome = match settings.apply_credential_detection(&plan, &detected) {
            Ok(outcome) => Some(outcome),
            Err(_) => {
                crate::app_warn!(
                    "config",
                    "provider detection after reset could not be saved"
                );
                None
            }
        };
        if let Some(outcome) = outcome {
            tray_presentation::update(
                &app,
                &service.state(),
                &outcome.settings,
                settings.registry(),
            );
            let _ = app.emit("settings-state", settings_view_state(&app, &settings));
            for provider_id in outcome.newly_enabled_provider_ids {
                if !refresh_provider_ids.contains(&provider_id) {
                    refresh_provider_ids.push(provider_id);
                }
            }
        }
        drop(command_guard);
        let enabled = settings
            .enabled_provider_ids()
            .into_iter()
            .collect::<HashSet<_>>();
        refresh_provider_ids.retain(|provider_id| enabled.contains(provider_id));
        if refresh_provider_ids.is_empty() {
            return;
        }
        let progress_app = app.clone();
        let usage_state = service
            .refresh_enabled_with_progress(
                &refresh_provider_ids,
                crate::service::RefreshReason::ProviderEnabled,
                move |state| {
                    let _ = progress_app.emit("usage-state", state);
                },
            )
            .await;
        let _ = app.emit("usage-state", &usage_state);
        finish_refresh(&app, &usage_state, &settings, &notifications);
        let _ = app.emit("settings-state", settings_view_state(&app, &settings));
    });
}

fn newly_enabled_provider_ids(previous: &AppSettings, next: &AppSettings) -> Vec<String> {
    next.providers
        .iter()
        .filter(|provider| {
            provider.enabled
                && !previous
                    .providers
                    .iter()
                    .any(|old| old.id == provider.id && old.enabled)
        })
        .map(|provider| provider.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{newly_enabled_provider_ids, SettingsSaveMode};
    use crate::models::{AppSettings, LogLevel, ProviderLayout};

    #[test]
    fn unrelated_saves_follow_the_system_without_writing_autostart() {
        let mode = SettingsSaveMode::Normal {
            launch_at_login_changed: false,
        };
        for current in [false, true] {
            let mut settings = AppSettings {
                launch_at_login: !current,
                log_level: LogLevel::Debug,
                ..AppSettings::default()
            };
            assert!(!mode.reconcile_autostart(&mut settings, current));
            assert_eq!(settings.launch_at_login, current);
            assert_eq!(settings.log_level, LogLevel::Debug);
        }
    }

    #[test]
    fn reset_skips_a_missing_startup_entry_and_disables_an_active_one() {
        let mut defaults = AppSettings::default();
        assert!(!SettingsSaveMode::ResetAll.reconcile_autostart(&mut defaults, false));
        assert!(SettingsSaveMode::ResetAll.reconcile_autostart(&mut defaults, true));
        assert!(!defaults.launch_at_login);
    }

    #[test]
    fn explicit_autostart_changes_apply_only_when_needed() {
        let mode = SettingsSaveMode::Normal {
            launch_at_login_changed: true,
        };
        for requested in [false, true] {
            let mut settings = AppSettings {
                launch_at_login: requested,
                ..AppSettings::default()
            };
            assert!(mode.reconcile_autostart(&mut settings, !requested));
            assert!(!mode.reconcile_autostart(&mut settings, requested));
            assert_eq!(settings.launch_at_login, requested);
        }
    }

    fn provider(id: &str, enabled: bool) -> ProviderLayout {
        ProviderLayout {
            id: id.to_owned(),
            enabled,
            detected: true,
            expanded: false,
            metrics: Vec::new(),
        }
    }

    #[test]
    fn newly_enabled_providers_exclude_unchanged_and_disabled_entries() {
        let previous = AppSettings {
            providers: vec![provider("codex", true), provider("cursor", false)],
            ..AppSettings::default()
        };
        let next = AppSettings {
            providers: vec![
                provider("codex", true),
                provider("cursor", true),
                provider("claude", true),
                provider("disabled", false),
            ],
            ..AppSettings::default()
        };

        assert_eq!(
            newly_enabled_provider_ids(&previous, &next),
            vec!["cursor".to_owned(), "claude".to_owned()]
        );
    }
}

#[tauri::command]
pub async fn reset_provider_customization(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "provider customization reset for {provider_id}");
    let command_guard = settings.lock_command_mutation().await;
    let updated = settings.reset_provider(
        &provider_id,
        expected_settings_revision,
        expected_account_revision,
    )?;
    tray_presentation::update(&app, &service.state(), &updated, settings.registry());
    let state = settings_view_state(&app, &settings);
    let _ = app.emit("settings-state", &state);
    drop(command_guard);
    Ok(state)
}

#[tauri::command]
pub fn request_notification_permission(
    app: AppHandle,
    settings: State<'_, Arc<SettingsService>>,
) -> SettingsViewState {
    crate::app_info!("notifications", "notification permission requested");
    let error = app
        .notification()
        .request_permission()
        .err()
        .map(|_| "Notification permission could not be requested.".to_owned());
    if error.is_some() {
        crate::app_error!("notifications", "notification permission request failed");
    }
    settings.view_state(
        notification_permission(&app),
        error,
        app.state::<DesktopIntegration>().tray_available(),
        app.state::<DesktopIntegration>().platform_summary(),
    )
}

#[tauri::command]
pub fn open_notification_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let result = child_process::background_command("explorer.exe")
        .arg("ms-settings:notifications")
        .spawn();
    #[cfg(target_os = "macos")]
    let result = child_process::background_command("open")
        .arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        .spawn();
    #[cfg(target_os = "linux")]
    let result = [
        ("gnome-control-center", "notifications"),
        ("systemsettings", "kcm_notifications"),
        ("systemsettings5", "kcm_notifications"),
    ]
    .into_iter()
    .find_map(|(program, argument)| {
        child_process::background_command(program)
            .arg(argument)
            .spawn()
            .ok()
    })
    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "settings unavailable"));

    result
        .map(|_| ())
        .map_err(|_| "Notification settings could not be opened on this system.".to_owned())
}

#[tauri::command]
pub fn get_log_path() -> String {
    crate::logging::log_path().to_string_lossy().into_owned()
}

#[tauri::command]
pub fn open_log_folder(app: AppHandle) -> Result<(), String> {
    let path = crate::logging::log_path();
    let result = if path.is_file() {
        app.opener().reveal_item_in_dir(&path)
    } else if let Some(parent) = path.parent() {
        app.opener()
            .open_path(parent.to_string_lossy(), None::<&str>)
    } else {
        return Err("The OpenQuota log folder is unavailable.".to_owned());
    };
    result
        .inspect(|_| crate::app_debug!("config", "log folder opened"))
        .map_err(|_| {
            crate::app_warn!("config", "log folder could not be opened");
            "The OpenQuota log folder could not be opened.".to_owned()
        })
}

pub(crate) fn settings_view_state(app: &AppHandle, service: &SettingsService) -> SettingsViewState {
    let (autostart, mut integration_error) = match autostart_is_enabled(app) {
        Ok(enabled) => (Some(enabled), None),
        Err(_) => (
            None,
            Some("Launch at login status could not be read.".to_owned()),
        ),
    };
    if let Some(shortcut) = service.get().global_shortcut {
        if !app.global_shortcut().is_registered(shortcut.as_str()) {
            integration_error =
                Some("The saved global shortcut is currently unavailable.".to_owned());
        }
    }
    if let Some(message) = crate::network::configuration_error() {
        integration_error = Some(match integration_error {
            Some(existing) => format!("{existing} {message}"),
            None => message.into(),
        });
    }
    let mut state = service.view_state(
        notification_permission(app),
        integration_error,
        app.state::<DesktopIntegration>().tray_available(),
        app.state::<DesktopIntegration>().platform_summary(),
    );
    if let Some(enabled) = autostart {
        state.settings.launch_at_login = enabled;
    }
    state
}

pub(crate) fn emit_settings_if_account_changed(
    app: &AppHandle,
    service: &SettingsService,
    observed_revision: &AtomicU64,
) {
    let revision = service.account_revision();
    if observed_revision.swap(revision, Ordering::SeqCst) != revision {
        let _ = app.emit("settings-state", settings_view_state(app, service));
    }
}
