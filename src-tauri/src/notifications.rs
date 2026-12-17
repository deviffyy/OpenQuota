use std::thread;

use tauri::{AppHandle, Manager};
use tauri_plugin_notification::{NotificationExt, PermissionState};

use crate::{
    models::{ProviderSnapshot, ProviderViewState},
    pacing::{NotificationEvaluator, PaceAlert},
    popup::PopupDismissGuard,
    service::UsageViewState,
    settings::SettingsService,
    tray_presentation,
    window::{show_main_window, MAIN_WINDOW},
};

pub fn permission(app: &AppHandle) -> &'static str {
    match app.notification().permission_state() {
        Ok(PermissionState::Granted) => "granted",
        Ok(PermissionState::Denied) => "denied",
        Ok(PermissionState::Prompt | PermissionState::PromptWithRationale) => "prompt",
        Err(_) => "unavailable",
    }
}

pub fn finish_refresh(
    app: &AppHandle,
    state: &UsageViewState,
    settings: &SettingsService,
    notifications: &NotificationEvaluator,
) {
    let preferences = settings.get();
    tray_presentation::update(app, state, &preferences, settings.registry());
    notifications.prune(&preferences);
    for provider in state.providers.values() {
        let Some(snapshot) = notification_snapshot(provider) else {
            continue;
        };
        let alerts = notifications.evaluate(
            snapshot,
            provider.snapshot_identity.as_deref(),
            can_remind_about_unused_quota(provider),
            &preferences,
            settings.registry(),
            chrono::Utc::now(),
        );
        let failed = deliver(
            app,
            &alerts,
            preferences.quota_thresholds.map(|limits| limits.critical),
        );
        if !failed.is_empty() {
            notifications.rollback(&failed);
        }
    }
}

fn can_remind_about_unused_quota(state: &ProviderViewState) -> bool {
    state.source == crate::models::SnapshotSource::Live
        && !state.covered
        && !state.refreshing
        && !state.stale
        && state.error.is_none()
}

fn notification_snapshot(state: &ProviderViewState) -> Option<&ProviderSnapshot> {
    // A refresh error can coexist with a retained last-good snapshot. The error is
    // shown to the user, but it must not suppress time-based pace evaluation.
    state.snapshot.as_ref()
}

fn deliver(app: &AppHandle, alerts: &[PaceAlert], critical: Option<u8>) -> Vec<PaceAlert> {
    if permission(app) != "granted" {
        if !alerts.is_empty() {
            crate::app_debug!(
                "notifications",
                "skipped {} alerts because permission is unavailable",
                alerts.len()
            );
        }
        return alerts.to_vec();
    }
    alerts
        .iter()
        .filter_map(|alert| {
            let result = show(
                app,
                alert.milestone.title(),
                &format!(
                    "{} · {}\n{}",
                    alert.provider,
                    alert.metric,
                    alert.milestone.body(critical)
                ),
            );
            if result.is_ok() {
                crate::app_info!("notifications", "pace alert delivered");
                None
            } else {
                crate::app_error!("notifications", "pace alert delivery failed");
                Some(alert.clone())
            }
        })
        .collect()
}

fn show(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    let mut notification = notify_rust::Notification::new();
    notification.summary(title).body(body).appname("OpenQuota");
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    notification.action("default", "Open OpenQuota");
    #[cfg(target_os = "windows")]
    notification.app_id(&app.config().identifier);
    #[cfg(target_os = "macos")]
    let _ = notify_rust::set_application(if tauri::is_dev() {
        "com.apple.Terminal"
    } else {
        &app.config().identifier
    });

    let handle = notification
        .show()
        .map_err(|_| "The notification could not be delivered.".to_owned())?;
    let app = app.clone();
    thread::spawn(move || {
        let _ = handle.wait_for_response(move |response: &notify_rust::NotificationResponse| {
            if !response_opens_window(response) {
                return;
            }
            let app_for_window = app.clone();
            let _ = app.run_on_main_thread(move || {
                app_for_window.state::<PopupDismissGuard>().cancel_pending();
                if let Some(window) = app_for_window.get_webview_window(MAIN_WINDOW) {
                    show_main_window(&window);
                }
            });
        });
    });
    Ok(())
}

fn response_opens_window(response: &notify_rust::NotificationResponse) -> bool {
    matches!(
        response,
        notify_rust::NotificationResponse::Default | notify_rust::NotificationResponse::Action(_)
    )
}

#[cfg(test)]
mod tests {
    use chrono::Utc;
    use notify_rust::{CloseReason, NotificationResponse};

    use crate::models::{ProviderSnapshot, ProviderViewState, UsageHistory};

    use super::{notification_snapshot, response_opens_window};

    #[test]
    fn notification_clicks_open_the_window_but_dismissals_do_not() {
        assert!(response_opens_window(&NotificationResponse::Default));
        assert!(response_opens_window(&NotificationResponse::Action(
            "open".into()
        )));
        assert!(!response_opens_window(&NotificationResponse::Closed(
            CloseReason::Dismissed
        )));
    }

    #[test]
    fn unused_quota_requires_an_active_healthy_live_reading() {
        use crate::models::SnapshotSource;
        let live = ProviderViewState {
            source: SnapshotSource::Live,
            ..Default::default()
        };
        assert!(super::can_remind_about_unused_quota(&live));
        for invalid in [
            ProviderViewState {
                source: SnapshotSource::Cache,
                ..live.clone()
            },
            ProviderViewState {
                error: Some("limited".into()),
                ..live.clone()
            },
            ProviderViewState {
                stale: true,
                ..live.clone()
            },
            ProviderViewState {
                refreshing: true,
                ..live.clone()
            },
            ProviderViewState {
                covered: true,
                ..live.clone()
            },
        ] {
            assert!(!super::can_remind_about_unused_quota(&invalid));
        }
    }

    #[test]
    fn refresh_error_does_not_hide_the_retained_notification_snapshot() {
        let state = ProviderViewState {
            snapshot: Some(ProviderSnapshot {
                provider_id: "codex".into(),
                plan: None,
                quotas: Vec::new(),
                value_metrics: Vec::new(),
                status_metrics: Vec::new(),
                notices: Vec::new(),
                usage: UsageHistory::default(),
                warnings: Vec::new(),
                refreshed_at: Utc::now(),
            }),
            error: Some("The latest refresh failed.".into()),
            ..ProviderViewState::default()
        };

        assert_eq!(
            notification_snapshot(&state).map(|snapshot| snapshot.provider_id.as_str()),
            Some("codex")
        );
    }
}
