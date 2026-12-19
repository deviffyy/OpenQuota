use std::sync::Arc;

use super::{auth::CopilotToken, require_usage_success, CopilotError, CopilotProvider};
use crate::{
    models::{ProviderDefinition, ProviderErrorKind, ProviderSnapshot, SnapshotSource},
    providers::{
        is_account_provider_id, provider_family, CacheIdentity, ProviderError, ProviderRefresh,
        RegistrySnapshot, UsageProvider,
    },
    settings::allocate_account_provider_id,
    storage::Storage,
};

fn valid_login(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= 100
        && !login.starts_with('-')
        && login
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn valid_id(id: &str) -> bool {
    provider_family(id) == "copilot" && is_account_provider_id(id)
}

struct Account {
    login: String,
    identity: String,
}

impl CopilotProvider {
    fn identify(&self, token: &str) -> Result<Account, CopilotError> {
        let response = self.client.fetch_user(token)?;
        require_usage_success(&response)?;
        let login = response.body["login"]
            .as_str()
            .filter(|s| valid_login(s))
            .ok_or(CopilotError::InvalidResponse)?;
        let id = response.body["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or(CopilotError::InvalidResponse)?;
        Ok(Account {
            login: login.to_owned(),
            identity: format!("github:{id}"),
        })
    }

    pub(super) fn read_automatic(
        &self,
        token: &str,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<ProviderRefresh, CopilotError> {
        // The editor and CLI may use different credentials for the same GitHub user.
        let account = if let Some(catalog) = catalog.filter(|c| c.has_login_profiles("copilot")) {
            let account = self.identify(token)?;
            if catalog.has_profile("copilot", &account.identity) {
                return Err(CopilotError::Covered(account.identity));
            }
            Some(account)
        } else {
            None
        };
        Ok(ProviderRefresh {
            snapshot: self.read_usage(
                token,
                "copilot",
                account.as_ref().map_or("copilot", |a| a.identity.as_str()),
                catalog,
            )?,
            source: SnapshotSource::Live,
            cache_identity: account.as_ref().map(|a| a.identity.clone()),
            account_label: account.map(|a| a.login),
            account: None,
        })
    }

    fn named_login(&self, login: &str) -> Result<(Account, CopilotToken), ProviderError> {
        let missing = || {
            ProviderError::new(
                ProviderErrorKind::Authentication,
                "Sign in to this account with GitHub CLI (gh auth login), then try again.",
            )
            .without_snapshot()
        };
        let token = self.auth.for_login(login).ok_or_else(missing)?;
        let account = self.identify(token.as_str())?;
        if !account.login.eq_ignore_ascii_case(login) {
            return Err(missing());
        }
        Ok((account, token))
    }
}

pub(crate) struct Profile {
    pub id: String,
    pub identity: String,
    pub login: String,
    pub(super) provider: CopilotProvider,
}

impl Profile {
    pub fn saved(
        storage: &Storage,
    ) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
        let mut profiles = Vec::new();
        for (identity, id, data) in storage.load_provider_account_records("copilot")? {
            let Ok(payload) = serde_json::from_str::<serde_json::Value>(&data) else {
                continue;
            };
            if let Some(login) = payload["githubOrganization"].as_str() {
                if valid_id(&id) {
                    if let Some(org) =
                        super::organization::Organization::saved(&id, &identity, login)?
                    {
                        profiles.push(Arc::new(org) as Arc<dyn UsageProvider>);
                    }
                }
                continue;
            }
            let Some(login) = payload["githubLogin"]
                .as_str()
                .filter(|login| valid_login(login))
            else {
                continue;
            };
            if valid_id(&id) {
                profiles.push(Arc::new(Self {
                    id,
                    identity,
                    login: login.to_owned(),
                    provider: CopilotProvider::new()?,
                }) as Arc<dyn UsageProvider>);
            }
        }
        Ok(profiles)
    }

    pub fn connect(
        storage: &Storage,
        login: &str,
        provider: CopilotProvider,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<(Self, ProviderRefresh), String> {
        let login = login.trim().trim_start_matches('@');
        if !valid_login(login) {
            return Err("Enter your GitHub username.".into());
        }
        let (account, token) = provider.named_login(login).map_err(|e| e.to_string())?;
        let records = storage
            .load_provider_account_records("copilot")
            .map_err(|_| "Could not read saved accounts.")?;
        let id = match records
            .iter()
            .find(|(identity, _, _)| *identity == account.identity)
        {
            Some((_, id, data))
                if valid_id(id)
                    && serde_json::from_str::<serde_json::Value>(data)
                        .is_ok_and(|v| v.get("githubLogin").is_none()) =>
            {
                id.clone()
            }
            Some(_) => return Err("This GitHub account is already connected.".into()),
            None => allocate_account_provider_id(&records, "copilot", &account.identity),
        };
        let profile = Self {
            id,
            identity: account.identity,
            login: account.login,
            provider,
        };
        let reading = profile.read(&token, catalog).map_err(|e| e.to_string())?;
        Ok((profile, reading))
    }

    fn read_linked(
        &self,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let (account, token) = self.provider.named_login(&self.login)?;
        if account.identity != self.identity {
            return Err(ProviderError::new(
                ProviderErrorKind::Authentication,
                "The GitHub account has changed. Remove it and add the correct login.",
            )
            .without_snapshot());
        }
        self.read(&token, catalog)
    }

    fn read(
        &self,
        token: &CopilotToken,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<ProviderRefresh, ProviderError> {
        Ok(ProviderRefresh {
            snapshot: self.provider.read_usage(
                token.as_str(),
                &self.id,
                &self.identity,
                catalog,
            )?,
            source: SnapshotSource::Live,
            cache_identity: Some(self.identity.clone()),
            account_label: Some(self.login.clone()),
            account: None,
        })
    }
}

impl UsageProvider for Profile {
    fn definition(&self) -> ProviderDefinition {
        let mut definition = super::definition();
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen(&definition.id, &self.id, 1);
        }
        definition.id.clone_from(&self.id);
        definition.display_name.push_str(" Account");
        definition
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
    fn joins_active_refresh(&self) -> bool {
        true
    }
    fn billing_organization(&self) -> Option<String> {
        self.provider.cached_org_for(&self.identity)
    }
    fn account_identity(&self) -> Option<&str> {
        Some(&self.identity)
    }
    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Resolved(&self.identity)
    }
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|r| r.snapshot)
    }
    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        self.read_linked(None)
    }
    fn refresh_for_catalog(
        &self,
        catalog: &RegistrySnapshot,
    ) -> Result<ProviderRefresh, ProviderError> {
        self.read_linked(Some(catalog))
    }
}
