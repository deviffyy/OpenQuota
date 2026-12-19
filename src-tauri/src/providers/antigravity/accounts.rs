use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use super::{
    session::{self, Session},
    ProviderDefinition, ProviderError, ProviderErrorKind, ProviderSnapshot, UsageProvider,
};
use crate::{
    providers::{
        api_key::ApiKeyStore,
        folder_profile::{verified_reading, FolderProfile},
        is_account_provider_id, provider_family, CacheIdentity, ProviderRefresh, RegistrySnapshot,
    },
    storage::{Storage, StorageError},
};

const FAMILY: &str = "antigravity";
// Do not let an in-flight CLI refresh restore a removed or replaced session.
static WRITE: Mutex<()> = Mutex::new(());

fn vault_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::CredentialStorage,
        "Could not update the Antigravity session in the system keyring.",
    )
}

pub(crate) struct Profile {
    card: FolderProfile,
    store: ApiKeyStore,
}

pub(crate) fn saved(storage: &Storage) -> Result<Vec<Arc<dyn UsageProvider>>, StorageError> {
    Ok(storage
        .load_provider_account_records(FAMILY)?
        .into_iter()
        .filter_map(|(identity, id, data)| {
            (provider_family(&id) == FAMILY
                && is_account_provider_id(&id)
                && serde_json::from_str::<serde_json::Value>(&data)
                    .is_ok_and(|d| d["antigravityLogin"] == true))
            .then(|| {
                Arc::new(Profile::new(FolderProfile { id, identity })) as Arc<dyn UsageProvider>
            })
        })
        .collect())
}

impl Profile {
    fn new(card: FolderProfile) -> Self {
        Self {
            store: ApiKeyStore::new_with_sources(&card.id, &[], &[]),
            card,
        }
    }

    pub fn prepare(
        storage: &Storage,
        home: &Path,
        expected: Option<&str>,
    ) -> Result<(Self, ProviderRefresh, zeroize::Zeroizing<String>), String> {
        let session = Session::read(home).map_err(|e| e.to_string())?;
        if expected.is_some_and(|expected| expected != session.identity) {
            return Err("Sign in to the same Antigravity account to reconnect.".into());
        }
        if expected.is_none()
            && saved(storage)
                .map_err(|_| "Could not read Antigravity accounts.")?
                .iter()
                .any(|p| p.account_identity() == Some(&session.identity))
        {
            return Err("This Antigravity account is already connected.".into());
        }
        let card = FolderProfile::resolve(storage, FAMILY, session.identity)?;
        let profile = Self::new(card);
        let mut cmd = session::command(home).map_err(|e| e.to_string())?;
        let (reading, updated) = profile
            .check(home, || super::usage(&mut cmd, true))
            .map_err(|e| e.to_string())?;
        Ok((
            profile,
            reading.map_err(|e| e.to_string())?,
            updated.encoded,
        ))
    }

    pub fn change(
        id: &str,
        value: Option<&str>,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let _guard = WRITE.lock().map_err(|_| vault_error().to_string())?;
        ApiKeyStore::new_with_sources(id, &[], &[]).change_with(value, commit)
    }

    fn check(
        &self,
        home: &Path,
        fetch: impl FnOnce() -> Result<ProviderSnapshot, ProviderError>,
    ) -> Result<(Result<ProviderRefresh, ProviderError>, Session), ProviderError> {
        let result = fetch();
        // Even a failed request may have rotated the CLI's saved credential.
        let session = Session::read(home)?;
        if session.identity != self.card.identity {
            return Err(session::invalid());
        }
        let reading = result.map(|snapshot| {
            verified_reading(
                FAMILY,
                Some(&self.card),
                snapshot,
                session.identity.clone(),
                Some(session.email.clone()),
            )
        });
        Ok((reading, session))
    }

