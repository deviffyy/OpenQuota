use std::time::Duration;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, StatusCode, Url};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

const INVALID: &str = "Cursor could not complete sign-in. Try again or choose a profile folder.";

struct Attempt {
    authorize: Url,
    poll: Url,
}

impl Attempt {
    fn new() -> Result<Self, &'static str> {
        let mut bytes = [0u8; 32];
        SystemRandom::new().fill(&mut bytes).map_err(|_| INVALID)?;
        let verifier = URL_SAFE_NO_PAD.encode(bytes);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let id = uuid::Uuid::new_v4().to_string();
        let mut authorize =
            Url::parse("https://cursor.com/loginDeepControl").map_err(|_| INVALID)?;
        authorize
            .query_pairs_mut()
            .append_pair("uuid", &id)
            .append_pair("challenge", &challenge)
            .append_pair("mode", "login")
            .append_pair("redirectTarget", "cli");
        let mut poll = Url::parse("https://api2.cursor.sh/auth/poll").map_err(|_| INVALID)?;
        poll.query_pairs_mut()
            .append_pair("uuid", &id)
            .append_pair("verifier", &verifier);
        Ok(Self { authorize, poll })
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Grant {
    access_token: String,
    refresh_token: Option<String>,
}

async fn check(client: &Client, poll: &Url) -> Result<Option<Zeroizing<String>>, &'static str> {
    // The poll URL contains the verifier. Never return or log the HTTP error.
    let response = client.get(poll.clone()).send().await.map_err(|_| INVALID)?;
    match response.status() {
        StatusCode::ACCEPTED | StatusCode::NOT_FOUND => Ok(None),
        StatusCode::OK => {
            let grant = response.json::<Grant>().await.map_err(|_| INVALID)?;
            let token = Zeroizing::new(grant.access_token);
            if super::client::user_id(&token).is_none()
                || token.chars().any(char::is_whitespace)
                || super::auth::token_expiration(&token)
                    .is_some_and(|exp| exp <= chrono::Utc::now())
            {
                return Err(INVALID);
            }
            super::session::encode(&token, grant.refresh_token.as_deref())
                .map(Some)
                .ok_or(INVALID)
        }
        _ => Err(INVALID),
    }
}

pub(crate) async fn sign_in(open: impl FnOnce(&str) -> bool) -> Result<Zeroizing<String>, String> {
    let attempt = Attempt::new()?;
    let client = crate::providers::cli_login::sign_in_client()?;
    if !open(attempt.authorize.as_str()) {
        return Err("Could not open Cursor in your browser.".into());
    }
    tokio::time::timeout(Duration::from_secs(300), async {
        loop {
            tokio::time::sleep(Duration::from_secs(2)).await;
            if let Some(token) = check(&client, &attempt.poll).await? {
                return Ok(token);
            }
        }
    })
    .await
    .map_err(|_| "Cursor sign-in timed out. Try again.")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::test_http;

    #[test]
    fn challenges_are_unique_and_the_browser_never_sees_the_verifier() {
        let attempt = Attempt::new().unwrap();
        let auth: std::collections::HashMap<_, _> = attempt.authorize.query_pairs().collect();
        let poll: std::collections::HashMap<_, _> = attempt.poll.query_pairs().collect();
        assert_eq!(attempt.authorize.host_str(), Some("cursor.com"));
        assert_eq!(attempt.poll.host_str(), Some("api2.cursor.sh"));
        assert_eq!(auth["uuid"], poll["uuid"]);
        assert!(!auth.contains_key("verifier"));
        assert_eq!(
            auth["challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(poll["verifier"].as_bytes()))
        );
        assert_ne!(attempt.poll, Attempt::new().unwrap().poll);
    }

    #[test]
    fn only_pending_responses_are_retried_and_errors_are_redacted() {
        tauri::async_runtime::block_on(async {
            let client = crate::providers::cli_login::sign_in_client().unwrap();
            for status in [202, 404, 403, 429, 200, 307] {
                let base = test_http::serve_once(
                    status,
                    &[("Location", "http://127.0.0.1:1/")],
                    r#"{"accessToken":"secret"}"#,
                );
                let url = Url::parse(&format!("{base}/?verifier=private")).unwrap();
                let result = check(&client, &url).await;
                if matches!(status, 202 | 404) {
                    assert!(result.unwrap().is_none());
                } else {
                    assert_eq!(result.unwrap_err(), INVALID);
                }
            }
            let jwt = format!("x.{}.x", URL_SAFE_NO_PAD.encode(br#"{"sub":"oidc|work"}"#));
            let base = test_http::serve_once(200, &[], &format!(r#"{{"accessToken":"{jwt}"}}"#));
            let grant = check(&client, &Url::parse(&base).unwrap())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(grant.as_str(), jwt);
        });
    }
}
