use std::{path::Path, sync::Arc};
use zeroize::Zeroizing;

pub(crate) use super::auth::change;
use super::{auth, GrokAuthStore, GrokClient, GrokError, GrokProvider};
use crate::providers::{api_key::ApiKeyStore, cli_login, is_account_provider_id, provider_family};
use crate::{
    pricing::PricingStore,
    providers::{folder_profile::FolderProfile, UsageProvider},
    storage::Storage,
};

pub(crate) fn saved(
    storage: &Arc<Storage>,
    pricing: &Arc<PricingStore>,
) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
    let mut saved = Vec::new();
    for (profile, path) in FolderProfile::saved(storage, "grok")? {
        let mut provider =
            GrokProvider::at_root(storage.clone(), pricing.clone(), GrokClient::new()?, &path);
        provider.profile = Some(profile);
        saved.push(Arc::new(provider) as Arc<dyn UsageProvider>);
    }
    for (identity, id, payload) in storage.load_provider_account_records("grok")? {
        if provider_family(&id) == "grok"
            && is_account_provider_id(&id)
            && serde_json::from_str::<serde_json::Value>(&payload)
                .is_ok_and(|data| data["cliLogin"] == true && data["profileHome"].is_null())
        {
            saved.push(Arc::new(GrokProvider {
                auth: GrokAuthStore::Keyring(ApiKeyStore::new_with_sources(&id, &[], &[])),
                profile: Some(FolderProfile { id, identity }),
                plan: Default::default(),
                cache_scope: None,
                log_usage: None,
                storage: storage.clone(),
                pricing: pricing.clone(),
                client: GrokClient::new()?,
                now: Arc::new(chrono::Utc::now),
            }));
        }
    }
    Ok(saved)
}

pub(crate) fn login(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    home: &Path,
    expected: Option<&str>,
) -> Result<cli_login::Login, String> {
    if !home
        .join("auth.json")
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() < 1024 * 1024)
    {
        return Err(
            "Grok CLI did not save an isolated login. Try again or choose an existing folder."
                .into(),
        );
    }
    let provider = GrokProvider::at_root(
        storage,
        pricing,
        GrokClient::new().map_err(|e| e.to_string())?,
        home,
    );
    provider.browser_login(expected)
}

pub(crate) fn device_login(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    grant: Zeroizing<String>,
    expected: Option<&str>,
) -> Result<cli_login::Login, String> {
    GrokProvider {
        auth: GrokAuthStore::Pending(grant),
        profile: None,
        plan: Default::default(),
        cache_scope: None,
        log_usage: None,
        storage,
        pricing,
        client: GrokClient::new().map_err(|e| e.to_string())?,
        now: Arc::new(chrono::Utc::now),
    }
    .browser_login(expected)
}

pub(crate) fn prepare(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    home: &Path,
) -> Result<Arc<dyn UsageProvider>, String> {
    let (default, _) = GrokProvider::automatic_root();
    if default
        .join("auth.json")
        .canonicalize()
        .is_ok_and(|path| home.join("auth.json").canonicalize().as_ref().ok() == Some(&path))
    {
        return Err("Choose a separate Grok folder. The current login is already detected.".into());
    }
    let mut provider = GrokProvider::at_root(
        storage,
        pricing,
        GrokClient::new().map_err(|e| e.to_string())?,
        home,
    );
    provider.bind()?;
    Ok(Arc::new(provider))
}

impl GrokProvider {
    pub(super) fn browser_login(
        mut self,
        expected: Option<&str>,
    ) -> Result<cli_login::Login, String> {
        self.bind()?;
        if expected.is_some_and(|expected| Some(expected) != self.account_identity()) {
            return Err("Sign in to the same Grok account to reconnect.".into());
        }
        // Browser sessions have no usage logs. Verify the login with a
        // read-only request before replacing any saved session.
        self.log_usage = None;
        let candidates = self.auth.load_candidates().map_err(|e| e.to_string())?;
        let [state] = candidates.as_slice() else {
            return Err(GrokError::AmbiguousProfile.to_string());
        };
        let reading = self.read(true).map_err(|error| match error {
            GrokError::RenewProfile => {
                "Grok rejected this sign-in. Please sign in again.".to_owned()
            }
            other => other.to_string(),
        })?;
        self.auth
            .current_document(state)
            .map_err(|e| e.to_string())?;
        let secret = GrokAuthStore::session(state).map_err(|e| e.to_string())?;
        self.auth =
            GrokAuthStore::Keyring(ApiKeyStore::new_with_sources(self.provider_id(), &[], &[]));
        Ok((Arc::new(self), reading, secret))
    }

    pub(super) fn bind(&mut self) -> Result<(), String> {
        let candidates = self.auth.load_candidates().map_err(|e| e.to_string())?;
        let [state] = candidates.as_slice() else {
            return Err(GrokError::AmbiguousProfile.to_string());
        };
        let (identity, _) =
            auth::login(state).ok_or_else(|| GrokError::MissingIdentity.to_string())?;
        self.profile = Some(FolderProfile::resolve(&self.storage, "grok", identity)?);
        Ok(())
    }
}
