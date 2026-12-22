use std::{path::Path, sync::Arc};

use super::{auth, client, session::Browser, CursorAuthState, CursorProvider};
use crate::providers::{api_key::ApiKeyStore, cli_login, is_account_provider_id, provider_family};
use crate::{
    models::ProviderErrorKind,
    pricing::PricingStore,
    providers::{
        folder_profile::{verified_reading, FolderProfile},
        ProviderError, ProviderRefresh, UsageProvider,
    },
    storage::Storage,
};
use zeroize::Zeroizing;

pub(super) enum Source {
    Folder(std::path::PathBuf),
    Browser(Browser),
}

impl Source {
    fn browser(id: &str) -> Self {
        Self::Browser(Browser::new(ApiKeyStore::new_with_sources(id, &[], &[])))
    }
}

pub(super) fn login_error(message: &str) -> ProviderError {
    ProviderError::new(ProviderErrorKind::Authentication, message).without_snapshot()
}

pub(super) fn identity(token: &str) -> Result<String, ProviderError> {
    client::user_id(token)
        .map(|id| crate::hashing::sha256_hex(id.as_bytes()))
        .ok_or_else(|| login_error("Cursor did not identify this account. Sign in again."))
}

pub(crate) fn saved(
    storage: &Storage,
    pricing: &Arc<PricingStore>,
) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
    let mut saved = Vec::new();
    for (profile, path) in FolderProfile::saved(storage, "cursor")? {
        let mut provider = CursorProvider::new(pricing.clone())?;
        provider.profile = Some((profile, Source::Folder(path)));
        saved.push(Arc::new(provider) as Arc<dyn UsageProvider>);
    }
    for (identity, id, payload) in storage.load_provider_account_records("cursor")? {
        if provider_family(&id) == "cursor"
            && is_account_provider_id(&id)
            && serde_json::from_str::<serde_json::Value>(&payload)
                .is_ok_and(|v| v["cliLogin"] == true && v["profileHome"].is_null())
        {
            let mut provider = CursorProvider::new(pricing.clone())?;
            let source = Source::browser(&id);
            provider.profile = Some((FolderProfile { id, identity }, source));
            saved.push(Arc::new(provider));
        }
    }
    Ok(saved)
}

pub(crate) fn prepare(
    storage: &Storage,
    pricing: Arc<PricingStore>,
    home: &Path,
) -> Result<Arc<dyn UsageProvider>, String> {
    let db = home
        .join("User/globalStorage/state.vscdb")
        .canonicalize()
        .map_err(|_| {
            "Select a Cursor user data folder containing User/globalStorage/state.vscdb."
        })?;
    if auth::state_database_paths()
        .iter()
        .any(|path| path.canonicalize().is_ok_and(|p| p == db))
    {
        return Err("Choose a separate Cursor user data folder.".into());
    }
    let mut provider = CursorProvider::new(pricing).map_err(|e| e.to_string())?;
    provider.bind(storage, home)?;
    Ok(Arc::new(provider))
}

impl CursorProvider {
    pub(crate) fn connect(
        mut self,
        storage: &Storage,
        token: Zeroizing<String>,
        expected: Option<&str>,
    ) -> Result<cli_login::Login, String> {
        let access = super::session::parts(&token).0;
        let key = identity(access).map_err(|e| e.to_string())?;
        if expected.is_some_and(|old| old != key) {
            return Err("Sign in with the original Cursor account or add another account.".into());
        }
        let profile = FolderProfile::resolve(storage, "cursor", key)?;
        let source = Source::browser(&profile.id);
        self.profile = Some((profile, source));
        let mut reading = self
            .read_account(
                || {
                    Some(CursorAuthState {
                        access_token: access.to_owned(),
                    })
                },
                chrono::Utc::now(),
            )
            .map_err(|e| e.to_string())?;
        if let Some((_, Source::Browser(browser))) = &self.profile {
            reading.account_label = browser.label(&self.client, access, reading.account_label);
        }
        Ok((Arc::new(self), reading, token))
    }

    pub(super) fn bind(&mut self, storage: &Storage, home: &Path) -> Result<(), String> {
        let auth =
            CursorAuthState::from_folder(home).ok_or("Sign in to Cursor in this folder first.")?;
        let identity = identity(&auth.access_token).map_err(|error| error.to_string())?;
        self.profile = Some((
            FolderProfile::resolve(storage, "cursor", identity)?,
            Source::Folder(home.into()),
        ));
        Ok(())
    }

    pub(super) fn read_account(
        &self,
        load: impl Fn() -> Option<CursorAuthState>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let auth = load().ok_or_else(|| {
            login_error(if self.is_browser_profile() {
                "Sign in to this Cursor account again."
            } else {
                "Sign in to Cursor and refresh this account."
            })
        })?;
        if self.is_browser_profile()
            && auth::token_expiration(&auth.access_token).is_some_and(|exp| exp <= now)
        {
            return Err(login_error("Sign in to this Cursor account again."));
        }
        let identity = identity(&auth.access_token)?;
        let profile = self.profile.as_ref().map(|(profile, _)| profile);
        if profile.is_some_and(|profile| profile.identity != identity) {
            return Err(login_error(
                "The Cursor account changed. Reconnect the original login or add a new account.",
            ));
        }
        // Quotas and the exported history must all belong to this login.
        let reading = self.refresh_with_auth(&auth, now);
        if load().is_none_or(|current| current.access_token != auth.access_token) {
            return Err(login_error(
                "Cursor login changed during refresh. Refresh again.",
            ));
        }
        let snapshot = reading.map_err(|error| {
            let error = ProviderError::from(error);
            if self.is_browser_profile() && error.kind() == ProviderErrorKind::Authentication {
                login_error("Sign in to this Cursor account again.")
            } else if profile.is_none() || error.kind() == ProviderErrorKind::Authentication {
                error.without_snapshot()
            } else {
                error
            }
        })?;
        Ok(verified_reading(
            "cursor",
            profile,
            snapshot,
            identity,
            auth.email(),
        ))
    }
}