    fn read(
        &self,
        fetch: impl FnOnce(&Path) -> Result<ProviderSnapshot, ProviderError>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let original = self
            .store
            .load()
            .map_err(|_| vault_error())?
            .ok_or_else(session::invalid)?;
        let session = Session::saved(original.as_str(), &self.card.identity)?;
        let home = session::temporary_home()?;
        session.restore(home.path())?;
        let (reading, updated) = self.check(home.path(), || fetch(home.path()))?;
        let _guard = WRITE.lock().map_err(|_| vault_error())?;
        let current = self.store.load().map_err(|_| vault_error())?;
        if current.as_ref().map(|s| s.as_str()) != Some(original.as_str()) {
            return Err(session::invalid());
        }
        if updated.encoded.as_str() != original.as_str() {
            self.store
                .save(&updated.encoded)
                .map_err(|_| vault_error())?;
        }
        reading
    }
}

impl UsageProvider for Profile {
    fn definition(&self) -> ProviderDefinition {
        let mut def = self.card.definition(super::definition());
        for metric in &mut def.metrics {
            metric.default_pinned = false;
        }
        def
    }
    fn has_local_credentials(&self) -> bool {
        true
    }
    fn manual_refresh_only(&self) -> bool {
        true
    }
    fn is_connected_profile(&self) -> bool {
        true
    }
    fn is_browser_profile(&self) -> bool {
        true
    }
    fn supports_account_names(&self) -> bool {
        true
    }
    fn account_identity(&self) -> Option<&str> {
        Some(&self.card.identity)
    }
    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Resolved(&self.card.identity)
    }
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|r| r.snapshot)
    }
    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        self.read(|home| super::usage(&mut session::command(home)?, true))
    }
}

fn default_email() -> Result<String, ProviderError> {
    let unverified = || {
        ProviderError::new(
            ProviderErrorKind::Authentication,
            "Check your default login with agy login --status, then refresh.",
        )
        .without_snapshot()
    };
    let mut cmd = super::background_command(super::cli_path().ok_or_else(unverified)?);
    cmd.args(["login", "--status"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    let output =
        super::output_with_timeout(&mut cmd, Duration::from_secs(15)).map_err(|_| unverified())?;
    if !output.status.success() {
        return Err(unverified());
    }
    let out = String::from_utf8_lossy(&output.stdout);
    let err = String::from_utf8_lossy(&output.stderr);
    signed_in_email(&out, &err).ok_or_else(unverified)
}

fn signed_in_email(out: &str, err: &str) -> Option<String> {
    let mut emails = out.lines().chain(err.lines()).filter_map(|s| {
        s.trim()
            .strip_prefix("Signed in as ")?
            .strip_suffix(").")?
            .split_once(" (")
            .map(|(email, _)| email)
    });
    let email = emails.next()?;
    emails.next().is_none().then(|| email.to_owned())
}

// Only a manual refresh with linked accounts needs to identify the default CLI.
pub(super) fn refresh_default(
    catalog: &RegistrySnapshot,
    fetch: impl FnOnce() -> Result<ProviderSnapshot, ProviderError>,
) -> Result<ProviderRefresh, ProviderError> {
    read_default(catalog, default_email, fetch)
}

fn read_default(
    catalog: &RegistrySnapshot,
    login: impl Fn() -> Result<String, ProviderError>,
    fetch: impl FnOnce() -> Result<ProviderSnapshot, ProviderError>,
) -> Result<ProviderRefresh, ProviderError> {
    let email = login()?;
    let identity = session::identity(&email)?;
    if catalog.has_profile(FAMILY, &identity) {
        let mut error = session::invalid().covered_by_another_account();
        error.attempted_identity = Some(identity);
        return Err(error);
    }
    let reading = fetch();
    if session::identity(&login()?)? != identity {
        return Err(session::invalid());
    }
    Ok(verified_reading(
        FAMILY,
        None,
        reading.map_err(ProviderError::without_snapshot)?,
        identity,
        Some(email),
    ))
}

#[cfg(test)]
mod tests;
