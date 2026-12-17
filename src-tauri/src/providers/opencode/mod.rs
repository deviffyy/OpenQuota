mod client;
mod database;
pub(crate) mod login;
mod mapper;
mod paths;
mod record;
mod scanner;
pub(crate) mod workspaces;

use std::sync::Arc;

use chrono::{DateTime, Utc};
use thiserror::Error;

use crate::{
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind, ProviderLink,
        ProviderSnapshot, UsageHistory, UsagePeriodSelection,
    },
    pricing::PricingStore,
};

use self::{
    client::OpenCodeClient,
    paths::OpenCodePaths,
    scanner::{OpenCodeUsageScanner, USAGE_SOURCE_NOTE},
};

use super::{
    rate_limit::{RateLimited, RateLimits},
    registry::RegistrySnapshot,
    CacheIdentity, ProviderError, ProviderRefresh, UsageProvider,
};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "opencode".into(),
        display_name: "OpenCode".into(),
        short_name: "OC".into(),
        fallback_enabled: false,
        local_usage_source_note: Some(USAGE_SOURCE_NOTE.into()),
        links: vec![ProviderLink::new("Dashboard", "https://opencode.ai/auth")],
        metrics: vec![
            MetricDefinition::quota(
                "opencode.session",
                "Session",
                "session",
                true,
                true,
                MetricSection::AlwaysVisible,
                false,
                "S",
            ),
            MetricDefinition::quota(
                "opencode.weekly",
                "Weekly",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                false,
                "W",
            ),
            MetricDefinition::quota(
                "opencode.monthly",
                "Monthly",
                "monthly",
                false,
                true,
                MetricSection::AlwaysVisible,
                false,
                "M",
            ),
            MetricDefinition::trend("opencode.trend"),
            MetricDefinition::usage(
                "opencode.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "opencode.yesterday",
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                "opencode.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "30",
            ),
        ],
    }
}

#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OpenCodeError {
    #[error("OpenCode was not detected. Sign in to OpenCode Go or use OpenCode locally first.")]
    NotDetected,
    #[error("OpenCode login data could not be read. Sign in to OpenCode Go again.")]
    CredentialsUnreadable,
    #[error("The OpenCode data directory could not be read.")]
    DataDirectoryUnreadable,
    #[error("OpenCode local usage data is temporarily unavailable.")]
    DatabaseUnreadable,
    #[error("OpenCode Go login data is invalid or expired. Sign in to OpenCode Go again.")]
    InvalidAuth,
    #[error("OpenCode Go subscription required.")]
    GoSubscriptionRequired,
    #[error("Could not reach OpenCode Go. Check your internet connection.")]
    ConnectionFailed,
    #[error("OpenCode Go returned an invalid usage response.")]
    InvalidResponse,
    #[error("OpenCode Go usage request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error(transparent)]
    RateLimited(#[from] RateLimited),
}

impl From<OpenCodeError> for ProviderError {
    fn from(error: OpenCodeError) -> Self {
        let kind = match error {
            OpenCodeError::NotDetected | OpenCodeError::InvalidAuth => {
                ProviderErrorKind::Authentication
            }
            OpenCodeError::GoSubscriptionRequired | OpenCodeError::RequestFailed(403) => {
                ProviderErrorKind::Permission
            }
            OpenCodeError::CredentialsUnreadable => ProviderErrorKind::CredentialStorage,
            OpenCodeError::DataDirectoryUnreadable | OpenCodeError::DatabaseUnreadable => {
                ProviderErrorKind::LocalData
            }
            OpenCodeError::ConnectionFailed => ProviderErrorKind::Network,
            OpenCodeError::RequestFailed(429) | OpenCodeError::RateLimited(_) => {
                ProviderErrorKind::RateLimited
            }
            OpenCodeError::RequestFailed(500..=599) => ProviderErrorKind::Network,
            OpenCodeError::InvalidResponse | OpenCodeError::RequestFailed(_) => {
                ProviderErrorKind::InvalidResponse
            }
        };
        ProviderError::new(kind, error.to_string())
    }
}

