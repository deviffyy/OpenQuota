use std::sync::{Mutex, OnceLock};

use chrono::{DateTime, Duration, Utc};
use zeroize::Zeroizing;

use super::{
    auth::token_expiration,
    client::CursorClient,
    profiles::{identity, login_error},
    CursorAuthState, CursorError, CursorProvider,
};
use crate::{
    models::ProviderErrorKind,
    providers::{
        api_key::ApiKeyStore,
        folder_profile::{verified_reading, FolderProfile},
        ProviderError, ProviderRefresh,
    },
};

static WRITE: Mutex<()> = Mutex::new(());
const STORAGE: &str = "Cannot update the Cursor session in the system keyring.";
const EXPIRED: &str = "Sign in to this Cursor account again.";
const CHANGED: &str = "The Cursor login changed. Refresh the account again.";

pub(crate) fn change(
    id: &str,
    value: Option<&str>,
    commit: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let _guard = WRITE.lock().map_err(|_| STORAGE)?;
    ApiKeyStore::new_with_sources(id, &[], &[]).change_with(value, commit)
}

// Cursor usually issues a single JWT for both operations. Keep the existing
// single-token format and store a second token only when it differs.
pub(super) fn encode(access: &str, refresh: Option<&str>) -> Option<Zeroizing<String>> {
    let valid = |value: &str| !value.is_empty() && value.bytes().all(|b| b.is_ascii_graphic());
    if !valid(access) || refresh.is_some_and(|token| !valid(token)) {
        return None;
    }
    let mut value = Zeroizing::new(access.to_owned());
    if let Some(other) = refresh.filter(|other| *other != access) {
        value.push('\n');
        value.push_str(other);
    }
    Some(value)
}

pub(super) fn parts(value: &str) -> (&str, &str) {
    value.split_once('\n').unwrap_or((value, value))
}

pub(super) struct Browser {
    store: ApiKeyStore,
    name: OnceLock<Option<String>>,
}

fn storage_error() -> ProviderError {
    ProviderError::new(ProviderErrorKind::CredentialStorage, STORAGE)
}

impl Browser {
    pub(super) fn new(store: ApiKeyStore) -> Self {
        Self {
            store,
            name: OnceLock::new(),
        }
    }

    pub(super) fn label(
        &self,
        client: &CursorClient,
        access: &str,
        email: Option<String>,
    ) -> Option<String> {
        email.or_else(|| {
            self.name
                .get_or_init(|| client.profile_name(access))
                .clone()
        })
    }

    fn load(&self) -> Result<Zeroizing<String>, ProviderError> {
        let value = self
            .store
            .load()
            .map_err(|_| storage_error())?
            .ok_or_else(|| login_error(EXPIRED))?;
        Ok(Zeroizing::new(value.as_str().to_owned()))
    }

    fn rotate(
        &self,
        client: &CursorClient,
        previous: &str,
        now: DateTime<Utc>,
    ) -> Result<Zeroizing<String>, ProviderError> {
        let (access, refresh) = parts(previous);
        let response = client.renew(refresh)?;
        let data = response.json().unwrap_or_default();
        if data["shouldLogout"] == true || matches!(response.status.as_u16(), 400 | 401 | 403) {
            return Err(login_error(EXPIRED));
        }
        if !response.status.is_success() {
            return Err(CursorError::RequestFailed(response.status.as_u16()).into());
        }
        let next = data["access_token"]
            .as_str()
            .ok_or(CursorError::InvalidResponse)?;
        if identity(next)? != identity(access)? {
            return Err(login_error(CHANGED));
        }
        if token_expiration(next).is_none_or(|exp| exp <= now) {
            return Err(CursorError::InvalidResponse.into());
        }
        // A missing replacement preserves a separate refresh grant. When both
        // operations used one token, the new access token replaces it.
        let replacement = data["refresh_token"]
            .as_str()
            .or_else(|| (access != refresh).then_some(refresh));
        let session = encode(next, replacement).ok_or(CursorError::InvalidResponse)?;
        // Removal and reconnect take the same lock. Never hold it across HTTP.
        let _guard = WRITE.lock().map_err(|_| storage_error())?;
        if self.load()?.as_str() != previous {
            return Err(login_error(CHANGED));
        }
        self.store.save(&session).map_err(|_| storage_error())?;
        Ok(session)
    }

