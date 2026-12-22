pub(crate) mod activity;
pub mod auth;
pub(crate) mod browser;
pub mod client;
pub mod local_usage;
pub mod mapper;
pub(crate) mod profiles;
mod reports;
pub mod reset_claim;

use std::sync::Arc;

use chrono::Utc;
use thiserror::Error;

use crate::{
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderLink, ProviderSnapshot,
        UsagePeriodSelection,
    },
    pricing::PricingStore,
    storage::Storage,
};

use self::{
    auth::CodexAuthState, client::CodexClient, local_usage::scan_local_usage, mapper::map_usage,
};
use crate::providers::{
    log_usage::scan_or_cached_usage,
    rate_limit::{RateLimited, RateLimits},
    ProviderError, ProviderRefresh,
};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "codex".into(),
        display_name: "Codex".into(),
        short_name: "Cx".into(),
        fallback_enabled: true,
        local_usage_source_note: Some("From your Codex logs (estimated)".into()),
        links: vec![
            ProviderLink::new("Status", "https://status.openai.com/"),
            ProviderLink::new("Dashboard", "https://chatgpt.com/codex/settings/usage"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "codex.session",
                "Session",
                "session",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "S",
            ),
            MetricDefinition::quota(
                "codex.weekly",
                "Weekly",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "W",
            ),
            MetricDefinition::quota(
                "codex.spark",
                "Spark",
                "spark",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "Sp",
            ),
            MetricDefinition::quota(
                "codex.sparkWeekly",
                "Spark Weekly",
                "sparkWeekly",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "SW",
            ),
            MetricDefinition::quota(
                "codex.creditLimit",
                "Credit Limit",
                "creditLimit",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "CL",
            ),
            MetricDefinition::trend("codex.trend"),
            MetricDefinition::value(
                "codex.credits",
                "Extra Usage",
                "credits",
                true,
                MetricSection::OnDemand,
                false,
                "E",
                None,
            )
            .hide_when_missing(),
            MetricDefinition::value(
                "codex.rateLimitResets",
                "Rate Limit Resets",
                "rateLimitResets",
                true,
                MetricSection::OnDemand,
                false,
                "R",
                Some("resets"),
            ),
            MetricDefinition::usage(
                "codex.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "codex.yesterday",
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                "codex.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
        ],
    }
}

#[derive(Debug, Error)]
pub enum CodexError {
    #[error("Install or update the Codex CLI to sign in with ChatGPT.")]
    CliUnavailable,
    #[error("Codex could not complete this request. Retry or update the Codex CLI.")]
    CliRequestFailed,
    #[error("Codex could not start the browser callback. Try a device code.")]
    LoginPortBusy,
    #[error("Codex is busy. Wait a bit before retrying.")]
    Busy,
    #[error(transparent)]
    RateLimited(#[from] RateLimited),
    #[error("Access denied. Check your Codex workspace permissions.")]
    AccessDenied,
    #[error("Codex sign-in failed. Check your system keyring and try again.")]
    SignInFailed,
    #[error("Sign-in timed out. Try again.")]
    SignInTimeout,
    #[error("This Codex session expired. Sign in again in Accounts.")]
    SessionExpired,
    #[error("Could not verify the user and workspace. Update the Codex CLI and try again.")]
    UnverifiedAccount,
    #[error("Not logged in. Run `codex` to authenticate.")]
    NotLoggedIn,
    #[error(
        "Subscription usage is unavailable for API-key-only logins. Sign in to Codex with ChatGPT."
    )]
    ApiKeyOnly,
    #[error("Your Codex access token expired. Run `codex` to sign in again.")]
    TokenExpired,
    #[error("Codex auth data is invalid. Run `codex` to sign in again.")]
    InvalidAuth,
    #[error("The Codex account changed while usage was refreshing. Refresh again.")]
    AccountChanged,
    #[error("This Codex profile now belongs to a different account. Reconnect it in Accounts.")]
    ProfileChanged,
    #[error("This account is already displayed by a connected profile.")]
    AlreadyLinked,
    #[error("Codex usage request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("Codex returned an invalid usage response.")]
    InvalidResponse,
    #[error("This report is unavailable for this plan or sign-in method.")]
    ReportUnavailable,
    #[error("Could not connect to Codex. Check your internet connection.")]
    ConnectionFailed,
    #[error("Local Codex usage logs could not be processed.")]
    LocalUsage,
    #[error("OpenQuota cache is unavailable.")]
    Storage,
}