pub struct OpenCodeProvider {
    launch_identity: Option<String>,
    limits: RateLimits,
    paths: OpenCodePaths,
    configured_go_key: Option<zeroize::Zeroizing<String>>,
    scanner: OpenCodeUsageScanner,
    client: Result<OpenCodeClient, OpenCodeError>,
    pricing: Arc<PricingStore>,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl OpenCodeProvider {
    fn configured_key() -> Option<zeroize::Zeroizing<String>> {
        std::env::var("OPENCODE_GO_API_KEY")
            .ok()
            .filter(|key| !key.trim().is_empty())
            .map(zeroize::Zeroizing::new)
    }

    pub(super) fn current_identity() -> Option<String> {
        Self::identity(&Self::resolve_key(
            Self::configured_key().as_deref(),
            &OpenCodePaths::new(),
        ))
    }

    pub fn new(pricing: Arc<PricingStore>) -> Self {
        Self::build(
            OpenCodePaths::new(),
            Self::configured_key(),
            OpenCodeClient::new(),
            pricing,
            Arc::new(Utc::now),
        )
    }

    #[cfg(test)]
    fn with_dependencies(
        paths: OpenCodePaths,
        client: OpenCodeClient,
        pricing: Arc<PricingStore>,
        now: DateTime<Utc>,
    ) -> Self {
        Self::build(paths, None, Ok(client), pricing, Arc::new(move || now))
    }

    fn build(
        paths: OpenCodePaths,
        configured_go_key: Option<zeroize::Zeroizing<String>>,
        client: Result<OpenCodeClient, OpenCodeError>,
        pricing: Arc<PricingStore>,
        now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    ) -> Self {
        let mut provider = Self {
            launch_identity: None,
            scanner: OpenCodeUsageScanner::new(paths.clone()),
            paths,
            configured_go_key,
            limits: RateLimits::default(),
            client,
            pricing,
            now,
        };
        provider.launch_identity = Self::identity(&provider.go_key());
        provider
    }

    fn go_key(&self) -> Result<Option<zeroize::Zeroizing<String>>, OpenCodeError> {
        Self::resolve_key(self.configured_go_key.as_deref(), &self.paths)
    }

    fn resolve_key(
        key: Option<&String>,
        paths: &OpenCodePaths,
    ) -> Result<Option<zeroize::Zeroizing<String>>, OpenCodeError> {
        if let Some(value) = key {
            if !value.trim().is_empty() {
                return Ok(Some(zeroize::Zeroizing::new(value.trim().to_owned())));
            }
        }
        paths.go_api_key()
    }

    fn identity(key: &Result<Option<zeroize::Zeroizing<String>>, OpenCodeError>) -> Option<String> {
        match key {
            Ok(Some(key)) => Some(workspaces::fingerprint(key)),
            // Never reuse a legacy unscoped snapshot, which could include a Go quota.
            Ok(None) => Some("local".into()),
            Err(_) => None,
        }
    }

    fn read(&self, catalog: Option<&RegistrySnapshot>) -> Result<ProviderRefresh, ProviderError> {
        let key = self.go_key();
        let identity = Self::identity(&key);
        let covered = identity
            .as_deref()
            .is_some_and(|id| catalog.is_some_and(|catalog| catalog.has_profile("opencode", id)));
        let result = self.refresh_snapshot(&key, covered);
        if self.go_key() != key {
            return Err(ProviderError::new(
                ProviderErrorKind::Authentication,
                "OpenCode login changed. Refresh to read the new account.",
            )
            .without_snapshot());
        }
        let snapshot = result.map_err(|error| {
            let mut failure = ProviderError::from(error);
            if covered {
                return failure.covered_by_another_account();
            }
            if identity.is_none() || error == OpenCodeError::InvalidAuth {
                failure = failure.without_snapshot();
            }
            failure.attempted_identity = identity.clone();
            failure
        })?;
        Ok(ProviderRefresh {
            snapshot,
            cache_identity: identity,
            source: crate::models::SnapshotSource::Live,
            account_label: None,
            account: None,
        })
    }

    fn refresh_snapshot(
        &self,
        key: &Result<Option<zeroize::Zeroizing<String>>, OpenCodeError>,
        covered: bool,
    ) -> Result<ProviderSnapshot, OpenCodeError> {
        let now = (self.now)();
        let (go_api_key, go_key_error) = match key {
            Ok(key) => (key.as_deref().filter(|_| !covered), None),
            Err(error) => (None, Some(*error)),
        };
        let go_usage = go_api_key
            .map(|key| {
                self.client
                    .as_ref()
                    .map_err(|error| *error)
                    .and_then(|client| client.quotas(key, &self.limits))
            })
            .transpose();
        let pricing = self.pricing.current();
        let scan = self.scanner.scan(now, &pricing);

        let scan = match scan {
            Ok(scan) => scan,
            Err(error) => match go_usage {
                Ok(Some(quotas)) => {
                    return Ok(snapshot(
                        Some("Go".into()),
                        quotas,
                        UsageHistory::default(),
                        vec!["OpenCode local usage data is temporarily unavailable.".into()],
                        now,
                    ));
                }
                _ => return Err(error),
            },
        };

        let Some(scan) = scan else {
            return match go_usage {
                Ok(Some(quotas)) => Ok(snapshot(
                    Some("Go".into()),
                    quotas,
                    UsageHistory::default(),
                    Vec::new(),
                    now,
                )),
                Ok(None) if covered => {
                    Ok(snapshot(None, vec![], UsageHistory::default(), vec![], now))
                }
                Ok(None) => Err(go_key_error.unwrap_or(OpenCodeError::NotDetected)),
                Err(error) => Err(error),
            };
        };
        let mut warnings = scan.warnings;
        if go_key_error.is_some() {
            warnings.push(
                "OpenCode Go login data could not be read; local database usage is still shown."
                    .into(),
            );
        }
        let (plan, quotas) = match go_usage {
            Ok(Some(quotas)) => (Some("Go".into()), quotas),
            Ok(None) => (None, Vec::new()),
            Err(OpenCodeError::GoSubscriptionRequired) if scan.usage.last_30_days.is_some() => {
                warnings.push(
                    "OpenCode Go subscription required. Local usage is still shown while OpenCode Go quota data is unavailable."
                        .to_string(),
                );
                (None, Vec::new())
            }
            Err(error) => return Err(error),
        };
        Ok(snapshot(plan, quotas, scan.usage, warnings, now))
    }
}

impl UsageProvider for OpenCodeProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        match self.go_key() {
            Ok(Some(_)) | Err(OpenCodeError::CredentialsUnreadable) => true,
            Ok(None) | Err(_) => self.scanner.has_hosted_usage(),
        }
    }

    fn cache_identity(&self) -> CacheIdentity<'_> {
        self.launch_identity
            .as_deref()
            .map(CacheIdentity::Resolved)
            .unwrap_or(CacheIdentity::Unavailable)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.read(None).map(|refresh| refresh.snapshot)
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        self.read(None)
    }

    fn refresh_for_catalog(
        &self,
        catalog: &RegistrySnapshot,
    ) -> Result<ProviderRefresh, ProviderError> {
        self.read(Some(catalog))
    }
}

fn snapshot(
    plan: Option<String>,
    quotas: Vec<crate::models::QuotaWindow>,
    usage: UsageHistory,
    warnings: Vec<String>,
    refreshed_at: DateTime<Utc>,
) -> ProviderSnapshot {
    ProviderSnapshot {
        provider_id: "opencode".into(),
        plan,
        quotas,
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage,
        warnings,
        refreshed_at,
    }
}

#[cfg(test)]
mod tests;
