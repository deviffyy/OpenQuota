use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use chrono::Utc;

use crate::{
    models::{
        MetricSource, ProviderErrorKind, ProviderSnapshot, ProviderViewState, SnapshotSource,
        UsageHistory,
    },
    policy::{FAILURE_RETRY_BACKOFF, REFRESH_INTERVAL, STALE_AFTER},
    providers::{provider_family, ProviderError, ProviderRefresh, ProviderRegistry},
    settings::SettingsService,
    storage::Storage,
};

// Cursor can make several bounded requests in sequence; allow its full healthy network budget
// before quarantining the synchronous provider worker.
const PROVIDER_REFRESH_TIMEOUT: Duration = Duration::from_secs(120);
// Each connected profile may start a separate CLI process or network request.
const MAX_CONCURRENT_PROFILE_REFRESHES: usize = 4;

#[derive(Debug, Clone, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageViewState {
    pub providers: BTreeMap<String, ProviderViewState>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub shared_usage: BTreeMap<String, UsageHistory>,
    pub last_full_refresh_at: Option<chrono::DateTime<Utc>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefreshReason {
    Scheduled,
    ProviderEnabled,
    Manual,
}

pub struct ProviderService {
    registry: Arc<ProviderRegistry>,
    storage: Arc<Storage>,
    states: RwLock<BTreeMap<String, ProviderViewState>>,
    shared_usage: RwLock<BTreeMap<String, UsageHistory>>,
    pub(crate) history_scan: tokio::sync::Mutex<()>,
    refresh_flights: Mutex<HashMap<String, Arc<RefreshFlight>>>,
    profile_slots: Arc<tokio::sync::Semaphore>,
    last_live_refresh: Mutex<HashMap<String, Instant>>,
    last_failed_refresh: Mutex<HashMap<String, Instant>>,
    last_full_refresh_at: RwLock<Option<chrono::DateTime<Utc>>>,
    refresh_timeout: Duration,
    settings: Option<Arc<SettingsService>>,
}

impl ProviderService {
    #[cfg(test)]
    pub fn new(registry: Arc<ProviderRegistry>, storage: Arc<Storage>) -> Self {
        Self::with_refresh_timeout_and_settings(registry, storage, PROVIDER_REFRESH_TIMEOUT, None)
    }

    pub fn new_with_settings(
        registry: Arc<ProviderRegistry>,
        storage: Arc<Storage>,
        settings: Arc<SettingsService>,
    ) -> Self {
        Self::with_refresh_timeout_and_settings(
            registry,
            storage,
            PROVIDER_REFRESH_TIMEOUT,
            Some(settings),
        )
    }

    #[cfg(test)]
    fn with_refresh_timeout(
        registry: Arc<ProviderRegistry>,
        storage: Arc<Storage>,
        refresh_timeout: Duration,
    ) -> Self {
        Self::with_refresh_timeout_and_settings(registry, storage, refresh_timeout, None)
    }

    fn with_refresh_timeout_and_settings(
        registry: Arc<ProviderRegistry>,
        storage: Arc<Storage>,
        refresh_timeout: Duration,
        settings: Option<Arc<SettingsService>>,
    ) -> Self {
        let mut states = BTreeMap::new();
        let mut refresh_flights = HashMap::new();
        let mut last_live_refresh = HashMap::new();
        let catalog = registry.snapshot();
        for definition in &catalog.catalog().providers {
            let id = definition.id.clone();
            let identity = catalog.cache_identity(&id);
            let mut state = match storage.load_snapshot_for_identity(&id, identity) {
                Ok(Some(snapshot)) => {
                    crate::app_debug!("cache", "loaded cached snapshot for {id}");
                    let recent_read = (Utc::now() - snapshot.refreshed_at)
                        .to_std()
                        .ok()
                        .filter(|age| *age < REFRESH_INTERVAL)
                        .and_then(|age| Instant::now().checked_sub(age));
                    if let Some(last_read) = recent_read.filter(|_| {
                        registry
                            .runtime(&id)
                            .is_some_and(|provider| provider.can_reuse_saved_snapshot(&snapshot))
                    }) {
                        last_live_refresh.insert(id.clone(), last_read);
                    }
                    ProviderViewState::from_cache(snapshot, identity.resolved_value())
                }
                Ok(None) => ProviderViewState::default(),
                Err(error) => {
                    crate::app_warn!(
                        "cache",
                        "cached snapshot for {id} could not be loaded: {error}"
                    );
                    ProviderViewState::default()
                }
            };
            if catalog.covered_at_launch(&id) {
                state = ProviderViewState {
                    covered: true,
                    covered_identity: identity.resolved_value().map(str::to_owned),
                    ..Default::default()
                };
                last_live_refresh.remove(&id);
            }
            states.insert(id.clone(), state);
            refresh_flights.insert(id, Arc::new(RefreshFlight::new()));
        }
        Self {
            registry,
            storage,
            states: RwLock::new(states),
            shared_usage: RwLock::new(BTreeMap::new()),
            history_scan: tokio::sync::Mutex::new(()),
            refresh_flights: Mutex::new(refresh_flights),
            profile_slots: Arc::new(tokio::sync::Semaphore::new(
                MAX_CONCURRENT_PROFILE_REFRESHES,
            )),
            last_live_refresh: Mutex::new(last_live_refresh),
            last_failed_refresh: Mutex::new(HashMap::new()),
            last_full_refresh_at: RwLock::new(None),
            refresh_timeout,
            settings,
        }
    }

