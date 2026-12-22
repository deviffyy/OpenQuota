use std::{path::Path, sync::Arc};

use serde_json::Value;

use super::{
    auth::{load_credentials_file, DevinAuth},
    DevinProvider,
};
use crate::providers::{api_key::ApiKeyStore, cli_login};
use crate::{
    hashing::sha256_hex,
    models::{ProviderDefinition, ProviderErrorKind, ProviderSnapshot},
    providers::{
        is_account_provider_id, provider_family, CacheIdentity, ProviderError, ProviderRefresh,
        UsageProvider,
    },
    settings::allocate_account_provider_id,
    storage::Storage,
};
use zeroize::Zeroizing;

// A renewed CLI token is still the same login. Team membership, however, can
// change which subscription the server returns for the same email.
pub(super) fn identify(body: &Value, server: &str) -> Option<(String, String)> {
    let status = &body["userStatus"];
    let email = status["email"].as_str()?.trim();
    if !email.contains('@')
        || email.chars().any(char::is_whitespace)
        || email.chars().any(char::is_control)
    {
        return None;
    }
    let team = match &status["teamId"] {
        Value::Null => "",
        Value::String(value) => value.trim(),
        _ => return None,
    };
    let scope = serde_json::to_vec(&(server, email.to_lowercase(), team)).ok()?;
    Some((sha256_hex(&scope), email.to_owned()))
}

fn login_error(message: &str) -> ProviderError {
    ProviderError::new(ProviderErrorKind::Authentication, message).without_snapshot()
}

pub(super) fn verified(reading: ProviderRefresh) -> Result<ProviderRefresh, ProviderError> {
    if reading.cache_identity.is_none() {
        return Err(login_error(
            "Devin did not identify this account. Check the login and try again.",
        ));
    }
    Ok(reading)
}

pub(crate) struct Profile {
    pub id: String,
    pub identity: String,
    pub path: Option<String>,
    provider: DevinProvider,
}

fn valid_id(id: &str) -> bool {
    provider_family(id) == "devin" && is_account_provider_id(id)
}

fn read(provider: &DevinProvider, path: &str) -> Result<ProviderRefresh, ProviderError> {
    let auth = load_credentials_file(Path::new(path))
        .ok_or_else(|| login_error("Select a valid Devin CLI credentials.toml file."))?;
    let reading = provider
        .refresh_candidate(&auth)
        .map_err(|err| ProviderError::from(err).without_snapshot())?;
    // The CLI can replace this file while GetUserStatus is in flight.
    if load_credentials_file(Path::new(path)).as_ref() != Some(&auth) {
        return Err(login_error(
            "The Devin login changed during verification. Try again.",
        ));
    }
    verified(reading)
}

impl Profile {
    pub fn saved(
        storage: &Storage,
    ) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
        let mut saved = Vec::new();
        for (identity, id, payload) in storage.load_provider_account_records("devin")? {
            let Ok(data) = serde_json::from_str::<Value>(&payload) else {
                continue;
            };
            let path = match data["profileFile"].as_str() {
                Some(p) if Path::new(p).is_absolute() => Some(p.to_owned()),
                None if data["cliLogin"] == true => None,
                _ => continue,
            };
            if valid_id(&id) {
                saved.push(Arc::new(Self {
                    id,
                    identity,
                    path,
                    provider: DevinProvider::new()?,
                }) as Arc<dyn UsageProvider>);
            }
        }
        Ok(saved)
    }

    pub fn prepare(
        db: &Storage,
        file: &Path,
        expected: Option<&str>,
    ) -> Result<cli_login::Login, String> {
        let invalid = "Devin CLI did not save a valid login. Try signing in again.";
        if !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(invalid.into());
        }
        let auth = load_credentials_file(file).ok_or(invalid)?;
        Self::browser_login(db, auth, expected)
    }

    pub fn browser_login(
        db: &Storage,
        auth: DevinAuth,
        expected: Option<&str>,
    ) -> Result<cli_login::Login, String> {
        let invalid = "Could not verify this Devin account. Sign in again.";
        let provider = DevinProvider::new().map_err(|e| e.to_string())?;
        let mut reading = verified(
            provider
                .refresh_candidate(&auth)
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let identity = reading.cache_identity.clone().ok_or(invalid)?;
        if expected.is_some_and(|value| value != identity) {
            return Err("Sign in to the same Devin account and team to reconnect.".into());
        }
        let card = crate::providers::folder_profile::FolderProfile::resolve(db, "devin", identity)?;
        let secret = Zeroizing::new(serde_json::to_string(&auth).map_err(|_| invalid)?);
        reading.snapshot.provider_id.clone_from(&card.id);
        let profile = Self {
            id: card.id,
            identity: card.identity,
            path: None,
            provider,
        };
        Ok((Arc::new(profile), reading, secret))
    }

    pub fn connect(
        storage: &Storage,
        path: &Path,
        previous: Option<(&str, &str)>,
    ) -> Result<(Self, ProviderRefresh), String> {
        let path = path
            .canonicalize()
            .ok()
            .and_then(|p| p.into_os_string().into_string().ok())
            .ok_or("Cannot read that credentials file.")?;
        let provider = DevinProvider::new().map_err(|err| err.to_string())?;
        let mut reading = read(&provider, &path).map_err(|err| err.to_string())?;
        let identity = reading
            .cache_identity
            .clone()
            .ok_or("Unknown Devin account.")?;
        let records = storage
            .load_provider_account_records("devin")
            .map_err(|_| "Could not read saved accounts.")?;
        let id = if let Some((id, expected)) = previous {
            if identity != expected || !valid_id(id) {
                return Err("Choose the same Devin account and team, or add a new account.".into());
            }
            id.to_owned()
        } else if let Some((_, id, payload)) = records.iter().find(|(key, _, _)| key == &identity) {
            if !valid_id(id)
                || !serde_json::from_str::<Value>(payload)
                    .is_ok_and(|v| v.get("profileFile").is_none() && v["cliLogin"] != true)
            {
                return Err("This Devin account is already connected.".into());
            }
            id.clone()
        } else {
            allocate_account_provider_id(&records, "devin", &identity)
        };
        reading.snapshot.provider_id.clone_from(&id);
        Ok((
            Self {
                id,
                identity,
                path: Some(path),
                provider,
            },
            reading,
        ))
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
    fn is_browser_profile(&self) -> bool {
        self.path.is_none()
    }
    fn joins_active_refresh(&self) -> bool {
        true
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
        let mut reading = if let Some(path) = &self.path {
            read(&self.provider, path)?
        } else {
            let store = ApiKeyStore::new_with_sources(&self.id, &[], &[]);
            let saved = store
                .load()
                .map_err(|_| {
                    ProviderError::new(
                        ProviderErrorKind::CredentialStorage,
                        "Could not open the system keyring.",
                    )
                })?
                .ok_or_else(|| login_error("Sign in to this Devin account again."))?;
            let auth: DevinAuth = serde_json::from_str(saved.as_str())
                .map_err(|_| login_error("Sign in to this Devin account again."))?;
            verified(
                self.provider
                    .refresh_candidate(&auth)
                    .map_err(|e| ProviderError::from(e).without_snapshot())?,
            )?
        };
        if reading.cache_identity.as_deref() != Some(&self.identity) {
            return Err(login_error(
                "The Devin account or team changed. Reconnect the original login or add the new one.",
            ));
        }
        reading.snapshot.provider_id.clone_from(&self.id);
        Ok(reading)
    }
}