impl From<crate::storage::StorageError> for CodexError {
    fn from(_: crate::storage::StorageError) -> Self {
        Self::Storage
    }
}

pub struct CodexProvider {
    limits: RateLimits,
    profile: Option<profiles::Profile>,
    account_identity: Option<String>,
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    client: CodexClient,
}

impl CodexProvider {
    pub fn new(storage: Arc<Storage>, pricing: Arc<PricingStore>) -> Result<Self, CodexError> {
        let account_identity = Self::launch_identity(
            &storage,
            CodexAuthState::load_candidates().unwrap_or_default(),
        )?;
        Ok(Self {
            limits: RateLimits::default(),
            profile: None,
            account_identity,
            storage,
            pricing,
            client: CodexClient::new()?,
        })
    }

    fn launch_identity(
        storage: &Storage,
        candidates: Vec<CodexAuthState>,
    ) -> Result<Option<String>, CodexError> {
        let single_account = profiles::connected(storage)?.is_empty();
        // With multiple profiles a later credential cannot stand in for an
        // ambiguous first one. Use the same candidate the refresh will check.
        let Some(login) = candidates
            .into_iter()
            .find(|auth| !single_account || auth.account_identity().is_some())
        else {
            return Ok(None);
        };
        let Ok(Some(identity)) = login.usage_identity(single_account) else {
            return Ok(None);
        };
        if let Some(legacy) = login.workspace_key().filter(|key| key != &identity) {
            storage.upgrade_account_record("codex", &legacy, &identity)?;
        }
        crate::providers::remember_default_account(storage, "codex", &identity)?;
        Ok(Some(identity))
    }

    fn refresh_with_identity(&self) -> Result<ProviderRefresh, ProviderError> {
        if let Some(profile) = self.profile.as_ref().filter(|p| p.browser) {
            let identity = self
                .account_identity
                .as_deref()
                .ok_or(CodexError::UnverifiedAccount)?;
            self.limits.check(identity).map_err(CodexError::from)?;
            let reading =
                match tauri::async_runtime::block_on(browser::refresh(&profile.home, identity)) {
                    Err(CodexError::Busy) => {
                        return Err(
                            CodexError::RateLimited(self.limits.record(identity, None)).into()
                        )
                    }
                    result => result?,
                };
            self.limits.clear(identity);
            return Ok(reading.into_refresh(&profile.id));
        }
        let candidates = match &self.profile {
            Some(profile) => vec![profile.login(self.account_identity.as_deref())?],
            None => CodexAuthState::load_candidates()?,
        };
        self.refresh_candidates(candidates)
    }

    fn refresh_candidates(
        &self,
        candidates: Vec<CodexAuthState>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let now = Utc::now();
        crate::app_debug!(
            "auth:codex",
            "credential candidates loaded ({})",
            candidates.len()
        );
        let connected = if self.profile.is_none() {
            profiles::connected(&self.storage)?
        } else {
            Vec::new()
        };
        let single_account = self.profile.is_none() && connected.is_empty();
        let mut last_auth_error = None;
        for auth in candidates {
            let identity = auth.usage_identity(single_account)?;
            if connected
                .iter()
                .any(|(key, _)| Some(key) == identity.as_ref())
            {
                let mut duplicate = ProviderError::from(CodexError::AlreadyLinked);
                duplicate.attempted_identity = identity;
                return Err(duplicate);
            }
            let result = self.refresh_candidate(&auth, now, identity.as_deref(), single_account);
            // Failed requests can retain the last reading, so verify its owner on both paths.
            if let Some(profile) = &self.profile {
                profile.login(identity.as_deref())?;
            } else {
                Self::ensure_candidate_source_current(&auth, identity.as_deref(), single_account)?;
            }
            match result {
                Ok(snapshot) => {
                    return Ok(ProviderRefresh {
                        snapshot,
                        source: crate::models::SnapshotSource::Live,
                        cache_identity: identity.clone(),
                        account_label: auth.account_label(),
                        account: identity.filter(|_| self.profile.is_none()).map(|identity| {
                            crate::providers::AccountRefresh {
                                family: "codex",
                                provider_id: "codex",
                                identity,
                            }
                        }),
                    })
                }
                Err(error) => {
                    let expired = matches!(error, CodexError::TokenExpired);
                    let mut error = ProviderError::from(error);
                    if self.profile.is_none() {
                        if identity.is_none() {
                            error = error.without_snapshot();
                        }
                        error.attempted_identity = identity;
                    }
                    if !expired {
                        return Err(error);
                    }
                    last_auth_error = Some(error);
                }
            }
        }
        Err(last_auth_error.unwrap_or_else(|| CodexError::NotLoggedIn.into()))
    }

