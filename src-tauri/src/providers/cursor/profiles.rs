use std::{path::Path, sync::Arc};

use super::{auth, client, CursorAuthState, CursorProvider};
use crate::{
    models::ProviderErrorKind,
    pricing::PricingStore,
    providers::{
        folder_profile::{verified_reading, FolderProfile},
        ProviderError, ProviderRefresh, UsageProvider,
    },
    storage::Storage,
};

fn login_error(message: &str) -> ProviderError {
    ProviderError::new(ProviderErrorKind::Authentication, message).without_snapshot()
}

fn identity(auth: &CursorAuthState) -> Result<String, ProviderError> {
    client::user_id(&auth.access_token)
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
        provider.profile = Some((profile, path));
        saved.push(Arc::new(provider) as Arc<dyn UsageProvider>);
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
    pub(super) fn bind(&mut self, storage: &Storage, home: &Path) -> Result<(), String> {
        let auth =
            CursorAuthState::from_folder(home).ok_or("Sign in to Cursor in this folder first.")?;
        let identity = identity(&auth).map_err(|error| error.to_string())?;
        self.profile = Some((
            FolderProfile::resolve(storage, "cursor", identity)?,
            home.into(),
        ));
        Ok(())
    }

    pub(super) fn read_account(
        &self,
        load: impl Fn() -> Option<CursorAuthState>,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let auth =
            load().ok_or_else(|| login_error("Sign in to Cursor and refresh this account."))?;
        let identity = identity(&auth)?;
        let profile = self.profile.as_ref().map(|(profile, _)| profile);
        if profile.is_some_and(|profile| profile.identity != identity) {
            return Err(login_error(
                "The Cursor account changed. Relink the original folder or add a new account.",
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
            if profile.is_none() || error.kind() == ProviderErrorKind::Authentication {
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
