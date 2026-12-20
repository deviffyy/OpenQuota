use std::collections::{BTreeMap, HashSet};

use chrono::Utc;
use serde_json::Value;

use super::{client::CopilotClient, mapper, CopilotError};
use crate::{
    models::{
        MetricSection, ProviderDefinition, ProviderErrorKind, ProviderLink, ProviderSnapshot,
        ProviderViewState, SnapshotSource, UsageHistory,
    },
    providers::{
        api_key::ApiKeyStore, is_account_provider_id, provider_family, rate_limit::RateLimits,
        CacheIdentity, ProviderError, ProviderRefresh, RegistrySnapshot, UsageProvider,
    },
    settings::allocate_account_provider_id,
    storage::Storage,
};

const BILLING_ROOT: &str = "https://github.com/organizations";

pub(crate) struct Organization {
    pub id: String,
    pub identity: String,
    pub login: String,
    client: CopilotClient,
    store: ApiKeyStore,
    waits: RateLimits,
}

fn valid_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 39
        && !login.starts_with('-')
        && !login.ends_with('-')
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn request(
    client: &CopilotClient,
    login: &str,
    token: &str,
    report: bool,
    waits: &RateLimits,
) -> Result<Value, ProviderError> {
    let response = client.organization_request(login, token, report, waits)?;
    match response.status.as_u16() {
        200 => Ok(response.body),
        401 | 403 | 404 => Err(ProviderError::new(
            ProviderErrorKind::Authentication,
            "Check the organization and token. Organization administration read access is required.",
        )
        .without_snapshot()),
        status => Err(CopilotError::RequestFailed(status).into()),
    }
}

fn identify(
    client: &CopilotClient,
    login: &str,
    token: &str,
    waits: &RateLimits,
) -> Result<String, ProviderError> {
    let body = request(client, login, token, false, waits)?;
    let id = body["id"]
        .as_u64()
        .filter(|id| *id > 0)
        .ok_or(CopilotError::InvalidResponse)?;
    if !body["login"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(login))
    {
        return Err(changed());
    }
    Ok(format!("github-org:{id}"))
}

fn changed() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Authentication,
        "The GitHub organization changed. Remove it and reconnect.",
    )
    .without_snapshot()
}

impl Organization {
    fn new(
        id: String,
        identity: String,
        login: String,
        client: CopilotClient,
        waits: RateLimits,
    ) -> Self {
        Self {
            store: ApiKeyStore::new_with_sources(&id, &[], &[]),
            id,
            identity,
            login,
            client,
            waits,
        }
    }

    pub(super) fn saved(
        id: &str,
        identity: &str,
        login: &str,
    ) -> Result<Option<Self>, CopilotError> {
        if !valid_login(login) || !identity.starts_with("github-org:") {
            return Ok(None);
        }
        Ok(Some(Self::new(
            id.into(),
            identity.into(),
            login.into(),
            CopilotClient::new()?,
            RateLimits::default(),
        )))
    }

    pub fn connect(
        storage: &Storage,
        login: &str,
        token: &str,
        replace: Option<&str>,
    ) -> Result<(Self, ProviderRefresh), String> {
        Self::connect_with_client(
            storage,
            login,
            token,
            replace,
            CopilotClient::new().map_err(|e| e.to_string())?,
        )
    }

    pub(super) fn connect_with_client(
        storage: &Storage,
        login: &str,
        token: &str,
        replace: Option<&str>,
        client: CopilotClient,
    ) -> Result<(Self, ProviderRefresh), String> {
        let login = login.trim().to_ascii_lowercase();
        if !valid_login(&login) || login.eq_ignore_ascii_case(token) {
            return Err("Enter the organization name from its GitHub URL.".into());
        }
        if token.is_empty() || token.len() > 4096 || !token.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("Enter a GitHub token.".into());
        }
        let waits = RateLimits::default();
        let identity = identify(&client, &login, token, &waits).map_err(|e| e.to_string())?;
        let records = storage
            .load_provider_account_records("copilot")
            .map_err(|_| "Could not read saved accounts.")?;
        let saved = records.iter().find(|(key, _, _)| key == &identity);
        let id = match (replace, saved) {
            (None, None) => allocate_account_provider_id(&records, "copilot", &identity),
            (expected, Some((_, id, data)))
                if is_account_provider_id(id) && provider_family(id) == "copilot" =>
            {
                let payload = serde_json::from_str::<Value>(data)
                    .map_err(|_| "Could not read saved accounts.")?;
                match (expected, payload.get("githubOrganization")) {
                    (None, None) => id.clone(),
                    (None, Some(_)) => return Err("This organization is already connected.".into()),
                    (Some(previous), Some(org))
                        if previous == id && org.as_str() == Some(&login) =>
                    {
                        id.clone()
                    }
                    _ => return Err(changed().to_string()),
                }
            }
            _ => return Err(changed().to_string()),
        };
        let profile = Self::new(id, identity, login, client, waits);
        let reading = profile.report(token).map_err(|e| e.to_string())?;
        Ok((profile, reading))
    }

    #[cfg(test)]
    pub(super) fn use_test_store(&mut self) {
        self.store = ApiKeyStore::in_memory();
    }

    pub fn save_token(
        &self,
        token: &str,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.store.change_with(Some(token), commit)
    }

    fn report(&self, token: &str) -> Result<ProviderRefresh, ProviderError> {
        let report = request(&self.client, &self.login, token, true, &self.waits)?;
        let value_metrics =
            mapper::credit_report(&report, &self.login).ok_or(CopilotError::InvalidResponse)?;
        Ok(ProviderRefresh {
            snapshot: ProviderSnapshot {
                provider_id: self.id.clone(),
                plan: Some("Organization".into()),
                quotas: vec![],
                value_metrics,
                status_metrics: vec![],
                notices: vec![],
                usage: UsageHistory::default(),
                warnings: vec![],
                refreshed_at: Utc::now(),
            },
            cache_identity: Some(self.identity.clone()),
            account_label: Some(self.login.clone()),
            source: SnapshotSource::Live,
            account: None,
        })
    }
}