    fn ensure_candidate_source_current(
        auth: &CodexAuthState,
        expected: Option<&str>,
        single_account: bool,
    ) -> Result<(), CodexError> {
        let current = auth.reload().map_err(|_| CodexError::AccountChanged)?;
        let observed = current.usage_identity(single_account)?;
        validate_account_identity(expected, observed.as_deref())
    }

    fn refresh_candidate(
        &self,
        auth: &CodexAuthState,
        now: chrono::DateTime<Utc>,
        account_identity: Option<&str>,
        single_account: bool,
    ) -> Result<ProviderSnapshot, CodexError> {
        let mut warnings = Vec::new();

        let key = account_identity.unwrap_or_default();
        self.limits.check(key)?;

        let response = self
            .client
            .fetch_usage(&auth.access_token, auth.account_id.as_deref())?;
        if response.status.as_u16() == 429 {
            return Err(self
                .limits
                .record(key, response.headers.get("retry-after").map(String::as_str))
                .into());
        }
        let reset_credits = if response.status.is_success() {
            self.client
                .fetch_reset_credits(&auth.access_token, auth.account_id.as_deref())
                .ok()
        } else {
            None
        };
        let mapped = map_usage(&response, reset_credits.as_ref(), now)?;
        self.limits.clear(key);
        let id = self.profile.as_ref().map_or("codex", |p| p.id.as_str());
        let usage = if single_account {
            scan_or_cached_usage(
                &self.storage,
                id,
                account_identity
                    .map(crate::providers::CacheIdentity::Resolved)
                    .unwrap_or(crate::providers::CacheIdentity::Unavailable),
                "Codex",
                || scan_local_usage(&self.storage, now, &self.pricing.current()),
                &mut warnings,
            )
        } else {
            Default::default()
        };
        Ok(ProviderSnapshot {
            provider_id: id.to_owned(),
            plan: mapped.plan,
            quotas: mapped.quotas,
            value_metrics: mapped.value_metrics,
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage,
            warnings,
            refreshed_at: now,
        })
    }
}

fn validate_account_identity(
    expected: Option<&str>,
    observed: Option<&str>,
) -> Result<(), CodexError> {
    (expected == observed)
        .then_some(())
        .ok_or(CodexError::AccountChanged)
}

impl From<CodexError> for ProviderError {
    fn from(error: CodexError) -> Self {
        use crate::models::ProviderErrorKind as Kind;

        let kind = match error {
            CodexError::LoginPortBusy
            | CodexError::SignInFailed
            | CodexError::SignInTimeout
            | CodexError::SessionExpired
            | CodexError::UnverifiedAccount
            | CodexError::NotLoggedIn
            | CodexError::TokenExpired
            | CodexError::InvalidAuth
            | CodexError::AccountChanged
            | CodexError::ProfileChanged
            | CodexError::AlreadyLinked => Kind::Authentication,
            CodexError::ApiKeyOnly | CodexError::AccessDenied | CodexError::ReportUnavailable => {
                Kind::Permission
            }
            CodexError::RequestFailed(429) | CodexError::Busy | CodexError::RateLimited(_) => {
                Kind::RateLimited
            }
            CodexError::RequestFailed(_) | CodexError::ConnectionFailed => Kind::Network,
            CodexError::InvalidResponse => Kind::InvalidResponse,
            CodexError::CliUnavailable | CodexError::CliRequestFailed | CodexError::LocalUsage => {
                Kind::LocalData
            }
            CodexError::Storage => Kind::Storage,
        };
        let failure = Self::from_display(kind, &error);
        match error {
            CodexError::AlreadyLinked => failure.covered_by_another_account(),
            CodexError::AccountChanged
            | CodexError::ProfileChanged
            | CodexError::NotLoggedIn
            | CodexError::ApiKeyOnly
            | CodexError::InvalidAuth
            | CodexError::UnverifiedAccount => failure.without_snapshot(),
            _ => failure,
        }
    }
}