    /// Serialize catalog changes with publication of completed refreshes. A detached
    /// worker may finish later, but can no longer publish or cache its result.
    pub(crate) fn change_profile(
        &self,
        id: &str,
        identity: &str,
        connection: Option<(
            Arc<dyn crate::providers::UsageProvider>,
            crate::settings::ProfileSource<'_>,
            ProviderRefresh,
        )>,
    ) -> Result<(), String> {
        let settings = self.settings.as_ref().ok_or("Settings are unavailable.")?;
        let mut flights = self
            .refresh_flights
            .lock()
            .map_err(|_| "Refresh state is unavailable.")?;
        let catalog = self.registry.snapshot();
        let mut providers = catalog.runtimes();
        let mut initial = None;
        let source = if let Some((runtime, source, reading)) = connection {
            let family = provider_family(id);
            if settings.active_account_identity(family).as_deref() == Some(identity)
                && !self.provider_state(family).covered
                && settings
                    .enabled_provider_ids()
                    .iter()
                    .any(|id| id == family)
            {
                return Err(
                    "This account is still on the automatic card. Refresh it first.".into(),
                );
            }
            if runtime.definition().id != id || runtime.account_identity() != Some(identity) {
                return Err("This account is already connected.".into());
            }
            if let Some(previous) = catalog.runtime(id) {
                let replace = match source {
                    crate::settings::ProfileSource::GitHubOrganization(_) => {
                        previous.is_key_profile()
                            && runtime.is_key_profile()
                            && previous.account_identity() == Some(identity)
                    }
                    crate::settings::ProfileSource::ReplaceKey(expected) => {
                        previous.is_key_profile()
                            && runtime.is_key_profile()
                            && previous.account_identity() == Some(expected)
                    }
                    crate::settings::ProfileSource::Browser(_)
                    | crate::settings::ProfileSource::GitHub(_)
                    | crate::settings::ProfileSource::CliLogin => {
                        previous.is_browser_profile()
                            && runtime.is_browser_profile()
                            && previous.account_identity() == Some(identity)
                    }
                    crate::settings::ProfileSource::Folder(_) => {
                        previous.is_local_profile()
                            && runtime.is_local_profile()
                            && !previous.is_browser_profile()
                            && !runtime.is_browser_profile()
                            && previous.account_identity() == Some(identity)
                    }
                    crate::settings::ProfileSource::File(_) => {
                        previous.is_connected_profile()
                            && !previous.is_browser_profile()
                            && !runtime.is_browser_profile()
                            && runtime.is_connected_profile()
                            && previous.account_identity() == Some(identity)
                    }
                    _ => false,
                };
                if !replace {
                    return Err("This account is already connected.".into());
                }
                let slot = providers
                    .iter_mut()
                    .find(|p| Arc::ptr_eq(p, &previous))
                    .ok_or("Unknown account.")?;
                *slot = runtime;
            } else {
                if matches!(source, crate::settings::ProfileSource::ReplaceKey(_)) {
                    return Err("Workspace changed. Try again.".into());
                }
                let index = catalog
                    .catalog()
                    .providers
                    .iter()
                    .rposition(|p| crate::providers::provider_family(&p.id) == family)
                    .ok_or("Unknown provider.")?;
                providers.insert(index + 1, runtime);
            }
            initial = Some(reading);
            Some(source)
        } else {
            let runtime = catalog.runtime(id).ok_or("Unknown account.")?;
            if !(runtime.is_connected_profile() || runtime.is_local_profile())
                || !crate::providers::is_account_provider_id(id)
                || runtime.account_identity() != Some(identity)
            {
                return Err("Account changed. Try again.".into());
            }
            providers.retain(|provider| !Arc::ptr_eq(provider, &runtime));
            None
        };
        let next =
            ProviderRegistry::new(providers).map_err(|_| "Invalid account configuration.")?;
        if let Some(reading) = &initial {
            if reading.cache_identity.as_deref() != Some(identity)
                || validate_snapshot(&next, id, reading.snapshot.clone()).is_err()
            {
                return Err("Account changed. Try again.".into());
            }
        }
        settings
            .apply_profile_change(next, id, identity, source)
            .map_err(|_| "Could not save this account.")?;
        self.shared_usage
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(provider_family(id));
        let mut states = self.states.write().unwrap_or_else(|e| e.into_inner());
        if let Some(flight) = flights.remove(id) {
            flight.completed_tx.send_replace(u64::MAX);
        }
        if source.is_some() {
            flights.insert(id.to_owned(), Arc::new(RefreshFlight::new()));
            states.insert(id.to_owned(), ProviderViewState::default());
            // The default key can change externally between refreshes.
            // Hide its last reading when that key gets its own card.
            if let Some(automatic) = states.get_mut(provider_family(id)) {
                if automatic.snapshot_identity.as_deref() == Some(identity) {
                    automatic.covered = true;
                    automatic.covered_identity = Some(identity.to_owned());
                }
            }
        } else {
            states.remove(id);
            // A manual-only provider must become visible without issuing a
            // surprise request when its matching linked account is removed.
            let family = provider_family(id);
            if catalog
                .runtime(family)
                .is_some_and(|p| p.manual_refresh_only())
            {
                if let Some(default) = states.get_mut(family) {
                    if default.covered_identity.as_deref() == Some(identity) {
                        *default = ProviderViewState::default();
                    }
                }
            }
        }
        self.last_live_refresh
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.last_failed_refresh
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        drop(states);
        if let Some(reading) = initial {
            self.apply_refresh_result(id, Ok(reading));
            self.last_live_refresh
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id.to_owned(), Instant::now());
        }
        Ok(())
    }

    // Local logs can predate a login. Read each connected family once per batch
    // and keep this data out of account snapshots, tray pins and notifications.
    pub(crate) async fn refresh_shared_usage(&self) {
        self.refresh_shared_usage_for(None).await;
    }

    async fn refresh_shared_usage_for(&self, selected: Option<&[String]>) {
        let catalog = self.registry.snapshot();
        for family in catalog
            .catalog()
            .profile_provider_ids
            .iter()
            .filter(|id| !catalog.catalog().key_profile_ids.contains(id))
            .map(|id| provider_family(id))
            .filter(|family| !catalog.identifies_login_remotely(family))
            .filter(|family| {
                selected.is_none_or(|ids| ids.iter().any(|id| provider_family(id) == *family))
            })
            .collect::<BTreeSet<_>>()
        {
            self.refresh_family_history(family).await;
        }
    }

    pub(crate) async fn refresh_family_history(&self, family: &str) {
        let _guard = self.history_scan.lock().await;
        let catalog = self.registry.snapshot();
        let (Some(settings), Some(runtime)) = (&self.settings, catalog.runtime(family)) else {
            return;
        };
        let enabled = settings.enabled_provider_ids();
        if !enabled.iter().any(|id| provider_family(id) == family) {
            self.shared_usage
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .remove(family);
            return;
        }
        let history =
            tauri::async_runtime::spawn_blocking(move || runtime.shared_history(&enabled))
                .await
                .ok()
                .flatten();
        if catalog
            .catalog()
            .profile_provider_ids
            .iter()
            .any(|id| provider_family(id) == family)
        {
            let mut shared = self.shared_usage.write().unwrap_or_else(|e| e.into_inner());
            if let Some(history) = history {
                shared.insert(family.to_owned(), history);
            } else {
                // A previous scan may include a folder that is no longer enabled.
                shared.remove(family);
            }
        } else {
            // Removing the final profile restores local metrics without an extra quota request.
            self.update_state(family, |state| {
                if let Some(snapshot) = &mut state.snapshot {
                    snapshot.usage = history.unwrap_or_default();
                }
            });
        }
    }

    pub fn state(&self) -> UsageViewState {
        let mut providers = self
            .states
            .read()
            .map(|value| value.clone())
            .unwrap_or_default();
        for state in providers.values_mut() {
            update_staleness_from_snapshot_age(state);
        }
        let catalog = self.registry.snapshot();
        let mut shared_usage = self
            .shared_usage
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        for profile in &catalog.catalog().profile_provider_ids {
            let family = provider_family(profile);
            if let Some(state) = providers.get_mut(family) {
                // An automatic request started before the first connection may still
                // finish without an identity. Do not attribute it to a named login.
                if catalog.identifies_login_remotely(family)
                    && !catalog.catalog().key_profile_ids.contains(profile)
                    && state.snapshot_identity.is_none()
                {
                    state.snapshot = None;
                    state.account_label = None;
                }
                if let Some(snapshot) = state.snapshot.as_mut() {
                    let history = std::mem::take(&mut snapshot.usage);
                    // Key-only profiles have no local files. The default provider
                    // already read the device database during its normal refresh.
                    if catalog.catalog().key_profile_ids.contains(profile)
                        && !state.stale
                        && state.error.is_none()
                    {
                        shared_usage.entry(family.to_owned()).or_insert(history);
                    }
                    if state.covered {
                        state.snapshot = None;
                    }
                }
            }
        }
        crate::providers::copilot::organization::filter_billing(&catalog, &mut providers, |id| {
            self.settings
                .as_ref()
                .is_none_or(|s| s.provider_enabled(id))
        });
        let last_full_refresh_at = self
            .last_full_refresh_at
            .read()
            .ok()
            .and_then(|value| value.to_owned());
        UsageViewState {
            providers,
            shared_usage,
            last_full_refresh_at,
        }
    }

    // Keep the worker in its slot until it drains. If the user quickly enables
    // the account again, the new refresh must wait for it, not join its result.
    pub(crate) fn stop_disabled_refreshes(&self, ids: &[String]) {
        if ids.is_empty() {
            return;
        }
        let flights = self
            .refresh_flights
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        for id in ids {
            if let Some(flight) = flights.get(id) {
                let mut current = flight.state.lock().unwrap_or_else(|e| e.into_inner());
                current.discard_current = current.attempt_generation.is_some();
                self.update_state(id, |state| state.refreshing = false);
            }
        }
    }

    fn disabled(&self, id: &str) -> bool {
        self.settings
            .as_ref()
            .is_some_and(|s| !s.provider_enabled(id))
    }

    pub async fn refresh(self: &Arc<Self>, provider_id: &str, force: bool) -> ProviderViewState {
        let Some((provider, flight)) = self.refresh_flights.lock().ok().and_then(|flights| {
            Some((
                self.registry.runtime(provider_id)?,
                flights.get(provider_id)?.clone(),
            ))
        }) else {
            crate::app_error!(
                "refresh",
                "refresh requested for unknown provider {provider_id}"
            );
            return ProviderViewState {
                error: Some("Unknown provider.".into()),
                error_kind: Some(ProviderErrorKind::Internal),
                ..ProviderViewState::default()
            };
        };
        if self.disabled(provider_id) {
            return self.provider_state(provider_id);
        }
        if !force && self.is_fresh_this_session(provider_id) {
            crate::app_debug!("refresh", "cache hit {provider_id}");
            return self.provider_state(provider_id);
        }
        if !force && self.is_in_failure_backoff(provider_id) {
            crate::app_debug!(
                "refresh",
                "backoff skip {provider_id} (failed <{}s ago)",
                FAILURE_RETRY_BACKOFF.as_secs()
            );
            return self.provider_state(provider_id);
        }
        let mut completed = flight.completed_tx.subscribe();
        let (target_generation, start_runner) = {
            let Ok(mut flight_state) = flight.state.lock() else {
                crate::app_error!(
                    "refresh",
                    "refresh coordination unavailable for {provider_id}"
                );
                return ProviderViewState {
                    error: Some("Provider refresh is temporarily unavailable.".into()),
                    error_kind: Some(ProviderErrorKind::Internal),
                    ..self.provider_state(provider_id)
                };
            };
            if !flight_state.runner_active {
                let generation = flight_state.completed_generation.saturating_add(1);
                flight_state.runner_active = true;
                flight_state.attempt_generation = Some(generation);
                flight_state.requested_generation = generation;
                (generation, true)
            } else if flight_state.attempt_generation.is_none() {
                crate::app_debug!(
                    "refresh",
                    "timed-out refresh worker is still draining for {provider_id}"
                );
                drop(flight_state);
                return self.provider_state(provider_id);
            } else if flight_state.discard_current || (force && !provider.joins_active_refresh()) {
                let generation = flight_state
                    .attempt_generation
                    .expect("active refresh generation must exist")
                    .saturating_add(1);
                flight_state.requested_generation =
                    flight_state.requested_generation.max(generation);
                crate::app_debug!("refresh", "queued forced follow-up for {provider_id}");
                (flight_state.requested_generation, false)
            } else {
                (
                    flight_state
                        .attempt_generation
                        .expect("active refresh generation must exist"),
                    false,
                )
            }
        };

        if start_runner {
            let service = self.clone();
            let provider_id = provider_id.to_owned();
            let runner_flight = flight.clone();
            tauri::async_runtime::spawn(async move {
                service
                    .run_refresh_flight(provider_id, runner_flight, provider, force)
                    .await;
            });
        }

        while *completed.borrow_and_update() < target_generation {
            if completed.changed().await.is_err() {
                break;
            }
        }
        self.provider_state(provider_id)
    }

    async fn run_refresh_flight(
        self: Arc<Self>,
        provider_id: String,
        flight: Arc<RefreshFlight>,
        provider: Arc<dyn crate::providers::UsageProvider>,
        initial_force: bool,
    ) {
        let mut force = initial_force;
        loop {
            let generation = flight
                .state
                .lock()
                .ok()
                .and_then(|state| state.attempt_generation)
                .unwrap_or_default();
            // Wait outside the blocking pool, then recheck the flight in case the
            // account was removed or reconnected while it was queued.
            let slot = if provider.is_connected_profile() {
                match tokio::time::timeout(
                    self.refresh_timeout,
                    self.profile_slots.clone().acquire_owned(),
                )
                .await
                {
                    Ok(Ok(permit)) => Ok(Some(permit)),
                    _ => Err(ProviderError::new(
                        ProviderErrorKind::Network,
                        "Account refresh queue timed out.",
                    )),
                }
            } else {
                Ok(None)
            };
            let started = Instant::now();
            let tag = format!("plugin:{provider_id}");
            crate::app_info!(&tag, "refresh start (force={force})");
            {
                let flights = self
                    .refresh_flights
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !flights
                    .get(&provider_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &flight))
                {
                    flight.completed_tx.send_replace(u64::MAX);
                    return;
                }
                if self.disabled(&provider_id) || flight.discard_current() {
                    if flight.finish(generation) {
                        continue;
                    }
                    return;
                }
                self.update_state(&provider_id, |state| {
                    state.refreshing = true;
                    state.error = None;
                    state.error_kind = None;
                    state.last_attempt_at = Some(Utc::now());
                });
            }
            let worker_provider = provider.clone();
            let catalog = self.registry.snapshot();
            let mut worker = tauri::async_runtime::spawn_blocking(move || {
                // A timed-out worker still occupies a slot until it actually exits.
                let _slot = slot?;
                worker_provider.refresh_for_catalog(&catalog)
            });
            let mut late_worker = None;
            // A stopped worker cannot confirm which automatic login it tried.
            let worker_error = |kind, message| {
                let error = ProviderError::new(kind, message);
                if !provider.is_connected_profile()
                    && !matches!(
                        provider.cache_identity(),
                        crate::providers::CacheIdentity::Unscoped
                    )
                {
                    error.without_snapshot()
                } else {
                    error
                }
            };
            let refresh_result = match tokio::time::timeout(self.refresh_timeout, &mut worker).await
            {
                Ok(Ok(result)) => result,
                Ok(Err(_)) => {
                    crate::app_error!(&tag, "refresh worker stopped unexpectedly");
                    Err(worker_error(
                        ProviderErrorKind::Internal,
                        "Provider refresh stopped unexpectedly.",
                    ))
                }
                Err(_) => {
                    crate::app_warn!(
                        &tag,
                        "refresh timed out after {}ms; late result will be discarded",
                        self.refresh_timeout.as_millis()
                    );
                    late_worker = Some(worker);
                    Err(worker_error(
                        ProviderErrorKind::Network,
                        "Provider refresh timed out.",
                    ))
                }
            };
            let refresh_result = refresh_result.and_then(|refresh| {
                validate_snapshot(&self.registry, &provider_id, refresh.snapshot.clone()).map_err(
                    |mut error| {
                        error.attempted_identity.clone_from(&refresh.cache_identity);
                        error
                    },
                )?;
                Ok(refresh)
            });
            match &refresh_result {
                Ok(_) => {
                    crate::app_info!(&tag, "refresh end ({}ms)", started.elapsed().as_millis())
                }
                Err(error) => crate::app_warn!(
                    &tag,
                    "refresh failed ({}ms, kind={:?}): {error}",
                    started.elapsed().as_millis(),
                    error.kind()
                ),
            }
            let refreshed_live = refresh_result
                .as_ref()
                .is_ok_and(|refresh| refresh.source == SnapshotSource::Live);
            {
                let flights = self
                    .refresh_flights
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !flights
                    .get(&provider_id)
                    .is_some_and(|current| Arc::ptr_eq(current, &flight))
                {
                    flight.completed_tx.send_replace(u64::MAX);
                    return;
                }
                if self.disabled(&provider_id) || flight.discard_current() {
                    self.update_state(&provider_id, |state| state.refreshing = false);
                } else {
                    let state = self.apply_refresh_result(&provider_id, refresh_result);
                    if state.error.is_none() {
                        if refreshed_live {
                            if let Ok(mut last) = self.last_live_refresh.lock() {
                                last.insert(provider_id.clone(), Instant::now());
                            }
                        }
                        if let Ok(mut failures) = self.last_failed_refresh.lock() {
                            failures.remove(&provider_id);
                        }
                    } else if let Ok(mut failures) = self.last_failed_refresh.lock() {
                        failures.insert(provider_id.clone(), Instant::now());
                    }
                }
            }
            let run_follow_up = if let Some(worker) = late_worker {
                let completed_generation = if let Ok(mut flight_state) = flight.state.lock() {
                    let completed = flight_state.requested_generation.max(generation);
                    flight_state.completed_generation = completed;
                    flight_state.attempt_generation = None;
                    completed
                } else {
                    generation.saturating_add(1)
                };
                flight.completed_tx.send_replace(completed_generation);

                match worker.await {
                    Ok(_) => crate::app_debug!(
                        &tag,
                        "timed-out refresh worker finished; discarded late result"
                    ),
                    Err(_) => crate::app_debug!(
                        &tag,
                        "timed-out refresh worker stopped; discarded late failure"
                    ),
                }

                if let Ok(mut flight_state) = flight.state.lock() {
                    flight_state.runner_active = false;
                    flight_state.discard_current = false;
                    flight_state.requested_generation = flight_state.completed_generation;
                }
                false
            } else {
                flight.finish(generation)
            };
            if !run_follow_up {
                return;
            }
            force = true;
        }
    }

    #[cfg(test)]
    async fn refresh_enabled(
        self: &Arc<Self>,
        provider_ids: &[String],
        reason: RefreshReason,
    ) -> UsageViewState {
        self.refresh_enabled_with_progress(provider_ids, reason, |_| {})
            .await
    }

    pub(crate) async fn refresh_account_group(
        self: &Arc<Self>,
        family: &str,
        on_progress: impl FnMut(&UsageViewState) + Send,
    ) -> Option<UsageViewState> {
        let mut enabled = self.settings.as_ref()?.enabled_provider_ids();
        enabled.retain(|id| provider_family(id) == family);
        if enabled.is_empty() {
            return None;
        }
        Some(
            self.refresh_enabled_with_progress(&enabled, RefreshReason::Manual, on_progress)
                .await,
        )
    }

    pub async fn refresh_enabled_with_progress<F>(
        self: &Arc<Self>,
        provider_ids: &[String],
        reason: RefreshReason,
        mut on_progress: F,
    ) -> UsageViewState
    where
        F: FnMut(&UsageViewState) + Send,
    {
        let started = Instant::now();
        crate::app_info!(
            "refresh",
            "batch start ({} providers, reason={reason:?})",
            provider_ids.len()
        );
        let (completed_tx, mut completed_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut scheduled = 0usize;
        for provider_id in provider_ids {
            if reason != RefreshReason::Manual
                && self
                    .registry
                    .runtime(provider_id)
                    .is_some_and(|p| p.manual_refresh_only())
            {
                continue;
            }
            scheduled += 1;
            let service = self.clone();
            let provider_id = provider_id.clone();
            let completed_tx = completed_tx.clone();
            tauri::async_runtime::spawn(async move {
                let state = service
                    .refresh(&provider_id, reason != RefreshReason::Scheduled)
                    .await;
                let _ = completed_tx.send(state);
            });
        }
        drop(completed_tx);

        let mut succeeded = 0;
        let mut failed = 0;
        let mut completed = 0;
        while let Some(state) = completed_rx.recv().await {
            completed += 1;
            if state.error.is_none() {
                succeeded += 1;
            } else {
                failed += 1;
            }
            let current = self.state();
            on_progress(&current);
        }
        failed += scheduled.saturating_sub(completed);
        self.refresh_shared_usage_for((reason == RefreshReason::Manual).then_some(provider_ids))
            .await;
        crate::app_info!(
            "refresh",
            "batch end ({}ms, {succeeded} ok / {failed} failed)",
            started.elapsed().as_millis()
        );
        self.state()
    }

    #[cfg(test)]
    async fn refresh_all(
        self: &Arc<Self>,
        provider_ids: &[String],
        reason: RefreshReason,
    ) -> UsageViewState {
        self.refresh_all_with_progress(provider_ids, reason, |_| {})
            .await
    }

    pub async fn refresh_all_with_progress<F>(
        self: &Arc<Self>,
        provider_ids: &[String],
        reason: RefreshReason,
        on_progress: F,
    ) -> UsageViewState
    where
        F: FnMut(&UsageViewState) + Send,
    {
        self.refresh_enabled_with_progress(provider_ids, reason, on_progress)
            .await;
        if let Ok(mut completed_at) = self.last_full_refresh_at.write() {
            *completed_at = Some(Utc::now());
        }
        self.state()
    }

    fn provider_state(&self, provider_id: &str) -> ProviderViewState {
        let mut state = self
            .states
            .read()
            .ok()
            .and_then(|states| states.get(provider_id).cloned())
            .unwrap_or_default();
        update_staleness_from_snapshot_age(&mut state);
        state
    }

    fn apply_refresh_result(
        &self,
        provider_id: &str,
        result: Result<ProviderRefresh, ProviderError>,
    ) -> ProviderViewState {
        // A profile may have been attached while the automatic request was in flight.
        let result = result
            .map_err(|error| {
                if error.attempted_identity.as_deref().is_some_and(|identity| {
                    self.registry.snapshot().has_profile(provider_id, identity)
                }) {
                    error.covered_by_another_account()
                } else {
                    error
                }
            })
            .and_then(|refresh| {
                if let Some(account) = refresh.account.as_ref().filter(|account| {
                    self.registry
                        .snapshot()
                        .has_profile(account.provider_id, &account.identity)
                }) {
                    let mut duplicate = ProviderError::new(
                        ProviderErrorKind::Authentication,
                        "Already tracked by a connected profile.",
                    )
                    .covered_by_another_account();
                    duplicate.attempted_identity = Some(account.identity.clone());
                    return Err(duplicate);
                }
                Ok(refresh)
            });
        // A saved key owns the quota. Keep only the automatic source's device
        // history in memory and never cache it as the account's quota reading.
        let covered_key = result.as_ref().is_ok_and(|refresh| {
            refresh.account.is_none()
                && refresh.cache_identity.as_deref().is_some_and(|identity| {
                    self.registry.snapshot().has_profile(provider_id, identity)
                })
        });
        let account_error = result
            .as_ref()
            .ok()
            .and_then(|refresh| refresh.account.as_ref())
            .is_some_and(|account| {
                self.settings.as_ref().is_some_and(|settings| {
                    settings
                        .activate_account(account.family, account.provider_id, &account.identity)
                        .is_err()
                })
            });
        let cache_error = !covered_key
            && !account_error
            && result.as_ref().ok().is_some_and(|refresh| {
                refresh.source == SnapshotSource::Live
                    && self
                        .storage
                        .save_snapshot_for_identity(
                            &refresh.snapshot,
                            refresh.cache_identity.as_deref(),
                        )
                        .is_err()
            });
        if account_error {
            crate::app_warn!(
                "config",
                "account settings for {provider_id} could not be updated"
            );
        } else if cache_error {
            crate::app_warn!("cache", "snapshot for {provider_id} could not be persisted");
        } else if !covered_key
            && result
                .as_ref()
                .is_ok_and(|refresh| refresh.source == SnapshotSource::Live)
        {
            crate::app_debug!("cache", "snapshot for {provider_id} persisted");
        }
        let result = if account_error {
            Err(ProviderError::new(
                ProviderErrorKind::Storage,
                "The refreshed account state could not be saved.",
            )
            .without_snapshot())
        } else {
            result
        };
        // Keyring discovery runs off the startup thread. Only now can a failed
        // first refresh prove which cached reading is safe to show offline.
        let fallback = result.as_ref().err().and_then(|error| {
            let identity = error.attempted_identity.as_deref()?;
            if error.discards_snapshot()
                || !self
                    .registry
                    .runtime(provider_id)?
                    .supports_api_key_configuration()
                || self
                    .provider_state(provider_id)
                    .snapshot_identity
                    .as_deref()
                    == Some(identity)
            {
                return None;
            }
            let snapshot = self
                .storage
                .load_snapshot_for_identity(
                    provider_id,
                    crate::providers::CacheIdentity::Resolved(identity),
                )
                .ok()??;
            Some(ProviderViewState::from_cache(snapshot, Some(identity)))
        });
        self.update_state(provider_id, |state| {
            if let Some(mut cached) = fallback {
                cached.last_attempt_at = state.last_attempt_at;
                *state = cached;
            }
            merge_refresh_result(state, result);
            if covered_key {
                state.covered = true;
                state.covered_identity.clone_from(&state.snapshot_identity);
            }
            if cache_error {
                state.error = Some(
                    "Usage refreshed, but the last successful snapshot could not be cached.".into(),
                );
                state.error_kind = Some(ProviderErrorKind::Storage);
            }
        });
        self.provider_state(provider_id)
    }

    fn is_fresh_this_session(&self, provider_id: &str) -> bool {
        self.last_live_refresh
            .lock()
            .ok()
            .and_then(|value| value.get(provider_id).copied())
            .is_some_and(|instant| instant.elapsed() < REFRESH_INTERVAL)
    }

    fn is_in_failure_backoff(&self, provider_id: &str) -> bool {
        self.last_failed_refresh
            .lock()
            .ok()
            .and_then(|value| value.get(provider_id).copied())
            .is_some_and(|instant| instant.elapsed() < FAILURE_RETRY_BACKOFF)
    }

    fn update_state(&self, provider_id: &str, update: impl FnOnce(&mut ProviderViewState)) {
        if let Ok(mut states) = self.states.write() {
            if let Some(state) = states.get_mut(provider_id) {
                update(state);
            }
        }
    }
}