impl UsageProvider for Organization {
    fn definition(&self) -> ProviderDefinition {
        let mut definition = super::definition();
        definition
            .metrics
            .retain(|m| matches!(m.id.as_str(), "copilot.orgCredits" | "copilot.orgSpend"));
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen(&definition.id, &self.id, 1);
            metric.default_section = MetricSection::AlwaysVisible;
        }
        definition
            .links
            .retain(|link| link.url != "https://github.com/settings/billing");
        definition
            .links
            .push(ProviderLink::new("Organization Billing", BILLING_ROOT));
        definition.id.clone_from(&self.id);
        definition.display_name.push_str(" Organization");
        definition
    }
    fn link_url(&self, link: &ProviderLink) -> Result<String, String> {
        if link.url == BILLING_ROOT {
            return Ok(format!("{BILLING_ROOT}/{}/settings/billing", self.login));
        }
        Ok(link.url.clone())
    }

    fn has_local_credentials(&self) -> bool {
        true
    }
    fn supports_account_names(&self) -> bool {
        true
    }
    fn is_connected_profile(&self) -> bool {
        true
    }
    fn is_key_profile(&self) -> bool {
        true
    }
    fn joins_active_refresh(&self) -> bool {
        true
    }
    fn account_identity(&self) -> Option<&str> {
        Some(&self.identity)
    }
    fn billing_organization(&self) -> Option<String> {
        Some(self.login.clone())
    }
    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Resolved(&self.identity)
    }
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|r| r.snapshot)
    }
    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        let token = self
            .store
            .load()
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::Authentication,
                    "Could not read the system keyring.",
                )
            })?
            .ok_or_else(|| {
                ProviderError::new(
                    ProviderErrorKind::Authentication,
                    "Replace the missing GitHub token.",
                )
                .without_snapshot()
            })?;
        if identify(&self.client, &self.login, token.as_str(), &self.waits)? != self.identity {
            return Err(changed());
        }
        self.report(token.as_str())
    }
}

pub(super) fn connected(catalog: &RegistrySnapshot, login: &str) -> bool {
    catalog.catalog().key_profile_ids.iter().any(|id| {
        provider_family(id) == "copilot"
            && catalog
                .runtime(id)
                .and_then(|p| p.billing_organization())
                .is_some_and(|org| org.eq_ignore_ascii_case(login))
    })
}

// Filter a copy so removing a billing card or disabling one seat can immediately
// reveal another verified reading without mutating the personal quota cache.
pub(crate) fn filter_billing(
    catalog: &RegistrySnapshot,
    states: &mut BTreeMap<String, ProviderViewState>,
    enabled: impl Fn(&str) -> bool,
) {
    if !catalog.has_profiles("copilot") {
        return;
    }
    let mut seen = HashSet::new();
    for (id, state) in states {
        if provider_family(id) != "copilot" || catalog.catalog().key_profile_ids.contains(id) {
            continue;
        }
        let Some(snapshot) = state.snapshot.as_mut() else {
            continue;
        };
        if !snapshot.value_metrics.iter().any(|m| m.id == "orgCredits") {
            continue;
        }
        let org = catalog.runtime(id).and_then(|p| p.billing_organization());
        if !enabled(id)
            || !org.is_some_and(|org| {
                !connected(catalog, &org) && seen.insert(org.to_ascii_lowercase())
            })
        {
            snapshot
                .value_metrics
                .retain(|m| !matches!(m.id.as_str(), "orgCredits" | "orgSpend"));
        }
    }
}
