use std::sync::Mutex;

use chrono::Utc;
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use super::{
    client::CopilotClient,
    login::{client_id, Grant},
    CopilotError,
};
use crate::{
    models::ProviderErrorKind,
    providers::{api_key::ApiKeyStore, ProviderError},
};

// Protect the read/compare/write step against removal or reconnection. No HTTP under this lock.
static WRITE: Mutex<()> = Mutex::new(());
const STORAGE_ERROR: &str = "Could not update the GitHub session in the system keyring.";

pub(crate) fn change(
    id: &str,
    value: Option<&str>,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _guard = WRITE.lock().map_err(|_| STORAGE_ERROR)?;
    ApiKeyStore::new_with_sources(id, &[], &[]).change_with(value, commit)
}

pub(super) fn sign_in_again() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Authentication,
        "Sign in to this GitHub account again.",
    )
    .without_snapshot()
}

pub(super) fn storage_error() -> ProviderError {
    ProviderError::new(ProviderErrorKind::CredentialStorage, STORAGE_ERROR)
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub(super) access: String,
    refresh: Option<String>,
    expires: Option<i64>,
    refresh_expires: Option<i64>,
    client: String,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

fn valid_token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && value.bytes().all(|b| b.is_ascii_graphic())
}

impl Session {
    pub(super) fn from_grant(grant: Grant, id: &str) -> Option<Self> {
        let now = Utc::now().timestamp();
        let expiry = |seconds: u64| now.checked_add(i64::try_from(seconds).ok()?);
        let access = grant.access_token.filter(|s| valid_token(s))?;
        if grant.error.is_some()
            || grant.expires_in == Some(0)
            || grant
                .refresh_token
                .as_deref()
                .is_some_and(|v| !valid_token(v))
            || grant.refresh_token.is_some() != grant.expires_in.is_some()
        {
            return None;
        }
        Some(Self {
            access,
            refresh: grant.refresh_token,
            expires: match grant.expires_in {
                Some(s) => Some(expiry(s)?),
                None => None,
            },
            refresh_expires: match grant.refresh_token_expires_in {
                Some(s) => Some(expiry(s)?),
                None => None,
            },
            client: id.to_owned(),
        })
    }

    pub(super) fn decode(value: &str) -> Result<Self, ProviderError> {
        // Earlier builds stored a bare access token. Never use it as a refresh token.
        if !value.starts_with('{') && valid_token(value) {
            return Ok(Self {
                access: value.into(),
                refresh: None,
                expires: None,
                refresh_expires: None,
                client: String::new(),
            });
        }
        let session: Self = serde_json::from_str(value).map_err(|_| sign_in_again())?;
        if !valid_token(&session.access)
            || session.refresh.as_deref().is_some_and(|t| !valid_token(t))
        {
            return Err(sign_in_again());
        }
        Ok(session)
    }

    pub(super) fn encode(&self) -> Result<Zeroizing<String>, ProviderError> {
        serde_json::to_string(self)
            .map(Zeroizing::new)
            .map_err(|_| storage_error())
    }

    pub(super) fn renew_if_due(
        &self,
        client: &CopilotClient,
    ) -> Result<Option<Self>, ProviderError> {
        let now = Utc::now().timestamp();
        if self.expires.is_none_or(|at| at > now + 300) {
            return Ok(None);
        }
        let id = client_id()
            .filter(|id| *id == self.client)
            .ok_or_else(sign_in_again)?;
        let token = self.refresh.as_deref().ok_or_else(sign_in_again)?;
        if self.refresh_expires.is_some_and(|at| at <= now) {
            return Err(sign_in_again());
        }
        let grant = client.renew(id, token).map_err(|e| match e {
            CopilotError::InvalidToken => sign_in_again(),
            _ => ProviderError::from(e),
        })?;
        match grant.error.as_deref() {
            Some("bad_refresh_token" | "incorrect_client_credentials" | "invalid_grant") => {
                return Err(sign_in_again())
            }
            Some(_) => return Err(CopilotError::InvalidResponse.into()),
            None => {}
        }
        Self::from_grant(grant, id)
            .filter(|s| s.refresh.is_some())
            .map(Some)
            .ok_or_else(|| CopilotError::InvalidResponse.into())
    }

    pub(super) fn save_rotation(
        &self,
        store: &ApiKeyStore,
        previous: &str,
    ) -> Result<(), ProviderError> {
        let encoded = self.encode()?;
        let _guard = WRITE.lock().map_err(|_| storage_error())?;
        if store
            .load()
            .map_err(|_| storage_error())?
            .is_none_or(|current| current.as_str() != previous)
        {
            return Err(sign_in_again());
        }
        store.save(&encoded).map_err(|_| storage_error())
    }
}