struct RefreshFlight {
    state: Mutex<RefreshFlightState>,
    completed_tx: tokio::sync::watch::Sender<u64>,
}

#[derive(Default)]
struct RefreshFlightState {
    runner_active: bool,
    discard_current: bool,
    attempt_generation: Option<u64>,
    requested_generation: u64,
    completed_generation: u64,
}

fn settle_completed_generation(state: &mut RefreshFlightState, generation: u64) -> bool {
    state.completed_generation = generation;
    state.discard_current = false;
    state.attempt_generation = None;
    if state.requested_generation > state.completed_generation {
        state.attempt_generation = Some(state.completed_generation.saturating_add(1));
        true
    } else {
        state.runner_active = false;
        false
    }
}

impl RefreshFlight {
    fn discard_current(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .discard_current
    }

    fn finish(&self, generation: u64) -> bool {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let follow_up = settle_completed_generation(&mut state, generation);
        self.completed_tx.send_replace(generation);
        follow_up
    }

    fn new() -> Self {
        let (completed_tx, _) = tokio::sync::watch::channel(0);
        Self {
            state: Mutex::new(RefreshFlightState::default()),
            completed_tx,
        }
    }
}

fn validate_snapshot(
    registry: &ProviderRegistry,
    provider_id: &str,
    snapshot: ProviderSnapshot,
) -> Result<ProviderSnapshot, ProviderError> {
    let Some(definition) = registry.definition(provider_id) else {
        return Err(snapshot_contract_error());
    };
    if snapshot.provider_id != provider_id {
        return Err(snapshot_contract_error());
    }

    let quota_sources = definition
        .metrics
        .iter()
        .filter_map(|metric| match &metric.source {
            MetricSource::Quota { source_id, .. }
            | MetricSource::QuotaOrValue { source_id, .. } => Some(source_id.as_str()),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    let value_sources = definition
        .metrics
        .iter()
        .filter_map(|metric| match &metric.source {
            MetricSource::Value { source_id } | MetricSource::QuotaOrValue { source_id, .. } => {
                Some(source_id.as_str())
            }
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    let status_sources = definition
        .metrics
        .iter()
        .filter_map(|metric| match &metric.source {
            MetricSource::Status { source_id } => Some(source_id.as_str()),
            _ => None,
        })
        .collect::<std::collections::HashSet<_>>();
    if snapshot
        .quotas
        .iter()
        .any(|quota| !quota_sources.contains(quota.id.as_str()))
        || snapshot
            .value_metrics
            .iter()
            .any(|metric| !value_sources.contains(metric.id.as_str()))
        || snapshot
            .status_metrics
            .iter()
            .any(|metric| !status_sources.contains(metric.id.as_str()))
        || has_duplicate_ids(snapshot.quotas.iter().map(|metric| metric.id.as_str()))
        || has_duplicate_ids(
            snapshot
                .value_metrics
                .iter()
                .map(|metric| metric.id.as_str()),
        )
        || has_duplicate_ids(
            snapshot
                .status_metrics
                .iter()
                .map(|metric| metric.id.as_str()),
        )
        || snapshot.quotas.iter().any(|quota| {
            (quota.format == crate::models::QuotaFormat::Count
                && quota
                    .unit
                    .as_deref()
                    .is_none_or(|unit| unit.trim().is_empty()))
                || (quota.estimated
                    && quota
                        .source_note
                        .as_deref()
                        .is_none_or(|note| note.trim().is_empty()))
        })
        || snapshot
            .status_metrics
            .iter()
            .any(|metric| metric.text.trim().is_empty() || metric.label.trim().is_empty())
    {
        return Err(snapshot_contract_error());
    }
    Ok(snapshot)
}

fn has_duplicate_ids<'a>(mut ids: impl Iterator<Item = &'a str>) -> bool {
    let mut seen = std::collections::HashSet::new();
    ids.any(|id| !seen.insert(id))
}

fn snapshot_contract_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Internal,
        "Provider data does not match its registered metric contract.",
    )
}

fn merge_refresh_result(
    state: &mut ProviderViewState,
    result: Result<ProviderRefresh, ProviderError>,
) {
    state.covered = result.as_ref().is_err_and(|error| error.covered);
    state.covered_identity = None;
    match result {
        Ok(refresh) => {
            state.stale = refresh.source == SnapshotSource::Cache
                && (!refresh.snapshot.quotas.is_empty()
                    || !refresh.snapshot.value_metrics.is_empty());
            state.snapshot = Some(refresh.snapshot);
            state.snapshot_identity = refresh.cache_identity;
            state.account_label = refresh.account_label;
            state.source = refresh.source;
            state.error = None;
            state.error_kind = None;
        }
        Err(error) => {
            // Only keep a last-good reading if the failed request was for the same login.
            let switched = error.attempted_identity.is_some()
                && error.attempted_identity != state.snapshot_identity;
            if error.discards_snapshot() || switched {
                state.snapshot = None;
                state.snapshot_identity = None;
                state.account_label = None;
                state.source = SnapshotSource::None;
                state.stale = false;
            }
            if state.covered {
                state.covered_identity.clone_from(&error.attempted_identity);
            }
            state.error_kind = (!state.covered).then(|| error.kind());
            state.error = (!state.covered).then(|| error.to_string());
        }
    }
    state.refreshing = false;
}

fn update_staleness_from_snapshot_age(state: &mut ProviderViewState) {
    state.stale |= state.snapshot.as_ref().is_some_and(|snapshot| {
        Utc::now().signed_duration_since(snapshot.refreshed_at) >= STALE_AFTER
    });
}

#[cfg(test)]
mod tests {
    use std::{
        future::{poll_fn, Future},
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc, Condvar, Mutex,
        },
        task::Poll,
        thread,
        time::{Duration, Instant},
    };

    use chrono::Utc;
    use tempfile::tempdir;

    use super::{
        merge_refresh_result, validate_snapshot, ProviderService, RefreshReason,
        PROVIDER_REFRESH_TIMEOUT,
    };
    use crate::{
        models::{
            MetricDefinition, MetricSection, MetricSource, ProviderDefinition, ProviderErrorKind,
            ProviderSnapshot, ProviderViewState, QuotaFormat, QuotaWindow, SnapshotSource,
            StatusMetric, StatusTone, UsageHistory,
        },
        policy::{FAILURE_RETRY_BACKOFF, STALE_AFTER},
        providers::{
            AccountRefresh, ProviderError, ProviderRefresh, ProviderRegistry, UsageProvider,
        },
        settings::SettingsService,
        storage::Storage,
    };

    const TEST_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

    #[test]
    fn production_refresh_timeout_covers_the_longest_bounded_provider_flow() {
        assert!(PROVIDER_REFRESH_TIMEOUT >= Duration::from_secs(110));
    }

    struct SlowProvider {
        id: &'static str,
        calls: Arc<AtomicUsize>,
        active: Arc<AtomicUsize>,
        maximum: Arc<AtomicUsize>,
        delay: Duration,
    }

    struct GatedProvider {
        id: &'static str,
        joins_active_refresh: bool,
        calls: Arc<AtomicUsize>,
        active: Arc<AtomicUsize>,
        maximum: Arc<AtomicUsize>,
        gate: Arc<(Mutex<bool>, Condvar)>,
    }

    struct SequenceProvider {
        id: &'static str,
        calls: Arc<AtomicUsize>,
        failures_before_success: usize,
    }

    struct CredentialProvider {
        id: &'static str,
        credential: Arc<Mutex<Option<String>>>,
        calls: Arc<AtomicUsize>,
        active: Arc<AtomicUsize>,
        maximum: Arc<AtomicUsize>,
        delay: Duration,
    }

    struct AccountSwitchProvider {
        identity: String,
    }

    impl UsageProvider for SlowProvider {
        fn manual_refresh_only(&self) -> bool {
            self.id == "antigravity"
        }

        fn definition(&self) -> ProviderDefinition {
            test_definition(self.id)
        }

        fn has_local_credentials(&self) -> bool {
            true
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximum.fetch_max(active, Ordering::SeqCst);
            thread::sleep(self.delay);
            self.active.fetch_sub(1, Ordering::SeqCst);
            Ok(test_snapshot(self.id))
        }
    }

    impl UsageProvider for GatedProvider {
        fn is_connected_profile(&self) -> bool {
            crate::providers::is_account_provider_id(self.id)
        }

        fn account_identity(&self) -> Option<&str> {
            self.is_connected_profile().then_some("work")
        }

        fn definition(&self) -> ProviderDefinition {
            test_definition(self.id)
        }

        fn has_local_credentials(&self) -> bool {
            true
        }

        fn joins_active_refresh(&self) -> bool {
            self.joins_active_refresh
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximum.fetch_max(active, Ordering::SeqCst);

            let (released, signal) = &*self.gate;
            let released = released.lock().unwrap();
            let (released, _) = signal
                .wait_timeout_while(released, Duration::from_secs(2), |released| !*released)
                .unwrap();
            drop(released);

            self.active.fetch_sub(1, Ordering::SeqCst);
            let mut snapshot = test_snapshot(self.id);
            snapshot.plan = Some(format!("live-{call}"));
            Ok(snapshot)
        }
    }

    impl UsageProvider for SequenceProvider {
        fn definition(&self) -> ProviderDefinition {
            test_definition(self.id)
        }

        fn has_local_credentials(&self) -> bool {
            true
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            let call = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if call <= self.failures_before_success {
                Err(ProviderError::new(ProviderErrorKind::Network, "offline"))
            } else {
                Ok(test_snapshot(self.id))
            }
        }
    }

    impl UsageProvider for CredentialProvider {
        fn supports_api_key_configuration(&self) -> bool {
            true
        }

        fn cache_identity(&self) -> crate::providers::CacheIdentity<'_> {
            crate::providers::CacheIdentity::Unavailable
        }

        fn definition(&self) -> ProviderDefinition {
            test_definition(self.id)
        }

        fn has_local_credentials(&self) -> bool {
            self.credential.lock().unwrap().is_some()
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.maximum.fetch_max(active, Ordering::SeqCst);
            let credential = self.credential.lock().unwrap().clone();
            self.calls.fetch_add(1, Ordering::SeqCst);
            thread::sleep(self.delay);
            self.active.fetch_sub(1, Ordering::SeqCst);
            let mut snapshot = test_snapshot(self.id);
            snapshot.plan = credential;
            Ok(snapshot)
        }
    }

    impl UsageProvider for AccountSwitchProvider {
        fn definition(&self) -> ProviderDefinition {
            test_definition("codex")
        }

        fn has_local_credentials(&self) -> bool {
            true
        }

        fn supports_account_names(&self) -> bool {
            true
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            Ok(test_snapshot("codex"))
        }

        fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
            Ok(ProviderRefresh {
                snapshot: test_snapshot("codex"),
                source: SnapshotSource::Live,
                cache_identity: Some(self.identity.clone()),
                account_label: None,
                account: Some(AccountRefresh {
                    family: "codex",
                    provider_id: "codex",
                    identity: self.identity.clone(),
                }),
            })
        }
    }

    fn test_definition(id: &str) -> ProviderDefinition {
        ProviderDefinition {
            id: id.into(),
            display_name: id.into(),
            short_name: "T".into(),
            fallback_enabled: true,
            local_usage_source_note: None,
            links: vec![],
            metrics: vec![MetricDefinition::new(
                format!("{id}.session"),
                "Session",
                MetricSource::Quota {
                    source_id: "session".into(),
                    session_window: false,
                },
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                Some("S"),
                None,
            )],
        }
    }

    fn test_snapshot(provider_id: &str) -> ProviderSnapshot {
        ProviderSnapshot {
            provider_id: provider_id.into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        }
    }

    fn refresh_with_test_timeout(
        service: &Arc<ProviderService>,
        provider_id: &str,
        force: bool,
    ) -> ProviderViewState {
        tauri::async_runtime::block_on(async {
            tokio::time::timeout(TEST_WAIT_TIMEOUT, service.refresh(provider_id, force))
                .await
                .expect("refresh should not deadlock")
        })
    }

    fn wait_until(message: &str, predicate: impl Fn() -> bool) {
        let started = Instant::now();
        while !predicate() {
            assert!(started.elapsed() < TEST_WAIT_TIMEOUT, "{message}");
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn refresh_runner_is_idle(service: &ProviderService, provider_id: &str) -> bool {
        service
            .refresh_flights
            .lock()
            .unwrap()
            .get(provider_id)
            .and_then(|flight| flight.state.lock().ok())
            .is_some_and(|state| !state.runner_active)
    }

    #[test]
    fn failed_refresh_preserves_last_successful_snapshot_without_forcing_stale() {
        let snapshot = ProviderSnapshot {
            provider_id: "codex".into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        };
        let mut state = ProviderViewState {
            snapshot: Some(snapshot.clone()),
            account_label: Some("test@example.invalid".into()),
            ..ProviderViewState::default()
        };
        merge_refresh_result(
            &mut state,
            Err(ProviderError::new(ProviderErrorKind::Network, "offline")),
        );
        assert_eq!(state.snapshot, Some(snapshot));
        assert!(!state.stale);
        assert_eq!(state.error.as_deref(), Some("offline"));
        assert_eq!(state.error_kind, Some(ProviderErrorKind::Network));
        assert!(state.account_label.is_some());
        merge_refresh_result(
            &mut state,
            Err(
                ProviderError::new(ProviderErrorKind::Authentication, "changed account")
                    .without_snapshot(),
            ),
        );
        assert!(state.account_label.is_none());
    }

    #[test]
    fn deferred_key_cache_recovers_only_after_an_exact_offline_match() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let provider = Arc::new(CredentialProvider {
            id: "keyed",
            credential: Arc::new(Mutex::new(None)),
            calls: Arc::new(AtomicUsize::new(0)),
            active: Arc::new(AtomicUsize::new(0)),
            maximum: Arc::new(AtomicUsize::new(0)),
            delay: Duration::ZERO,
        });
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        storage
            .save_snapshot_for_identity(&test_snapshot("keyed"), Some("first"))
            .unwrap();
        let service = ProviderService::new(registry, storage.clone());
        assert!(service.provider_state("keyed").snapshot.is_none());
        let fail = |identity: &str| {
            let mut error = ProviderError::new(ProviderErrorKind::RateLimited, "Try later");
            error.attempted_identity = Some(identity.to_owned());
            service.apply_refresh_result("keyed", Err(error))
        };
        assert!(fail("other").snapshot.is_none());
        let recovered = fail("first");
        assert_eq!(recovered.source, SnapshotSource::Cache);
        assert_eq!(recovered.error_kind, Some(ProviderErrorKind::RateLimited));
        assert!(fail("other").snapshot.is_none());
        storage.save_snapshot(&test_snapshot("keyed")).unwrap();
        assert!(fail("first").snapshot.is_none());
    }

    #[test]
    fn cached_snapshot_staleness_is_based_on_snapshot_age() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let provider = Arc::new(SlowProvider {
            id: "cached",
            calls: Arc::new(AtomicUsize::new(0)),
            active: Arc::new(AtomicUsize::new(0)),
            maximum: Arc::new(AtomicUsize::new(0)),
            delay: Duration::ZERO,
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());

        storage.save_snapshot(&test_snapshot("cached")).unwrap();
        let fresh_service = ProviderService::new(registry.clone(), storage.clone());
        let fresh = fresh_service.state();
        let fresh = fresh.providers.get("cached").unwrap();
        assert_eq!(fresh.source, SnapshotSource::Cache);
        assert!(!fresh.stale);

        let mut old_snapshot = test_snapshot("cached");
        old_snapshot.refreshed_at = Utc::now() - STALE_AFTER - chrono::Duration::seconds(1);
        storage.save_snapshot(&old_snapshot).unwrap();
        let old_service = ProviderService::new(registry, storage);
        let old = old_service.state();
        assert!(old.providers.get("cached").unwrap().stale);
    }

    #[test]
    fn disabling_an_account_discards_its_late_reading_until_enabled_again() {
        check_disable_during_refresh(false);
    }

    #[test]
    fn reenabled_account_waits_for_the_old_request_and_gets_its_own_reading() {
        check_disable_during_refresh(true);
    }

    fn check_disable_during_refresh(reenable_immediately: bool) {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("db")).unwrap());
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let id = "codex@aaaaaaaa";
        let runtime = Arc::new(GatedProvider {
            id,
            joins_active_refresh: true,
            calls: calls.clone(),
            active: Default::default(),
            maximum: Default::default(),
            gate: gate.clone(),
        });
        let registry = Arc::new(
            ProviderRegistry::new(vec![
                Arc::new(AccountSwitchProvider {
                    identity: "personal".into(),
                }),
                runtime.clone(),
            ])
            .unwrap(),
        );
        let (settings, _) =
            SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
        let settings = Arc::new(settings);
        let set_enabled = |enabled| {
            let mut layout = settings.get();
            layout
                .providers
                .iter_mut()
                .find(|p| p.id == id)
                .unwrap()
                .enabled = enabled;
            settings.update(layout).unwrap();
        };
        set_enabled(true);
        let service = Arc::new(ProviderService::new_with_settings(
            registry,
            storage.clone(),
            settings.clone(),
        ));
        let worker = service.clone();
        let refresh = tauri::async_runtime::spawn(async move { worker.refresh(id, true).await });
        wait_until("account did not start refreshing", || {
            calls.load(Ordering::SeqCst) == 1
        });
        set_enabled(false);
        service.stop_disabled_refreshes(&[id.to_owned()]);
        assert!(!service.provider_state(id).refreshing);
        let next = reenable_immediately.then(|| {
            set_enabled(true);
            let worker = service.clone();
            let next = tauri::async_runtime::spawn(async move { worker.refresh(id, true).await });
            let flight = service.refresh_flights.lock().unwrap()[id].clone();
            wait_until("fresh reading was not queued", || {
                flight.state.lock().unwrap().requested_generation == 2
            });
            next
        });
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        let previous = tauri::async_runtime::block_on(refresh).unwrap();
        if let Some(next) = next {
            let current = tauri::async_runtime::block_on(next).unwrap();
            assert_eq!(current.snapshot.unwrap().plan.as_deref(), Some("live-2"));
            assert_eq!(runtime.maximum.load(Ordering::SeqCst), 1);
            return;
        }
        assert!(!previous.refreshing && previous.snapshot.is_none());
        assert!(storage.load_snapshot(id).unwrap().is_none());
        assert!(refresh_with_test_timeout(&service, id, true)
            .snapshot
            .is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        set_enabled(true);
        let current = refresh_with_test_timeout(&service, id, true);
        assert_eq!(current.snapshot.unwrap().plan.as_deref(), Some("live-2"));
    }

    #[test]
    fn removing_and_reconnecting_during_refresh_discards_the_old_result() {
        check_reconnect_during_refresh(false);
    }

    #[test]
    fn reconnecting_a_queued_profile_never_starts_the_old_worker() {
        check_reconnect_during_refresh(true);
    }

    fn check_reconnect_during_refresh(queued: bool) {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("db")).unwrap());
        let main = Arc::new(AccountSwitchProvider {
            identity: "personal".into(),
        });
        let registry = Arc::new(ProviderRegistry::new(vec![main]).unwrap());
        let (settings, _) =
            SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
        let service = Arc::new(ProviderService::new_with_settings(
            registry,
            storage.clone(),
            Arc::new(settings),
        ));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let id = "codex@aaaaaaaa";
        let connect = |plan: &str| {
            let runtime = Arc::new(GatedProvider {
                id,
                joins_active_refresh: false,
                calls: calls.clone(),
                active: Default::default(),
                maximum: Default::default(),
                gate: gate.clone(),
            });
            let mut snapshot = test_snapshot(id);
            snapshot.plan = Some(plan.to_owned());
            let reading = ProviderRefresh {
                snapshot,
                source: SnapshotSource::Live,
                cache_identity: Some("work".into()),
                account_label: None,
                account: None,
            };
            service
                .change_profile(
                    id,
                    "work",
                    Some((
                        runtime,
                        crate::settings::ProfileSource::Folder(directory.path().to_str().unwrap()),
                        reading,
                    )),
                )
                .unwrap();
        };
        connect("first");
        let late_automatic = service.apply_refresh_result(
            "codex",
            Ok(ProviderRefresh {
                snapshot: test_snapshot("codex"),
                source: SnapshotSource::Live,
                cache_identity: Some("work".into()),
                account_label: Some("work@example.invalid".into()),
                account: Some(AccountRefresh {
                    family: "codex",
                    provider_id: "codex",
                    identity: "work".into(),
                }),
            }),
        );
        assert!(late_automatic.covered && late_automatic.snapshot.is_none());
        assert_eq!(late_automatic.covered_identity.as_deref(), Some("work"));
        assert!(late_automatic.account_label.is_none());
        let previous = service.refresh_flights.lock().unwrap()[id].clone();
        let slots = queued.then(|| {
            service
                .profile_slots
                .try_acquire_many(super::MAX_CONCURRENT_PROFILE_REFRESHES as u32)
                .unwrap()
        });
        let worker = service.clone();
        let refresh = tauri::async_runtime::spawn(async move { worker.refresh(id, true).await });
        wait_until("refresh did not start", || {
            if queued {
                !refresh_runner_is_idle(&service, id)
            } else {
                calls.load(Ordering::SeqCst) == 1
            }
        });
        service.change_profile(id, "work", None).unwrap();
        let settings = service.settings.as_ref().unwrap();
        settings.activate_account("codex", "codex", "work").unwrap();
        connect("second");
        assert!(settings.active_account_identity("codex").is_none());
        assert_eq!(
            settings.active_account_identity(id).as_deref(),
            Some("work")
        );
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        if queued {
            let primary = tauri::async_runtime::block_on(service.refresh("codex", true));
            assert!(primary.snapshot.is_some());
        }
        drop(slots);
        tauri::async_runtime::block_on(refresh).unwrap();
        wait_until("old worker did not drain", || {
            Arc::strong_count(&previous) == 1
        });
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(!queued));
        let current = service.provider_state(id);
        assert_eq!(current.snapshot.unwrap().plan.as_deref(), Some("second"));
        assert!(!current.refreshing);
        let cached = storage
            .load_snapshot_for_identity(id, crate::providers::CacheIdentity::Resolved("work"))
            .unwrap()
            .unwrap();
        assert_eq!(cached.plan.as_deref(), Some("second"));
    }

    #[test]
    fn failed_cli_switch_drops_the_previous_reading_but_same_account_retries_keep_it() {
        let mut state = ProviderViewState::from_cache(test_snapshot("codex"), Some("member-key"));
        state.account_label = Some("personal@example.invalid".into());
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("member-key"));
        let fail = |identity: &str| {
            let mut error = ProviderError::new(ProviderErrorKind::Network, "Offline");
            error.attempted_identity = Some(identity.to_owned());
            Err(error)
        };
        merge_refresh_result(&mut state, fail("member-key"));
        assert!(state.snapshot.is_some() && state.account_label.is_some());
        merge_refresh_result(&mut state, fail("other-member"));
        assert!(state.snapshot.is_none() && state.account_label.is_none());
        assert!(state.snapshot_identity.is_none());
        assert_eq!(state.error_kind, Some(ProviderErrorKind::Network));
    }

    #[test]
    fn successful_refresh_switches_account_name_and_cache_without_a_restart() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let provider = Arc::new(AccountSwitchProvider {
            identity: "bbbbbbbb22222222".into(),
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let (settings, _) =
            SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
        let settings = Arc::new(settings);
        settings
            .activate_account("codex", "codex", "aaaaaaaa11111111")
            .unwrap();
        let mut renamed = settings.get();
        renamed.provider_names.insert("codex".into(), "GPT".into());
        settings
            .update_from_view(
                renamed,
                settings.settings_revision(),
                settings.account_revision(),
            )
            .unwrap();

        let service = Arc::new(ProviderService::new_with_settings(
            registry,
            storage.clone(),
            settings.clone(),
        ));
        let state = refresh_with_test_timeout(&service, "codex", true);

        assert!(state.error.is_none());
        assert!(!settings.get().provider_names.contains_key("codex"));
        assert!(storage
            .load_snapshot_for_identity(
                "codex",
                crate::providers::CacheIdentity::Resolved("bbbbbbbb22222222"),
            )
            .unwrap()
            .is_some());
        assert!(storage
            .load_snapshot_for_identity(
                "codex",
                crate::providers::CacheIdentity::Resolved("aaaaaaaa11111111"),
            )
            .unwrap()
            .is_none());
    }

    #[test]
    fn snapshot_contract_rejects_wrong_provider_and_unknown_sources() {
        let provider = SlowProvider {
            id: "contract",
            calls: Arc::new(AtomicUsize::new(0)),
            active: Arc::new(AtomicUsize::new(0)),
            maximum: Arc::new(AtomicUsize::new(0)),
            delay: Duration::ZERO,
        };
        let registry = ProviderRegistry::from_definitions(vec![provider.definition()]).unwrap();
        let snapshot = provider.refresh().unwrap();

        let mut wrong_provider = snapshot.clone();
        wrong_provider.provider_id = "other".into();
        assert!(validate_snapshot(&registry, "contract", wrong_provider).is_err());

        let mut unknown_source = snapshot;
        unknown_source.quotas.push(crate::models::QuotaWindow {
            id: "unknown".into(),
            label: "Unknown".into(),
            used_percent: 0.0,
            resets_at: None,
            period_seconds: 1,
            format: crate::models::QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        });
        assert!(validate_snapshot(&registry, "contract", unknown_source).is_err());
    }

    #[test]
    fn snapshot_contract_validates_dynamic_metric_metadata_and_unique_ids() {
        let definition = ProviderDefinition {
            id: "dynamic".into(),
            display_name: "Dynamic".into(),
            short_name: "D".into(),
            fallback_enabled: true,
            local_usage_source_note: None,
            links: Vec::new(),
            metrics: vec![
                MetricDefinition::quota(
                    "dynamic.searches",
                    "Web Searches",
                    "searches",
                    false,
                    true,
                    MetricSection::AlwaysVisible,
                    true,
                    "S",
                ),
                MetricDefinition::status(
                    "dynamic.extra",
                    "Extra Usage",
                    "extra",
                    true,
                    MetricSection::OnDemand,
                    false,
                    "E",
                ),
            ],
        };
        let registry = ProviderRegistry::from_definitions(vec![definition]).unwrap();
        let mut snapshot = test_snapshot("dynamic");
        snapshot.quotas.push(QuotaWindow {
            id: "searches".into(),
            label: "Web Searches".into(),
            used_percent: 25.0,
            resets_at: None,
            period_seconds: 86_400,
            format: QuotaFormat::Count,
            used_value: Some(25.0),
            limit_value: Some(100.0),
            unit: Some("searches".into()),
            estimated: false,
            source_note: None,
        });
        snapshot.status_metrics.push(StatusMetric {
            id: "extra".into(),
            label: "Extra Usage".into(),
            text: "2500 cap".into(),
            tone: StatusTone::Positive,
            subtitle: None,
        });

        assert!(validate_snapshot(&registry, "dynamic", snapshot.clone()).is_ok());

        let mut missing_unit = snapshot.clone();
        missing_unit.quotas[0].unit = Some(" ".into());
        assert!(validate_snapshot(&registry, "dynamic", missing_unit).is_err());

        let mut missing_estimate_source = snapshot.clone();
        missing_estimate_source.quotas[0].estimated = true;
        assert!(validate_snapshot(&registry, "dynamic", missing_estimate_source).is_err());

        let mut duplicate_quota = snapshot.clone();
        duplicate_quota
            .quotas
            .push(duplicate_quota.quotas[0].clone());
        assert!(validate_snapshot(&registry, "dynamic", duplicate_quota).is_err());

        let mut unknown_status = snapshot;
        unknown_status.status_metrics[0].id = "unknown".into();
        assert!(validate_snapshot(&registry, "dynamic", unknown_status).is_err());
    }

    #[test]
    fn group_refresh_only_visits_enabled_siblings_and_keeps_the_full_refresh_clock() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("db")).unwrap());
        let ids = ["codex", "codex@aaaaaaaa", "codex@bbbbbbbb", "claude"];
        let providers = ids
            .into_iter()
            .map(|id| {
                Arc::new(SlowProvider {
                    id,
                    calls: Default::default(),
                    active: Default::default(),
                    maximum: Default::default(),
                    delay: Duration::ZERO,
                }) as Arc<dyn UsageProvider>
            })
            .collect();
        let registry = Arc::new(ProviderRegistry::new(providers).unwrap());
        let (settings, _) =
            SettingsService::new_deferred(storage.clone(), registry.clone()).unwrap();
        let mut layout = settings.get();
        for p in &mut layout.providers {
            p.enabled = p.id != ids[2];
        }
        settings.update(layout).unwrap();
        let service = Arc::new(ProviderService::new_with_settings(
            registry,
            storage,
            Arc::new(settings),
        ));
        let mut reports = 0;
        let result = tauri::async_runtime::block_on(
            service.refresh_account_group("codex", |_| reports += 1),
        )
        .unwrap();
        assert_eq!(reports, 2);
        assert!(result.last_full_refresh_at.is_none());
        for (index, id) in ids.iter().enumerate() {
            assert_eq!(result.providers[*id].snapshot.is_some(), index < 2, "{id}");
        }
        assert!(tauri::async_runtime::block_on(
            service.refresh_account_group(ids[1], |_| unreachable!())
        )
        .is_none());
    }

    #[test]
    fn enabled_providers_refresh_in_parallel() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let providers = ["claude", "antigravity"]
            .into_iter()
            .map(|id| {
                Arc::new(SlowProvider {
                    id,
                    calls: calls.clone(),
                    active: active.clone(),
                    maximum: maximum.clone(),
                    delay: Duration::from_millis(75),
                }) as Arc<dyn UsageProvider>
            })
            .collect();
        let registry = Arc::new(ProviderRegistry::new(providers).unwrap());
        let service = Arc::new(ProviderService::new(registry, storage));

        tauri::async_runtime::block_on(service.refresh_enabled(
            &["claude".into(), "antigravity".into()],
            RefreshReason::Manual,
        ));

        assert_eq!(maximum.load(Ordering::SeqCst), 2);
        assert!(service.state().last_full_refresh_at.is_none());

        let completed = tauri::async_runtime::block_on(service.refresh_all(
            &["claude".into(), "antigravity".into()],
            RefreshReason::Manual,
        ));
        assert!(completed.last_full_refresh_at.is_some());
        let before = calls.load(Ordering::SeqCst);
        for reason in [RefreshReason::ProviderEnabled, RefreshReason::Scheduled] {
            tauri::async_runtime::block_on(service.refresh_all(&["antigravity".into()], reason));
        }
        assert_eq!(calls.load(Ordering::SeqCst), before);
    }

    #[test]
    fn timed_out_refresh_quarantines_the_late_worker_and_releases_waiters() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let mut cached = test_snapshot("slow");
        cached.plan = Some("cached".into());
        storage.save_snapshot(&cached).unwrap();

        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let provider = Arc::new(GatedProvider {
            id: "slow",
            joins_active_refresh: false,
            calls: calls.clone(),
            active: active.clone(),
            maximum: maximum.clone(),
            gate: gate.clone(),
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::with_refresh_timeout(
            registry,
            storage.clone(),
            Duration::from_millis(250),
        ));

        let (timed_out, queued) =
            tauri::async_runtime::block_on(async {
                let first_service = service.clone();
                let first = tauri::async_runtime::spawn(async move {
                    first_service.refresh("slow", true).await
                });
                tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                    while active.load(Ordering::SeqCst) == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("first refresh should start");
                let queued_service = service.clone();
                let queued = tauri::async_runtime::spawn(async move {
                    queued_service.refresh("slow", true).await
                });
                tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                    loop {
                        let queued = service
                            .refresh_flights
                            .lock()
                            .unwrap()
                            .get("slow")
                            .and_then(|flight| flight.state.lock().ok())
                            .is_some_and(|state| state.requested_generation >= 2);
                        if queued && active.load(Ordering::SeqCst) == 1 {
                            break;
                        }
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("forced follow-up should be queued before timeout");

                tokio::time::timeout(Duration::from_secs(1), async {
                    (first.await.unwrap(), queued.await.unwrap())
                })
                .await
                .expect("timeout should release active and queued waiters")
            });

        for state in [&timed_out, &queued] {
            assert_eq!(state.error.as_deref(), Some("Provider refresh timed out."));
            assert_eq!(state.error_kind, Some(ProviderErrorKind::Network));
            assert!(!state.stale);
            assert_eq!(
                state
                    .snapshot
                    .as_ref()
                    .and_then(|snapshot| snapshot.plan.as_deref()),
                Some("cached")
            );
        }
        {
            let flights = service.refresh_flights.lock().unwrap();
            let flight_state = flights["slow"].state.lock().unwrap();
            assert!(flight_state.runner_active);
            assert_eq!(flight_state.attempt_generation, None);
            assert_eq!(flight_state.completed_generation, 2);
            assert_eq!(flight_state.requested_generation, 2);
        }

        let quarantined = tauri::async_runtime::block_on(async {
            let tasks = (0..32)
                .map(|_| {
                    let service = service.clone();
                    tauri::async_runtime::spawn(async move { service.refresh("slow", true).await })
                })
                .collect::<Vec<_>>();
            tokio::time::timeout(Duration::from_secs(1), async {
                let mut states = Vec::with_capacity(tasks.len());
                for task in tasks {
                    states.push(task.await.unwrap());
                }
                states
            })
            .await
            .expect("quarantined refresh calls should return immediately")
        });
        assert!(quarantined
            .iter()
            .all(|state| state.error == timed_out.error));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
        assert_eq!(active.load(Ordering::SeqCst), 1);
        assert!(!refresh_runner_is_idle(&service, "slow"));

        let (released, signal) = &*gate;
        *released.lock().unwrap() = true;
        signal.notify_all();

        wait_until("timed-out refresh worker should drain", || {
            active.load(Ordering::SeqCst) == 0 && refresh_runner_is_idle(&service, "slow")
        });
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(refresh_runner_is_idle(&service, "slow"));
        assert_eq!(
            service
                .state()
                .providers
                .get("slow")
                .and_then(|state| state.snapshot.as_ref())
                .and_then(|snapshot| snapshot.plan.as_deref()),
            Some("cached")
        );
        assert_eq!(
            storage
                .load_snapshot("slow")
                .unwrap()
                .and_then(|snapshot| snapshot.plan),
            Some("cached".into())
        );

        let refreshed = refresh_with_test_timeout(&service, "slow", true);
        assert!(refreshed.error.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
        assert_eq!(
            refreshed
                .snapshot
                .as_ref()
                .and_then(|snapshot| snapshot.plan.as_deref()),
            Some("live-2")
        );
    }

    #[test]
    fn cancelled_refresh_keeps_single_flight_until_blocking_worker_finishes() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(SlowProvider {
            id: "cancelled",
            calls: calls.clone(),
            active: active.clone(),
            maximum: maximum.clone(),
            delay: Duration::from_millis(180),
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::with_refresh_timeout(
            registry,
            storage,
            Duration::from_secs(1),
        ));

        let first_service = service.clone();
        let first =
            tauri::async_runtime::spawn(
                async move { first_service.refresh("cancelled", true).await },
            );
        wait_until("cancelled refresh worker should start", || {
            active.load(Ordering::SeqCst) != 0
        });
        assert_eq!(active.load(Ordering::SeqCst), 1);

        first.abort();
        let _ = tauri::async_runtime::block_on(first);
        assert!(service
            .state()
            .providers
            .get("cancelled")
            .is_some_and(|state| state.refreshing));

        let retry = refresh_with_test_timeout(&service, "cancelled", true);
        assert!(!retry.refreshing);
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert!(retry.error.is_none());
    }

    #[test]
    fn concurrent_forced_waiters_coalesce_according_to_provider_policy() {
        check_concurrent_forced_waiters(false, 2);
        check_concurrent_forced_waiters(true, 1);
    }

    fn check_concurrent_forced_waiters(joins_active_refresh: bool, expected_calls: usize) {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let provider = Arc::new(GatedProvider {
            id: "lifecycle",
            joins_active_refresh,
            calls: calls.clone(),
            active: active.clone(),
            maximum: maximum.clone(),
            gate: gate.clone(),
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::new(registry, storage));

        tauri::async_runtime::block_on(async {
            tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                let mut first = std::pin::pin!(service.refresh("lifecycle", false));
                let mut second = std::pin::pin!(service.refresh("lifecycle", true));
                let mut third = std::pin::pin!(service.refresh("lifecycle", true));
                poll_fn(|context| {
                    assert!(first.as_mut().poll(context).is_pending());
                    assert!(second.as_mut().poll(context).is_pending());
                    assert!(third.as_mut().poll(context).is_pending());
                    Poll::Ready(())
                })
                .await;
                let (released, signal) = &*gate;
                *released.lock().unwrap() = true;
                signal.notify_all();
                assert!(first.await.error.is_none());
                assert!(second.await.error.is_none());
                assert!(third.await.error.is_none());
            })
            .await
            .expect("coalesced refreshes should not deadlock");
        });

        assert_eq!(calls.load(Ordering::SeqCst), expected_calls);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn forced_refresh_after_credential_change_returns_authoritative_snapshot() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let credential = Arc::new(Mutex::new(Some("old".to_owned())));
        let calls = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(CredentialProvider {
            id: "credential",
            credential: credential.clone(),
            calls: calls.clone(),
            active: active.clone(),
            maximum: maximum.clone(),
            delay: Duration::from_millis(60),
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::new(registry, storage));

        tauri::async_runtime::block_on(async {
            tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                let old_service = service.clone();
                let old_refresh = tauri::async_runtime::spawn(async move {
                    old_service.refresh("credential", true).await
                });
                tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                    while calls.load(Ordering::SeqCst) < 1 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("old-credential refresh should start");
                *credential.lock().unwrap() = Some("saved".to_owned());
                let saved = service.refresh("credential", true).await;
                assert_eq!(
                    saved.snapshot.and_then(|snapshot| snapshot.plan),
                    Some("saved".to_owned())
                );
                assert!(old_refresh.await.unwrap().error.is_none());

                let saved_service = service.clone();
                let saved_refresh = tauri::async_runtime::spawn(async move {
                    saved_service.refresh("credential", true).await
                });
                tokio::time::timeout(TEST_WAIT_TIMEOUT, async {
                    while calls.load(Ordering::SeqCst) < 3 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .expect("saved-credential refresh should start");
                *credential.lock().unwrap() = None;
                let deleted = service.refresh("credential", true).await;
                assert_eq!(deleted.snapshot.and_then(|snapshot| snapshot.plan), None);
                assert!(saved_refresh.await.unwrap().error.is_none());
            })
            .await
            .expect("credential refreshes should not deadlock");
        });

        assert_eq!(calls.load(Ordering::SeqCst), 4);
        assert_eq!(active.load(Ordering::SeqCst), 0);
        assert_eq!(maximum.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn progress_reports_every_provider_completion() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let active = Arc::new(AtomicUsize::new(0));
        let maximum = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let providers = [
            ("slow", Duration::from_millis(160)),
            ("fast", Duration::ZERO),
        ]
        .into_iter()
        .map(|(id, delay)| {
            Arc::new(SlowProvider {
                id,
                calls: calls.clone(),
                active: active.clone(),
                maximum: maximum.clone(),
                delay,
            }) as Arc<dyn UsageProvider>
        })
        .collect();
        let registry = Arc::new(ProviderRegistry::new(providers).unwrap());
        let service = Arc::new(ProviderService::with_refresh_timeout(
            registry,
            storage.clone(),
            Duration::from_millis(40),
        ));
        let observations = Arc::new(Mutex::new(Vec::new()));
        let observed = observations.clone();

        let final_state = tauri::async_runtime::block_on(service.refresh_enabled_with_progress(
            &["slow".into(), "fast".into()],
            RefreshReason::Manual,
            move |state| {
                observed.lock().unwrap().push(state.clone());
            },
        ));

        let observations = observations.lock().unwrap();
        assert_eq!(observations.len(), 2);
        let completed = observations.last().unwrap();
        assert!(completed
            .providers
            .get("fast")
            .and_then(|state| state.snapshot.as_ref())
            .is_some());
        assert_eq!(
            completed
                .providers
                .get("slow")
                .and_then(|state| state.error.as_deref()),
            Some("Provider refresh timed out.")
        );
        assert!(storage.load_snapshot("fast").unwrap().is_some());
        assert_eq!(
            final_state
                .providers
                .get("slow")
                .and_then(|state| state.error.as_deref()),
            Some("Provider refresh timed out.")
        );
        drop(observations);

        wait_until("timed-out progress worker should drain", || {
            active.load(Ordering::SeqCst) == 0 && refresh_runner_is_idle(&service, "slow")
        });
        assert_eq!(active.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn failed_provider_is_backed_off_but_force_and_expiry_retry() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(SequenceProvider {
            id: "failing",
            calls: calls.clone(),
            failures_before_success: usize::MAX,
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::new(registry, storage));

        tauri::async_runtime::block_on(service.refresh("failing", false));
        tauri::async_runtime::block_on(service.refresh("failing", false));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        tauri::async_runtime::block_on(service.refresh("failing", true));
        assert_eq!(calls.load(Ordering::SeqCst), 2);

        service.last_failed_refresh.lock().unwrap().insert(
            "failing".into(),
            std::time::Instant::now()
                .checked_sub(FAILURE_RETRY_BACKOFF)
                .unwrap(),
        );
        tauri::async_runtime::block_on(service.refresh("failing", false));
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn successful_retry_clears_failure_backoff() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let calls = Arc::new(AtomicUsize::new(0));
        let provider = Arc::new(SequenceProvider {
            id: "recovering",
            calls,
            failures_before_success: 1,
        }) as Arc<dyn UsageProvider>;
        let registry = Arc::new(ProviderRegistry::new(vec![provider]).unwrap());
        let service = Arc::new(ProviderService::new(registry, storage));

        tauri::async_runtime::block_on(service.refresh("recovering", false));
        assert!(service
            .last_failed_refresh
            .lock()
            .unwrap()
            .contains_key("recovering"));

        let recovered = tauri::async_runtime::block_on(service.refresh("recovering", true));
        assert!(recovered.error.is_none());
        assert!(!service
            .last_failed_refresh
            .lock()
            .unwrap()
            .contains_key("recovering"));
    }
}
