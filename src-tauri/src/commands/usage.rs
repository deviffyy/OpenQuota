use std::sync::{atomic::AtomicU64, Arc};

use tauri::{AppHandle, Emitter, Manager, State};

use crate::{
    commands::settings::emit_settings_if_account_changed,
    notifications::finish_refresh,
    pacing::NotificationEvaluator,
    providers::codex::{
        activity::{Activity, ActivityKind},
        profiles::CodexProfiles,
        reset_claim::{CodexResetClaimService, ResetClaimOutcome, ResetRequest},
    },
    service::{ProviderService, UsageViewState},
    settings::SettingsService,
};

fn confirmed_identity(
    request: &ResetRequest,
    settings: &SettingsService,
    service: &ProviderService,
) -> Option<String> {
    let id = &request.provider_id;
    if crate::providers::provider_family(id) != "codex"
        || !settings.enabled_provider_ids().contains(id)
    {
        return None;
    }
    let identity = settings.active_account_identity(id)?;
    request
        .matches(service.state().providers.get(id)?, &identity)
        .then_some(identity)
}

#[tauri::command]
pub async fn codex_profile_activity(
    profiles: State<'_, Arc<CodexProfiles>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
    refreshed_at: chrono::DateTime<chrono::Utc>,
    kind: Option<ActivityKind>,
    summary: Option<bool>,
) -> Result<Activity, String> {
    const REFRESH: &str = "Refresh this account before loading its activity.";
    if crate::providers::provider_family(&provider_id) != "codex" {
        return Err(REFRESH.into());
    }
    let current = || {
        let identity = settings.active_account_identity(&provider_id)?;
        if !settings.enabled_provider_ids().contains(&provider_id) {
            return None;
        }
        let state = service.state();
        let snapshot = state.providers.get(&provider_id)?.live_reading(
            &provider_id,
            &identity,
            refreshed_at,
        )?;
        Some((identity, snapshot.plan.clone()))
    };
    let (identity, plan) = current().ok_or(REFRESH)?;
    let kind = kind.unwrap_or_default();
    let summary = summary.unwrap_or(false) && kind != ActivityKind::Credits;
    let now = chrono::Utc::now();
    if summary {
        if let Some(cached) = profiles.summaries.get(&provider_id, &identity, kind, now) {
            return cached.map_err(|error| error.to_string());
        }
    }
    let worker = profiles.inner().clone();
    let key = identity.clone();
    let id = provider_id.clone();
    let expected_plan = plan.clone();
    let report = tauri::async_runtime::spawn_blocking(move || {
        worker.activity(&id, &key, kind, plan.as_deref())
    })
    .await
    .map_err(|_| "Could not load profile activity.")?;
    if current() != Some((identity.clone(), expected_plan)) {
        return Err(REFRESH.into());
    }
    if summary {
        profiles
            .summaries
            .remember(provider_id, identity, kind, now, &report);
    }
    report.map_err(|error| match error {
        crate::providers::codex::CodexError::CliUnavailable => {
            "Update the Codex CLI to view profile activity.".into()
        }
        other => other.to_string(),
    })
}

#[tauri::command]
pub async fn claim_codex_reset_credit(
    app: AppHandle,
    claims: State<'_, Arc<CodexResetClaimService>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    request: ResetRequest,
) -> Result<ResetClaimOutcome, String> {
    let _pending = claims
        .in_flight
        .try_lock()
        .map_err(|_| "A reset is already in progress.")?;
    let provider_id = request.provider_id.clone();
    let identity = confirmed_identity(&request, &settings, &service)
        .ok_or("Refresh Codex and confirm the reset again.")?;
    let worker = claims.inner().clone();
    let profiles = app.state::<Arc<CodexProfiles>>().inner().clone();
    let current_settings = settings.inner().clone();
    let current_service = service.inner().clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        worker.claim(&request, &identity, &profiles, || {
            confirmed_identity(&request, &current_settings, &current_service).as_ref()
                == Some(&identity)
        })
    })
    .await
    .map_err(|_| "The reset claim could not be completed.".to_owned())?;

    if outcome != ResetClaimOutcome::Failed {
        let observed_account_revision = AtomicU64::new(settings.account_revision());
        service.refresh(&provider_id, true).await;
        let state = service.state();
        emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
        let _ = app.emit("usage-state", &state);
        finish_refresh(&app, &state, &settings, &notifications);
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn refresh_usage(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    family: Option<String>,
) -> Result<UsageViewState, ()> {
    if family.as_deref().is_none_or(|id| id == "codex") {
        app.state::<Arc<CodexProfiles>>().summaries.clear(None);
    }
    let progress_app = app.clone();
    let progress_settings = settings.inner().clone();
    let observed_account_revision = Arc::new(AtomicU64::new(settings.account_revision()));
    let progress_account_revision = observed_account_revision.clone();
    let progress = move |state: &UsageViewState| {
        emit_settings_if_account_changed(
            &progress_app,
            &progress_settings,
            &progress_account_revision,
        );
        let _ = progress_app.emit("usage-state", state);
    };
    let state = if let Some(family) = family {
        service
            .refresh_account_group(&family, progress)
            .await
            .ok_or(())?
    } else {
        service
            .refresh_all_with_progress(
                &settings.enabled_provider_ids(),
                crate::service::RefreshReason::Manual,
                progress,
            )
            .await
    };
    emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
    let _ = app.emit("usage-state", &state);
    finish_refresh(&app, &state, &settings, &notifications);
    Ok(state)
}

#[tauri::command]
pub async fn refresh_provider_usage(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
) -> Result<UsageViewState, String> {
    if !settings.enabled_provider_ids().contains(&provider_id) {
        return Err("Provider is not enabled.".to_owned());
    }

    let observed_account_revision = AtomicU64::new(settings.account_revision());
    if crate::providers::provider_family(&provider_id) == "codex" {
        app.state::<Arc<CodexProfiles>>()
            .summaries
            .clear(Some(&provider_id));
    }
    service.refresh(&provider_id, true).await;
    service.refresh_shared_usage().await;
    let state = service.state();
    emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
    let _ = app.emit("usage-state", &state);
    finish_refresh(&app, &state, &settings, &notifications);
    Ok(state)
}
