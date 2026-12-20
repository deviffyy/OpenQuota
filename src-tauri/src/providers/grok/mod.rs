mod auth;
mod client;
pub(crate) mod device;
mod local_usage;
mod mapper;
pub(crate) mod profiles;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use thiserror::Error;

use crate::{
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind, ProviderLink,
        ProviderSnapshot, UsagePeriodSelection,
    },
    pricing::PricingStore,
    providers::log_usage::scan_or_cached_usage,
    storage::Storage,
};

use self::{
    auth::{GrokAuthState, GrokAuthStore},
    client::GrokClient,
    local_usage::GrokLogUsageScanner,
    mapper::{map_credits, plan_name},
};

use super::folder_profile::{verified_reading, FolderProfile};
use super::{CacheIdentity, ProviderError, ProviderRefresh, RegistrySnapshot, UsageProvider};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "grok".into(),
        display_name: "Grok".into(),
        short_name: "G".into(),
        fallback_enabled: false,
        local_usage_source_note: Some("From your Grok logs (estimated)".into()),
        links: vec![ProviderLink::new("Usage", "https://grok.com/?_s=usage")],
        metrics: vec![
            MetricDefinition::quota(
                "grok.weekly",
                "Weekly",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                false,
                "W",
            ),
            MetricDefinition::status(
                "grok.payAsYouGo",
                "Extra Usage",
                "payAsYouGo",
                true,
                MetricSection::OnDemand,
                false,
                "E",
            ),
            MetricDefinition::trend("grok.trend"),
            MetricDefinition::usage(
                "grok.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "grok.yesterday",
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                "grok.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
        ],
    }
}

#[derive(Debug, Error)]
pub(crate) enum GrokError {
    #[error("Grok is not logged in. Run `grok login`.")]
    NotLoggedIn,
    #[error("Grok login data is invalid. Run `grok login` again.")]
    InvalidAuth,
    #[error("Grok login changed during refresh. Refresh again.")]
    LoginChanged,
    #[error("Choose a separate Grok folder with exactly one login.")]
    AmbiguousProfile,
    #[error("Grok did not identify this login. Sign in to the CLI and try again.")]
    MissingIdentity,
    #[error("This folder now belongs to another Grok account. Relink the original folder or add a new account.")]
    DifferentAccount,
    #[error("Sign in again with the Grok CLI in the linked folder, then refresh.")]
    RenewProfile,
    #[error("Grok login expired. Run `grok login` again.")]
    Expired,
    #[error("Refreshed Grok credentials could not be saved.")]
    AuthWrite,
    #[error("Could not reach Grok. Check your internet connection.")]
    ConnectionFailed,
    #[error("Grok returned an invalid billing response.")]
    InvalidResponse,
    #[error("Grok billing request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("Local Grok usage logs could not be processed.")]
    LocalUsage,
    #[error("OpenQuota cache is unavailable.")]
    Storage,
}

impl From<crate::storage::StorageError> for GrokError {
    fn from(_: crate::storage::StorageError) -> Self {
        Self::Storage
    }
}

