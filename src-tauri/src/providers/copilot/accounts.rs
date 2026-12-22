use super::session::{self, Session};
use crate::providers::{api_key::ApiKeyStore, cli_login};
use std::sync::Arc;

use super::{
    auth::CopilotToken,
    client::{valid_host, GITHUB},
    require_usage_success, CopilotError, CopilotProvider,
};
use crate::{
    models::{
        ProviderDefinition, ProviderErrorKind, ProviderLink, ProviderSnapshot, SnapshotSource,
    },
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

pub(super) fn split_login(login: &str) -> Option<(&str, &str)> {
    let (name, host) = login.split_once('@').unwrap_or((login, GITHUB));
    (valid_login(name) && valid_host(host)).then_some((name, host))
}

fn normalize_login(input: &str) -> Result<(&str, String), String> {
    let input = input.trim().trim_start_matches('@');
    let (name, host) = input.split_once('@').unwrap_or((input, GITHUB));
    let host = host.to_ascii_lowercase();
    if !valid_login(name) || !valid_host(&host) {
        return Err("Enter a GitHub username or username@company.ghe.com.".into());
    }
    Ok((name, host))
}

#[cfg(test)]
#[test]
fn cli_user_preserves_case_and_host_is_canonical() {
    assert_eq!(
        normalize_login(" @Work ").unwrap(),
        ("Work", "github.com".into())
    );
    assert_eq!(
        normalize_login("Work@TEam.ghe.COM").unwrap(),
        ("Work", "team.ghe.com".into())
    );
    assert!(normalize_login("work@company.example").is_err());
    assert!(normalize_login("work@team.ghe.com@other.ghe.com").is_err());
}

// Read only mapping keys directly under a supported host's "users" section.
// No status requests or keyring reads until the user selects a login. Unknown
// config layouts fall back to the manual username field.
pub(super) fn login_choices(text: &str) -> Vec<String> {
    let mut logins = std::collections::BTreeMap::new();
    let mut host = None;
    let mut host_field = None;
    let mut in_users = false;
    let mut user_indent = None;
    for line in text.lines() {
        let row = line.trim_start_matches(' ').trim_end();
        if row.is_empty() || row.starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        if indent == 0 {
            host = row.strip_suffix(':').filter(|value| valid_host(value));
            host_field = None;
            in_users = false;
            continue;
        }
        let Some(domain) = host else { continue };
        if indent == *host_field.get_or_insert(indent) {
            in_users = row == "users:";
            user_indent = None;
            continue;
        }
        if !in_users || *user_indent.get_or_insert(indent) != indent {
            continue;
        }
        let Some((name, tail)) = row.split_once(':') else {
            continue;
        };
        if !matches!(tail.trim(), "" | "{}") || !valid_login(name) {
            continue;
        }
        let login = if domain == GITHUB {
            name.to_owned()
        } else {
            format!("{name}@{domain}")
        };
        logins.entry(login.to_ascii_lowercase()).or_insert(login);
    }
    logins.into_values().collect()
}

pub(crate) fn saved_logins() -> Vec<String> {
    super::auth::CopilotAuthStore::new().saved_logins()
}

#[test]
fn chooser_reads_only_user_keys_on_supported_hosts() {
    let config = "github.com:
    oauth_token: not-a-name
    users:
        Tester:
            oauth_token: private
            nested:
        tester: {}
        work_user: {}
    user: Tester
    unrelated:
        another: {}
        users:
            ignored: {}
company.ghe.com:
  users:
    Tester: {}
    not-a-user: private
example.org:
  users:
    ignored: {}
";
    assert_eq!(
        login_choices(config),
        ["Tester", "Tester@company.ghe.com", "work_user"]
    );
    assert!(login_choices("github.com:\n  user: someone\n  oauth_token: private").is_empty());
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
            login: self.client.qualify(login),
            identity: if self.client.host == GITHUB {
                format!("github:{id}")
            } else {
                format!("github:{}:{id}", self.client.host)
            },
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
        if split_login(login).is_none_or(|(_, host)| host != self.client.host) {
            return Err(missing());
        }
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
    pub(super) session: Option<ApiKeyStore>,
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
            let Some(login) = payload["githubLogin"].as_str() else {
                continue;
            };
            let Some((_, host)) = split_login(login) else {
                continue;
            };
            let prefix = if host == GITHUB {
                "github:".into()
            } else {
                format!("github:{host}:")
            };
            if valid_id(&id)
                && identity
                    .strip_prefix(&prefix)
                    .is_some_and(|id| id.parse::<u64>().is_ok_and(|n| n > 0))
            {
                profiles.push(Arc::new(Self {
                    session: (payload["cliLogin"] == true)
                        .then(|| ApiKeyStore::new_with_sources(&id, &[], &[])),
                    id,
                    identity,
                    login: login.to_owned(),
                    provider: CopilotProvider::for_host(host)?,
                }) as Arc<dyn UsageProvider>);
            }
        }
        Ok(profiles)
    }

    pub fn connect(
        storage: &Storage,
        login: &str,
        catalog: &RegistrySnapshot,
    ) -> Result<(Self, ProviderRefresh), String> {
        let (name, host) = normalize_login(login)?;
        let provider = CopilotProvider::for_host(&host).map_err(|e| e.to_string())?;
        let login = provider.client.qualify(name);
        Self::connect_with_provider(storage, &login, provider, Some(catalog))
    }

    pub(super) fn connect_with_provider(
        storage: &Storage,
        login: &str,
        provider: CopilotProvider,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<(Self, ProviderRefresh), String> {
        let (account, token) = provider.named_login(login).map_err(|e| e.to_string())?;
        let profile = Self::bind(storage, account, provider, false)?;
        let reading = profile
            .read(token.as_str(), catalog)
            .map_err(|e| e.to_string())?;
        Ok((profile, reading))
    }

    pub(crate) fn device_login(
        storage: &Storage,
        host: &str,
        token: Session,
        expected: Option<&str>,
        catalog: &RegistrySnapshot,
    ) -> Result<cli_login::Login, String> {
        let provider = CopilotProvider::for_host(host).map_err(|e| e.to_string())?;
        Self::verify_device(storage, provider, token, expected, Some(catalog))
    }

    pub(super) fn verify_device(
        storage: &Storage,
        provider: CopilotProvider,
        token: Session,
        expected: Option<&str>,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<cli_login::Login, String> {
        let account = provider
            .identify(&token.access)
            .map_err(|e| e.to_string())?;
        if expected.is_some_and(|old| old != account.identity) {
            return Err("Sign in to the original GitHub account or add another account.".into());
        }
        let profile = Self::bind(storage, account, provider, true)?;
        let reading = profile.read(&token.access, catalog).map_err(|e| match e.kind() {
            ProviderErrorKind::Authentication => "GitHub did not grant access to Copilot usage. Check your seat or choose a GitHub CLI account.".to_owned(),
            _ => e.to_string(),
        })?;
        Ok((
            Arc::new(profile),
            reading,
            token.encode().map_err(|e| e.to_string())?,
        ))
    }

    fn bind(
        storage: &Storage,
        account: Account,
        provider: CopilotProvider,
        device: bool,
    ) -> Result<Self, String> {
        let records = storage
            .load_provider_account_records("copilot")
            .map_err(|_| "Could not read saved accounts.")?;
        let id = match records
            .iter()
            .find(|(identity, _, _)| *identity == account.identity)
        {
            Some((_, id, data))
                if valid_id(id)
                    && serde_json::from_str::<serde_json::Value>(data).is_ok_and(|v| {
                        v.get("githubLogin").is_none() || (device && v["cliLogin"] == true)
                    }) =>
            {
                id.clone()
            }
            Some(_) => return Err("This GitHub account is already connected.".into()),
            None => allocate_account_provider_id(&records, "copilot", &account.identity),
        };
        Ok(Self {
            session: device.then(|| ApiKeyStore::new_with_sources(&id, &[], &[])),
            id,
            identity: account.identity,
            login: account.login,
            provider,
        })
    }

    fn read_linked(
        &self,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<ProviderRefresh, ProviderError> {
        if let Some(store) = &self.session {
            let previous = store
                .load()
                .map_err(|_| session::storage_error())?
                .ok_or_else(session::sign_in_again)?;
            let saved = Session::decode(previous.as_str())?;
            let rotation = saved.renew_if_due(&self.provider.client)?;
            let access = &rotation.as_ref().unwrap_or(&saved).access;
            let account = self.provider.identify(access);
            if matches!(account, Err(CopilotError::InvalidToken))
                || account.as_ref().is_ok_and(|a| a.identity != self.identity)
            {
                return Err(session::sign_in_again());
            }
            // GitHub already invalidated the old pair. Retain the replacement even if
            // the user lookup is transiently unavailable. Every read verifies identity.
            if let Some(rotated) = &rotation {
                rotated.save_rotation(store, previous.as_str())?;
            }
            let account = account?;
            let mut reading = self.read(access, catalog)?;
            reading.account_label = Some(account.login);
            return Ok(reading);
        }
        let (account, token) = self.provider.named_login(&self.login)?;
        if account.identity != self.identity {
            return Err(ProviderError::new(
                ProviderErrorKind::Authentication,
                "The GitHub account has changed. Remove it and add the correct login.",
            )
            .without_snapshot());
        }
        self.read(token.as_str(), catalog)
    }

    fn read(
        &self,
        token: &str,
        catalog: Option<&RegistrySnapshot>,
    ) -> Result<ProviderRefresh, ProviderError> {
        Ok(ProviderRefresh {
            snapshot: self
                .provider
                .read_usage(token, &self.id, &self.identity, catalog)?,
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

    fn link_url(&self, link: &ProviderLink) -> Result<String, String> {
        if link.url == "https://github.com/settings/billing" {
            return Ok(format!(
                "https://{}/settings/billing",
                self.provider.client.host
            ));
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
    fn is_browser_profile(&self) -> bool {
        self.session.is_some()
    }
    fn joins_active_refresh(&self) -> bool {
        true
    }
    fn billing_organization(&self) -> Option<String> {
        self.provider
            .cached_org_for(&self.identity)
            .map(|org| self.provider.client.qualify(&org))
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