impl crate::providers::UsageProvider for CodexProvider {
    fn definition(&self) -> ProviderDefinition {
        self.profile
            .as_ref()
            .map_or_else(definition, profiles::Profile::definition)
    }

    fn has_local_credentials(&self) -> bool {
        match &self.profile {
            Some(profile) if profile.browser => profile.home.is_dir(),
            Some(profile) => profile.login(self.account_identity.as_deref()).is_ok(),
            None => CodexAuthState::has_local_credentials(),
        }
    }

    fn cache_identity(&self) -> crate::providers::CacheIdentity<'_> {
        self.account_identity
            .as_deref()
            .map(crate::providers::CacheIdentity::Resolved)
            .unwrap_or(crate::providers::CacheIdentity::Unavailable)
    }

    fn supports_account_names(&self) -> bool {
        true
    }

    fn is_connected_profile(&self) -> bool {
        self.profile.is_some()
    }

    fn joins_active_refresh(&self) -> bool {
        self.profile.is_some()
    }

    fn is_browser_profile(&self) -> bool {
        self.profile.as_ref().is_some_and(|p| p.browser)
    }

    fn shared_history(&self, enabled: &[String]) -> Option<crate::models::UsageHistory> {
        let homes = profiles::connected(&self.storage)
            .ok()?
            .into_iter()
            .filter_map(|(key, source)| match source {
                profiles::Connection::Folder(p) => Some((key, p)),
                profiles::Connection::Browser { .. } => None,
            })
            .filter(|(identity, profile)| {
                enabled.contains(&profile.id) && profile.login(Some(identity)).is_ok()
            })
            .map(|(_, profile)| (profile.id, profile.home))
            .collect::<Vec<_>>();
        local_usage::scan_history(
            &self.storage,
            Utc::now(),
            &self.pricing.current(),
            enabled.iter().any(|id| id == "codex"),
            &homes,
        )
        .ok()
    }

    fn account_identity(&self) -> Option<&str> {
        self.account_identity.as_deref()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_with_identity().map(|reading| reading.snapshot)
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        self.refresh_with_identity()
    }
}

#[cfg(test)]
mod account_tests {
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::{validate_account_identity, CodexClient, CodexError, CodexProvider};
    use crate::{
        pricing::PricingStore,
        providers::{CacheIdentity, UsageProvider},
        storage::Storage,
    };

    #[test]
    fn a_missing_or_unverifiable_login_discards_the_last_reading() {
        for error in [
            CodexError::NotLoggedIn,
            CodexError::ApiKeyOnly,
            CodexError::InvalidAuth,
            CodexError::UnverifiedAccount,
        ] {
            assert!(super::ProviderError::from(error).discards_snapshot());
        }
        assert!(!super::ProviderError::from(CodexError::Busy).discards_snapshot());
    }

    #[test]
    fn pinned_account_rejects_a_different_or_unreadable_login() {
        assert!(validate_account_identity(Some("account-a"), Some("account-a")).is_ok());
        assert!(matches!(
            validate_account_identity(Some("account-a"), Some("account-b")),
            Err(CodexError::AccountChanged)
        ));
        assert!(matches!(
            validate_account_identity(Some("account-a"), None),
            Err(CodexError::AccountChanged)
        ));
        assert!(matches!(
            validate_account_identity(None, Some("account-b")),
            Err(CodexError::AccountChanged)
        ));
        assert!(validate_account_identity(None, None).is_ok());
    }

    #[test]
    fn cache_identity_tracks_the_launch_resolved_account() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let provider = CodexProvider {
            limits: Default::default(),
            profile: None,
            account_identity: Some("account-a".into()),
            storage: storage.clone(),
            pricing: pricing.clone(),
            client: CodexClient::new().unwrap(),
        };
        let unresolved = CodexProvider {
            limits: Default::default(),
            profile: None,
            account_identity: None,
            storage,
            pricing,
            client: CodexClient::new().unwrap(),
        };

        assert_eq!(
            UsageProvider::cache_identity(&provider),
            CacheIdentity::Resolved("account-a")
        );
        assert_eq!(
            UsageProvider::cache_identity(&unresolved),
            CacheIdentity::Unavailable
        );
    }
}
