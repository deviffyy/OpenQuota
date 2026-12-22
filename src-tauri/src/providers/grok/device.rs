//! Grok CLI device authorization. No CLI process, login file or local history.
use super::auth::{GrokAuthEntry, DEFAULT_CLIENT_ID};
use crate::providers::{cli_login, device_code::Challenge};
use chrono::{SecondsFormat, Utc};
use serde::Deserialize;
use zeroize::Zeroizing;

const ISSUER: &str = "https://auth.x.ai";
const CONFIRM: &str = "https://accounts.x.ai/oauth2/device";
const FAILED: &str = "Grok device sign-in failed. Try again or sign in with Grok CLI.";

fn confirmation_url(challenge: &Challenge) -> Result<String, &'static str> {
    if !challenge.valid() || challenge.verification_uri.as_deref() != Some(CONFIRM) {
        return Err(FAILED);
    }
    let expected = format!("{CONFIRM}?user_code={}", challenge.user_code);
    match &challenge.verification_uri_complete {
        Some(url) if url == &expected => Ok(expected),
        None => Ok(CONFIRM.into()),
        _ => Err(FAILED),
    }
}

#[derive(Deserialize)]
struct Grant {
    access_token: String,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
}

impl Grant {
    fn session(self) -> Result<Zeroizing<String>, &'static str> {
        if self.access_token.trim().is_empty()
            || self
                .refresh_token
                .as_ref()
                .is_some_and(|t| t.trim().is_empty())
        {
            return Err(FAILED);
        }
        let expires_at = self
            .expires_in
            .map(|seconds| {
                if seconds <= 0 {
                    return Err(FAILED);
                }
                let ttl = chrono::Duration::try_seconds(seconds).ok_or(FAILED)?;
                let expires = Utc::now().checked_add_signed(ttl).ok_or(FAILED)?;
                Ok(expires.to_rfc3339_opts(SecondsFormat::Millis, true))
            })
            .transpose()?;
        let entry = GrokAuthEntry {
            key: Some(self.access_token),
            refresh_token: self.refresh_token,
            expires_at,
            oidc_client_id: Some(DEFAULT_CLIENT_ID.into()),
            ..Default::default()
        };
        let key = format!("{ISSUER}::{DEFAULT_CLIENT_ID}");
        serde_json::to_string(&std::collections::BTreeMap::from([(key, entry)]))
            .map(Zeroizing::new)
            .map_err(|_| FAILED)
    }
}

pub(crate) async fn sign_in(
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Zeroizing<String>, &'static str> {
    authorize(ISSUER, open).await
}

pub(super) async fn authorize(
    server: &str,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Zeroizing<String>, &'static str> {
    let client = cli_login::sign_in_client()?;
    let response = client
        .post(format!("{server}/oauth2/device/code"))
        .form(&[
            ("client_id", DEFAULT_CLIENT_ID),
            ("scope", "openid email offline_access grok-cli:access"),
        ])
        .send()
        .await
        .map_err(|_| FAILED)?;
    if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err("Too many Grok sign-in attempts. Try again later.");
    }
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let challenge = response.json::<Challenge>().await.map_err(|_| FAILED)?;
    let url = confirmation_url(&challenge)?;
    if !open(&url, &challenge.user_code) {
        return Err("Could not show the Grok confirmation code.");
    }
    let grant: Grant = challenge
        .poll(
            &client,
            &format!("{server}/oauth2/token"),
            DEFAULT_CLIENT_ID,
        )
        .await?;
    grant.session()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmation_only_accepts_the_same_code_on_the_xai_device_page() {
        let mut challenge: Challenge = serde_json::from_str(r#"{"device_code":"test","user_code":"TEST-CODE","verification_uri":"https://accounts.x.ai/oauth2/device","expires_in":60}"#).unwrap();
        assert_eq!(confirmation_url(&challenge).unwrap(), CONFIRM);
        for url in [
            "https://accounts.x.ai.example.com/oauth2/device?user_code=TEST-CODE",
            "https://accounts.x.ai/oauth2/device?user_code=OTHER",
            "https://accounts.x.ai/oauth2/device?user_code=TEST-CODE&redirect=elsewhere",
        ] {
            challenge.verification_uri_complete = Some(url.into());
            assert!(confirmation_url(&challenge).is_err());
        }
        challenge.verification_uri_complete = None;
        challenge.verification_uri = Some("https://other.invalid/".into());
        assert!(confirmation_url(&challenge).is_err());
    }

    #[test]
    fn optional_renewal_fields_are_not_invented() {
        let grant: Grant = serde_json::from_str(r#"{"access_token":"fixture"}"#).unwrap();
        let store = super::super::auth::GrokAuthStore::Pending(grant.session().unwrap());
        let state = store.load_candidates().unwrap().pop().unwrap();
        assert!(state.entry.expires_at.is_none());
        assert!(store.refresh_token(&state).is_none());
    }

    #[test]
    fn invalid_device_grants_are_not_saved() {
        for (access, refresh, expiry) in [
            ("", "b", 1),
            ("a", " ", 1),
            ("a", "b", 0),
            ("a", "b", i64::MAX),
        ] {
            let grant = Grant {
                access_token: access.into(),
                refresh_token: Some(refresh.into()),
                expires_in: Some(expiry),
            };
            assert!(grant.session().is_err());
        }
    }
}