pub struct GrokProvider {
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    auth: GrokAuthStore,
    cache_scope: Option<String>,
    profile: Option<FolderProfile>,
    plan: super::AccountPlan,
    client: GrokClient,
    log_usage: Option<GrokLogUsageScanner>,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl GrokProvider {
    pub fn new(storage: Arc<Storage>, pricing: Arc<PricingStore>) -> Result<Self, GrokError> {
        let (root, cache_scope) = Self::automatic_root();
        let mut provider = Self::at_root(storage, pricing, GrokClient::new()?, &root);
        provider.cache_scope = cache_scope;
        Ok(provider)
    }

    fn automatic_root() -> (PathBuf, Option<String>) {
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
            .unwrap_or_default();
        Self::resolve_root(
            &home,
            crate::provider_environment::value("GROK_HOME").as_deref(),
        )
    }

    fn resolve_root(home: &Path, configured: Option<&str>) -> (PathBuf, Option<String>) {
        match configured.map(str::trim).filter(|value| !value.is_empty()) {
            Some(path) => (
                PathBuf::from(path),
                Some(crate::hashing::sha256_hex(path.as_bytes())),
            ),
            None => (home.join(".grok"), None),
        }
    }

    fn at_root(
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        client: GrokClient,
        root: &Path,
    ) -> Self {
        Self {
            storage,
            pricing,
            auth: GrokAuthStore::for_path(root.join("auth.json")),
            profile: None,
            plan: Default::default(),
            cache_scope: None,
            client,
            log_usage: Some(GrokLogUsageScanner::for_path(
                root.join("logs").join("unified.jsonl"),
            )),
            now: Arc::new(Utc::now),
        }
    }

    #[cfg(test)]
    fn with_dependencies(
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        auth: GrokAuthStore,
        client: GrokClient,
        log_usage: GrokLogUsageScanner,
        now: DateTime<Utc>,
    ) -> Self {
        Self {
            storage,
            pricing,
            auth,
            profile: None,
            plan: Default::default(),
            cache_scope: None,
            client,
            log_usage: Some(log_usage),
            now: Arc::new(move || now),
        }
    }

    fn provider_id(&self) -> &str {
        self.profile.as_ref().map_or("grok", |profile| &profile.id)
    }

    fn read(&self, multiple: bool) -> Result<ProviderRefresh, GrokError> {
        let now = (self.now)();
        let candidates = self.auth.load_candidates()?;
        crate::app_debug!(
            "auth:grok",
            "credential candidates loaded ({})",
            candidates.len()
        );
        if let Some(profile) = &self.profile {
            let [state] = candidates.as_slice() else {
                return Err(GrokError::AmbiguousProfile);
            };
            if auth::login(state).is_none_or(|(id, _)| id != profile.identity) {
                return Err(GrokError::DifferentAccount);
            }
        }
        let mut last_auth_error = None;
        for mut state in candidates {
            let result = self.refresh_candidate(&mut state, now);
            self.auth
                .current_document(&state)
                .map_err(|_| GrokError::LoginChanged)?;
            match result {
                Ok(snapshot) => {
                    if multiple {
                        let (identity, label) =
                            auth::login(&state).ok_or(GrokError::MissingIdentity)?;
                        return Ok(verified_reading(
                            "grok",
                            self.profile.as_ref(),
                            snapshot,
                            identity,
                            label,
                        ));
                    }
                    return Ok(ProviderRefresh {
                        snapshot,
                        cache_identity: self.cache_scope.clone(),
                        account_label: None,
                        source: crate::models::SnapshotSource::Live,
                        account: None,
                    });
                }
                Err(error @ (GrokError::Expired | GrokError::InvalidAuth)) => {
                    last_auth_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_auth_error.unwrap_or(GrokError::InvalidAuth))
    }

    fn refresh_candidate(
        &self,
        state: &mut GrokAuthState,
        now: DateTime<Utc>,
    ) -> Result<ProviderSnapshot, GrokError> {
        let mut warnings = Vec::new();
        let read_only = self.profile.is_some() && !self.auth.is_managed();
        if read_only {
            if self.auth.is_expired(state, now) {
                return Err(GrokError::RenewProfile);
            }
        } else if self.auth.needs_refresh(state, now) {
            if let Err(error) = self.refresh_access_token(state, now, &mut warnings) {
                if matches!(error, GrokError::LoginChanged) {
                    return Err(error);
                }
                if self.auth.is_expired(state, now) {
                    return Err(GrokError::Expired);
                }
                crate::app_warn!(
                    "auth:grok",
                    "proactive token refresh failed; trying the current access token ({error})"
                );
            }
        }

        let mut credits = self.client.fetch_credits(&state.token)?;
        if matches!(
            credits.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            if read_only {
                return Err(GrokError::RenewProfile);
            }
            self.refresh_access_token(state, now, &mut warnings)?;
            credits = self.client.fetch_credits(&state.token)?;
        }
        let mapped = map_credits(&credits)?;
        let fetch_plan = || {
            self.client
                .fetch_settings(&state.token)
                .ok()
                .as_ref()
                .and_then(plan_name)
        };
        // The automatic login can change between refreshes. Only linked
        // profiles are permanently bound to a single verified subject.
        let plan = if self.profile.is_some() {
            self.plan.read(std::time::Instant::now(), fetch_plan)
        } else {
            fetch_plan()
        };
        let usage = if let Some(log_usage) = &self.log_usage {
            let pricing = self.pricing.current();
            scan_or_cached_usage(
                &self.storage,
                self.provider_id(),
                self.cache_identity(),
                "Grok",
                || log_usage.scan(&self.storage, self.provider_id(), now, &pricing),
                &mut warnings,
            )
        } else {
            Default::default()
        };
        Ok(ProviderSnapshot {
            provider_id: self.provider_id().into(),
            plan,
            quotas: mapped.quotas,
            value_metrics: Vec::new(),
            status_metrics: mapped.status_metrics,
            notices: Vec::new(),
            usage,
            warnings,
            refreshed_at: now,
        })
    }

    fn refresh_access_token(
        &self,
        state: &mut GrokAuthState,
        now: DateTime<Utc>,
        warnings: &mut Vec<String>,
    ) -> Result<(), GrokError> {
        let refresh_token = self
            .auth
            .refresh_token(state)
            .ok_or(GrokError::Expired)?
            .to_owned();
        let client_id = self.auth.client_id(state);
        let refreshed = self.client.refresh_token(&refresh_token, &client_id)?;
        self.auth.update_from_refresh(
            state,
            refreshed.access_token,
            refreshed.refresh_token,
            refreshed.id_token,
            refreshed.expires_in,
            now,
        );
        if self.profile.as_ref().is_some_and(|profile| {
            auth::login(state).is_none_or(|(identity, _)| identity != profile.identity)
        }) {
            return Err(GrokError::LoginChanged);
        }
        if let Err(error) = self.auth.save(state) {
            if !matches!(error, GrokError::AuthWrite) {
                return Err(GrokError::LoginChanged);
            }
            crate::app_error!(
                "auth:grok",
                "failed to persist rotated credentials; using them for this session only"
            );
            warnings.push(
                "The refreshed Grok login is active for this session but could not be saved."
                    .into(),
            );
        }
        Ok(())
    }
}

impl UsageProvider for GrokProvider {
    fn definition(&self) -> ProviderDefinition {
        self.profile
            .as_ref()
            .map_or_else(definition, |profile| profile.definition(definition()))
    }

    fn is_local_profile(&self) -> bool {
        self.profile.is_some()
    }

    fn is_browser_profile(&self) -> bool {
        self.auth.is_managed()
    }

    fn supports_account_names(&self) -> bool {
        self.profile.is_some()
    }

    fn account_identity(&self) -> Option<&str> {
        self.profile
            .as_ref()
            .map(|profile| profile.identity.as_str())
    }

    fn cache_identity(&self) -> CacheIdentity<'_> {
        if let Some(identity) = self.account_identity() {
            return CacheIdentity::Resolved(identity);
        }
        self.cache_scope
            .as_deref()
            .map_or(CacheIdentity::Unscoped, CacheIdentity::Resolved)
    }

    fn has_local_credentials(&self) -> bool {
        self.profile.is_some() || self.auth.has_local_credentials()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|reading| reading.snapshot)
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        self.read(self.profile.is_some())
            .map_err(|error| match error {
                GrokError::Expired | GrokError::InvalidAuth | GrokError::NotLoggedIn
                    if self.auth.is_managed() =>
                {
                    ProviderError::new(
                        ProviderErrorKind::Authentication,
                        "Sign in to this Grok account again.",
                    )
                    .without_snapshot()
                }
                _ => ProviderError::from(error),
            })
    }

    fn refresh_for_catalog(
        &self,
        catalog: &RegistrySnapshot,
    ) -> Result<ProviderRefresh, ProviderError> {
        if self.profile.is_some() || !catalog.has_profiles("grok") {
            return self.refresh_for_service();
        }
        self.read(true)
            .map_err(|error| ProviderError::from(error).without_snapshot())
    }
}

impl From<GrokError> for ProviderError {
    fn from(error: GrokError) -> Self {
        let kind = match error {
            GrokError::NotLoggedIn
            | GrokError::InvalidAuth
            | GrokError::LoginChanged
            | GrokError::AmbiguousProfile
            | GrokError::MissingIdentity
            | GrokError::DifferentAccount
            | GrokError::RenewProfile => {
                return ProviderError::from_display(ProviderErrorKind::Authentication, error)
                    .without_snapshot();
            }
            GrokError::Expired => ProviderErrorKind::Authentication,
            GrokError::AuthWrite => ProviderErrorKind::CredentialStorage,
            GrokError::RequestFailed(429) => ProviderErrorKind::RateLimited,
            GrokError::RequestFailed(_) | GrokError::ConnectionFailed => ProviderErrorKind::Network,
            GrokError::InvalidResponse => ProviderErrorKind::InvalidResponse,
            GrokError::LocalUsage => ProviderErrorKind::LocalData,
            GrokError::Storage => ProviderErrorKind::Storage,
        };
        ProviderError::from_display(kind, error)
    }
}

#[cfg(test)]
mod tests;
