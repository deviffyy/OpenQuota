mod channel;

use std::{sync::Arc, time::Duration};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Error as UpdaterError, Update, UpdaterExt};
use tokio::sync::Mutex;

use crate::{child_process::background_command, models::UpdateChannel, settings::SettingsService};

#[derive(Default)]
pub struct UpdateCoordinator {
    operation: Mutex<()>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    channel: UpdateChannel,
    available: bool,
    current_version: String,
    version: Option<String>,
    body: Option<String>,
    installable: bool,
    release_url: &'static str,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFailure {
    code: &'static str,
    message: String,
    action: &'static str,
    retryable: bool,
}

impl UpdateFailure {
    fn new(
        code: &'static str,
        message: impl Into<String>,
        action: &'static str,
        retryable: bool,
    ) -> Self {
        Self {
            code,
            message: message.into(),
            action,
            retryable,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateProgress {
    phase: &'static str,
    downloaded: u64,
    total: Option<u64>,
    percent: Option<u8>,
}

fn progress(downloaded: u64, total: Option<u64>, phase: &'static str) -> UpdateProgress {
    let percent = total
        .filter(|total| *total > 0)
        .map(|total| ((downloaded.saturating_mul(100) / total).min(100)) as u8);
    UpdateProgress {
        phase,
        downloaded,
        total,
        percent,
    }
}

fn supports_in_app_install() -> bool {
    supports_in_app_install_for(
        cfg!(target_os = "linux"),
        std::env::var_os("APPIMAGE").is_some(),
    )
}

fn supports_in_app_install_for(is_linux: bool, appimage_present: bool) -> bool {
    !is_linux || appimage_present
}

fn classify_updater_error(error: &UpdaterError, operation: &'static str) -> UpdateFailure {
    let detail = error.to_string();
    let normalized = detail.to_ascii_lowercase();
    if normalized.contains("403") || normalized.contains("forbidden") {
        return UpdateFailure::new(
            "download_forbidden",
            "GitHub refused the update download.",
            "Try again. If it still fails, download the verified installer from the release page.",
            true,
        );
    }
    if normalized.contains("429") || normalized.contains("rate limit") {
        return UpdateFailure::new(
            "rate_limited",
            "GitHub temporarily limited update requests.",
            "Wait a few minutes, then try again.",
            true,
        );
    }
    if matches!(
        error,
        UpdaterError::Minisign(_) | UpdaterError::SignatureUtf8(_)
    ) {
        return UpdateFailure::new(
            "signature_invalid",
            "The downloaded update failed its security check.",
            "Do not install this download. Open the release page or try again later.",
            false,
        );
    }
    if matches!(error, UpdaterError::Reqwest(_) | UpdaterError::Network(_)) {
        return UpdateFailure::new(
            "network",
            format!("OpenQuota could not {operation} because the network request failed."),
            "Check your connection or proxy, then try again.",
            true,
        );
    }
    UpdateFailure::new(
        "update_failed",
        format!("OpenQuota could not {operation}."),
        "Try again or use the release page to download the installer manually.",
        true,
    )
}

fn retryable_download_error(error: &UpdaterError) -> bool {
    let detail = error.to_string().to_ascii_lowercase();
    matches!(error, UpdaterError::Reqwest(_) | UpdaterError::Network(_))
        || detail.contains("403")
        || detail.contains("429")
        || detail.contains("502")
        || detail.contains("503")
        || detail.contains("504")
}

async fn download_once(app: &AppHandle, update: &Update) -> Result<Vec<u8>, UpdaterError> {
    let mut downloaded = 0;
    update
        .download(
            |chunk_length, total| {
                downloaded += chunk_length as u64;
                let _ = app.emit(
                    "update-progress",
                    progress(downloaded, total, "downloading"),
                );
            },
            || {},
        )
        .await
}

fn offer_changed() -> UpdateFailure {
    UpdateFailure::new(
        "offer_changed",
        "The update offer changed.",
        "Check for updates again to review the current version.",
        true,
    )
}

fn confirm_offer(
    current_channel: UpdateChannel,
    requested_channel: UpdateChannel,
    current_version: &str,
    requested_version: &str,
) -> Result<(), UpdateFailure> {
    if current_channel != requested_channel || current_version != requested_version {
        return Err(offer_changed());
    }
    Ok(())
}

async fn check_channel(
    app: &AppHandle,
    channel: UpdateChannel,
) -> Result<Option<Update>, UpdateFailure> {
    let candidate = match channel {
        UpdateChannel::Stable => None,
        UpdateChannel::Beta => channel::beta_candidate(&app.package_info().version).await?,
    };
    let configuration_error = |_| {
        UpdateFailure::new(
            "not_configured",
            "Automatic updates are not configured in this build.",
            "Download the latest version from the release page.",
            false,
        )
    };
    let mut builder = app
        .updater_builder()
        .configure_client(crate::network::configure_update);
    if let Some(version) = &candidate {
        builder = builder
            .endpoints(vec![channel::manifest(version)])
            .map_err(configuration_error)?;
    }
    let update = builder
        .version_comparator(move |current, release| {
            channel.accepts(&release.version) && release.version.cmp_precedence(&current).is_gt()
        })
        .build()
        .map_err(configuration_error)?
        .check()
        .await
        .map_err(|error| classify_updater_error(&error, "check for updates"))?;
    if let Some(offer) = &update {
        if candidate.is_some_and(|expected| expected.to_string() != offer.version)
            || !channel::valid_download(&offer.version, &offer.download_url)
        {
            return Err(offer_changed());
        }
    }
    Ok(update)
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    coordinator: State<'_, UpdateCoordinator>,
    settings: State<'_, Arc<SettingsService>>,
) -> Result<UpdateStatus, UpdateFailure> {
    crate::app_info!("updates", "update check started");
    let _operation = coordinator.operation.try_lock().map_err(|_| {
        UpdateFailure::new(
            "busy",
            "Another update operation is already running.",
            "Wait for it to finish, then try again.",
            true,
        )
    })?;
    let current_version = app.package_info().version.to_string();
    let channel = settings.get().update_channel;
    let update = check_channel(&app, channel).await?;
    if settings.get().update_channel != channel {
        return Err(offer_changed());
    }
    crate::app_info!(
        "updates",
        "update check finished ({})",
        if update.is_some() {
            "update available"
        } else {
            "up to date"
        }
    );
    Ok(match update {
        Some(update) => UpdateStatus {
            channel,
            available: true,
            current_version,
            version: Some(update.version),
            body: update.body,
            installable: supports_in_app_install(),
            release_url: channel.page(),
        },
        None => UpdateStatus {
            channel,
            available: false,
            current_version,
            version: None,
            body: None,
            installable: supports_in_app_install(),
            release_url: channel.page(),
        },
    })
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    coordinator: State<'_, UpdateCoordinator>,
    settings: State<'_, Arc<SettingsService>>,
    channel: UpdateChannel,
    version: String,
) -> Result<(), UpdateFailure> {
    crate::app_info!("updates", "signed update installation started");
    if !supports_in_app_install() {
        return Err(UpdateFailure::new(
            "manual_install_required",
            "This Linux package cannot update itself.",
            "Download the new package from the release page and install it normally.",
            false,
        ));
    }
    let _operation = coordinator.operation.try_lock().map_err(|_| {
        UpdateFailure::new(
            "busy",
            "Another update operation is already running.",
            "Wait for it to finish, then try again.",
            true,
        )
    })?;
    if settings.get().update_channel != channel {
        return Err(offer_changed());
    }
    let update = check_channel(&app, channel)
        .await?
        .ok_or_else(offer_changed)?;
    let confirm = || {
        confirm_offer(
            settings.get().update_channel,
            channel,
            &update.version,
            &version,
        )
    };
    confirm()?;

    let _ = app.emit("update-progress", progress(0, None, "downloading"));
    let package = match download_once(&app, &update).await {
        Err(error) if retryable_download_error(&error) => {
            crate::app_warn!("updates", "update download failed, retrying once");
            let _ = app.emit("update-progress", progress(0, None, "retrying"));
            tokio::time::sleep(Duration::from_millis(1200)).await;
            confirm()?;
            download_once(&app, &update).await
        }
        result => result,
    }
    .map_err(|error| classify_updater_error(&error, "download the signed update"))?;
    // The channel can change while a large package is downloading.
    confirm()?;
    let _ = app.emit("update-progress", progress(0, None, "installing"));
    update
        .install(package)
        .map_err(|error| classify_updater_error(&error, "install the signed update"))?;
    crate::app_info!("updates", "signed update installed; restarting");
    app.restart();
}

#[tauri::command]
pub fn open_update_page(settings: State<'_, Arc<SettingsService>>) -> Result<(), String> {
    let page = settings.get().update_channel.page();
    crate::app_info!("updates", "opening release download page");
    #[cfg(target_os = "windows")]
    let (program, arguments) = ("explorer.exe", vec![page]);
    #[cfg(target_os = "macos")]
    let (program, arguments) = ("open", vec![page]);
    #[cfg(target_os = "linux")]
    let (program, arguments) = ("xdg-open", vec![page]);

    background_command(program)
        .args(arguments)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("The OpenQuota download page could not be opened: {error}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_install_is_specific_to_the_confirmed_version_and_channel() {
        use super::UpdateChannel::{Beta, Stable};
        assert!(super::confirm_offer(Stable, Stable, "0.9.0", "0.9.0").is_ok());
        assert!(super::confirm_offer(Beta, Stable, "0.9.0", "0.9.0").is_err());
        assert!(super::confirm_offer(Beta, Beta, "0.9.0-beta.2", "0.9.0-beta.1").is_err());
    }

    use super::{
        classify_updater_error, progress, retryable_download_error, supports_in_app_install_for,
    };
    use tauri_plugin_updater::Error as UpdaterError;

    #[test]
    fn download_progress_is_bounded_and_handles_unknown_totals() {
        assert_eq!(progress(25, Some(100), "downloading").percent, Some(25));
        assert_eq!(progress(125, Some(100), "downloading").percent, Some(100));
        assert_eq!(progress(25, None, "downloading").percent, None);
        assert_eq!(progress(25, Some(0), "downloading").percent, None);
    }

    #[test]
    fn only_appimage_uses_in_app_installation_on_linux() {
        assert!(supports_in_app_install_for(false, false));
        assert!(supports_in_app_install_for(true, true));
        assert!(!supports_in_app_install_for(true, false));
    }

    #[test]
    fn forbidden_downloads_have_a_safe_retry_and_manual_fallback() {
        let error =
            UpdaterError::Network("Download request failed with status: 403 Forbidden".into());
        let failure = classify_updater_error(&error, "install the signed update");
        assert_eq!(failure.code, "download_forbidden");
        assert!(failure.retryable);
        assert!(failure.action.contains("release page"));
        assert!(retryable_download_error(&error));
    }

    #[test]
    fn signature_failures_are_never_retried() {
        let error = UpdaterError::SignatureUtf8("bad signature".into());
        let failure = classify_updater_error(&error, "install the signed update");
        assert_eq!(failure.code, "signature_invalid");
        assert!(!failure.retryable);
        assert!(!retryable_download_error(&error));
    }
}