    pub(super) fn read(
        &self,
        provider: &CursorProvider,
        profile: &FolderProfile,
        now: DateTime<Utc>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let mut value = self.load()?;
        let access = parts(&value).0;
        if identity(access)? != profile.identity {
            return Err(login_error(CHANGED));
        }
        let expires = token_expiration(access);
        let due = expires.is_some_and(|exp| exp <= now + Duration::days(7));
        if due {
            match self.rotate(&provider.client, &value, now) {
                Ok(next) => value = next,
                Err(error)
                    if expires.is_some_and(|exp| exp > now)
                        && matches!(
                            error.kind(),
                            ProviderErrorKind::Network | ProviderErrorKind::InvalidResponse
                        ) => {}
                Err(error) => return Err(error),
            }
        }
        let read = |value: &str| {
            let auth = CursorAuthState {
                access_token: parts(value).0.to_owned(),
            };
            provider
                .refresh_with_auth(&auth, now)
                .map(|snapshot| (snapshot, auth.email()))
        };
        let result = match read(&value) {
            Err(CursorError::TokenExpired) if !due => {
                value = self.rotate(&provider.client, &value, now)?;
                read(&value)
            }
            result => result,
        };
        let (snapshot, email) = result.map_err(|e| match e {
            CursorError::TokenExpired | CursorError::RequestFailed(403) => login_error(EXPIRED),
            _ => ProviderError::from(e),
        })?;
        let name = self.label(&provider.client, parts(&value).0, email);
        if self.load()? != value {
            return Err(login_error(CHANGED));
        }
        Ok(verified_reading(
            "cursor",
            Some(profile),
            snapshot,
            profile.identity.clone(),
            name,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{cursor::client::Endpoints, test_http};
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    fn jwt(user: &str) -> String {
        let claims = serde_json::json!({"sub":user, "exp":9999999999_i64});
        format!("a.{}.c", URL_SAFE_NO_PAD.encode(claims.to_string()))
    }

    fn client(reply: &str) -> CursorClient {
        let base = test_http::serve_once(200, &[], reply);
        CursorClient::with_endpoints(Endpoints {
            usage: base.clone(),
            plan: base.clone(),
            credits: base.clone(),
            rest_usage: base.clone(),
            usage_summary: base.clone(),
            merged_credits: base.clone(),
            usage_status: base.clone(),
            stripe: base.clone(),
            csv: base.clone(),
            profile: base.clone(),
            renew: base,
        })
        .unwrap()
    }

    #[test]
    fn refresh_preserves_distinct_tokens_and_rejects_injected_delimiters() {
        let token = jwt("work");
        assert_eq!(
            parts(&encode(&token, Some("rotation")).unwrap()),
            (token.as_str(), "rotation")
        );
        assert_eq!(encode(&token, Some(&token)).unwrap().as_str(), token);
        assert!(encode(&token, Some("second\nthird")).is_none());
        assert!(encode(&token, Some("")).is_none());
    }

    #[test]
    fn missing_refresh_field_keeps_only_a_distinct_grant() {
        let old = jwt("work");
        let next = format!("{old}-new");
        let reply = serde_json::json!({"access_token":next}).to_string();
        let store = ApiKeyStore::in_memory();
        let browser = Browser::new(store.clone());
        for grant in [None, Some("rotation")] {
            let previous = encode(&old, grant).unwrap();
            store.save(&previous).unwrap();
            let saved = browser
                .rotate(&client(&reply), &previous, Utc::now())
                .unwrap();
            assert_eq!(parts(&saved), (next.as_str(), grant.unwrap_or(&next)));
        }
    }

    #[test]
    fn stale_renewals_and_mismatched_accounts_never_replace_a_login() {
        let token = jwt("work");
        let store = ApiKeyStore::in_memory();
        let browser = Browser::new(store.clone());
        let reply =
            serde_json::json!({"access_token":token,"refresh_token":"rotation"}).to_string();
        assert!(browser.rotate(&client(&reply), &token, Utc::now()).is_err());
        assert!(store.load().unwrap().is_none());
        store.save("replacement").unwrap();
        assert!(browser.rotate(&client(&reply), &token, Utc::now()).is_err());
        assert_eq!(store.load().unwrap().unwrap().as_str(), "replacement");
        store.save(&token).unwrap();
        for response in [
            serde_json::json!({"access_token":jwt("personal")}),
            serde_json::json!({"shouldLogout":true, "access_token":token}),
        ] {
            let error = browser
                .rotate(&client(&response.to_string()), &token, Utc::now())
                .unwrap_err();
            assert_eq!(error.kind(), ProviderErrorKind::Authentication);
            assert!(error.discards_snapshot());
            assert_eq!(store.load().unwrap().unwrap().as_str(), token);
        }
        let saved = browser.rotate(&client(&reply), &token, Utc::now()).unwrap();
        assert_eq!(parts(&saved).1, "rotation");
        assert_eq!(store.load().unwrap().unwrap().as_str(), saved.as_str());
    }
}
