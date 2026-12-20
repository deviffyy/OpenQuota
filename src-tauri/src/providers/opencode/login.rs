//! A Console session belongs to the member and workspace chosen in the browser.
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::{
    sync::oneshot,
    time::{sleep, timeout},
};
use zeroize::{Zeroize, Zeroizing};

pub(super) const SERVER: &str = "https://opencode.ai/console";
const FAILED: &str = "OpenCode sign-in failed. Try again or use a Go API key.";
const INVALID: &str = "OpenCode did not return a verified workspace. Sign in again.";
const EXPIRED: &str = "OpenCode sign-in expired. Request a new code.";
const LIMITED: &str = "Too many OpenCode sign-in attempts. Try again later.";

// A refresh must use the same client that requested the device code.
// Sessions saved before direct sign-in were issued to the CLI.
#[derive(Clone, Copy, Default, Deserialize, Serialize)]
pub(super) enum DeviceClient {
    #[default]
    Cli,
    OpenQuota,
}

impl DeviceClient {
    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Cli => "opencode-cli",
            Self::OpenQuota => "openquota",
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    #[serde(default)]
    pub(super) client: DeviceClient,
    pub access: String,
    pub refresh: String,
    pub expires: i64,
    pub user: String,
    pub org: String,
    pub label: Option<String>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.access.zeroize();
        self.refresh.zeroize();
    }
}

impl Session {
    pub fn identity(&self) -> String {
        crate::hashing::sha256_hex(format!("console\0{}\0{}", self.user, self.org).as_bytes())
    }

    pub fn encode(&self) -> Result<Zeroizing<String>, String> {
        serde_json::to_string(self)
            .map(Zeroizing::new)
            .map_err(|_| INVALID.into())
    }
}

#[derive(Deserialize)]
pub(super) struct Grant {
    pub access_token: String,
    pub refresh_token: String,
    pub expires_in: i64,
    pub org_id: Option<String>,
}

impl Grant {
    pub(super) fn expires(&self) -> Option<i64> {
        if self.access_token.trim().is_empty()
            || self.refresh_token.trim().is_empty()
            || self.expires_in <= 0
        {
            return None;
        }
        chrono::Utc::now()
            .timestamp_millis()
            .checked_add(self.expires_in.checked_mul(1000)?)
    }
}

#[derive(Deserialize)]
struct Challenge {
    device_code: String,
    user_code: String,
    verification_uri_complete: String,
    expires_in: u64,
    interval: Option<u64>,
}

impl Challenge {
    fn confirmation_url(&self) -> Result<String, &'static str> {
        if self.device_code.trim().is_empty()
            || self.expires_in == 0
            || !(4..=32).contains(&self.user_code.len())
            || !self
                .user_code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(FAILED);
        }
        // Only open the exact Console prompt for the code shown in the app.
        let path = self
            .verification_uri_complete
            .strip_prefix("https://opencode.ai")
            .unwrap_or(&self.verification_uri_complete);
        let query = path.strip_prefix("/console/device?").ok_or(FAILED)?;
        let code = format!("user_code={}", self.user_code);
        let client = format!("client_id={}", DeviceClient::OpenQuota.id());
        if query != code
            && query != format!("{code}&{client}")
            && query != format!("{client}&{code}")
        {
            return Err(FAILED);
        }
        Ok(format!("https://opencode.ai{path}"))
    }
}

#[derive(Deserialize)]
struct PollError {
    error: String,
    interval: Option<u64>,
}

impl PollError {
    fn retry(self, interval: &mut u64) -> Result<(), &'static str> {
        match self.error.as_str() {
            "authorization_pending" => Ok(()),
            "slow_down" => {
                *interval = interval
                    .saturating_add(5)
                    .max(self.interval.unwrap_or_default());
                Ok(())
            }
            "access_denied" => Err("OpenCode sign-in was declined."),
            "expired_token" => Err(EXPIRED),
            _ => Err(FAILED),
        }
    }
}

async fn authorize(
    client: &Client,
    server: &str,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Grant, &'static str> {
    let id = DeviceClient::OpenQuota.id();
    let response = client
        .post(format!("{server}/auth/device/code"))
        .form(&[("client_id", id), ("supports_org_scope", "true")])
        .send()
        .await
        .map_err(|_| FAILED)?;
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Err(LIMITED);
    }
    if !response.status().is_success() {
        return Err(FAILED);
    }
    let challenge = response.json::<Challenge>().await.map_err(|_| FAILED)?;
    let url = challenge.confirmation_url()?;
    if !open(&url, &challenge.user_code) {
        return Err("Could not open the OpenCode sign-in page.");
    }
    let lifetime = challenge.expires_in.min(900);
    let mut interval = challenge.interval.unwrap_or(5).max(1);
    timeout(Duration::from_secs(lifetime), async {
        loop {
            if interval >= lifetime {
                return Err(EXPIRED);
            }
            sleep(Duration::from_secs(interval)).await;
            let response = client
                .post(format!("{server}/auth/device/token"))
                .form(&[
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                    ("device_code", challenge.device_code.as_str()),
                    ("client_id", id),
                ])
                .send()
                .await
                .map_err(|_| FAILED)?;
            match response.status() {
                StatusCode::OK => return response.json::<Grant>().await.map_err(|_| INVALID),
                StatusCode::BAD_REQUEST => response
                    .json::<PollError>()
                    .await
                    .map_err(|_| FAILED)?
                    .retry(&mut interval)?,
                StatusCode::TOO_MANY_REQUESTS => return Err(LIMITED),
                _ => return Err(FAILED),
            }
        }
    })
    .await
    .map_err(|_| EXPIRED)?
}

#[derive(Deserialize)]
struct User {
    id: String,
    email: Option<String>,
}

#[derive(Deserialize)]
struct Organization {
    id: String,
    name: Option<String>,
}

fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 256 && !s.chars().any(|c| c.is_control() || c.is_whitespace())
}

async fn workspace(client: &Client, server: &str, grant: Grant) -> Result<Session, &'static str> {
    let expires = grant.expires().ok_or(INVALID)?;
    let org = grant.org_id.filter(|id| valid_id(id)).ok_or(INVALID)?;
    let read = |path: &str| {
        client
            .get(format!("{server}/api/{path}"))
            .bearer_auth(&grant.access_token)
            .header("x-org-id", &org)
            .send()
    };
    let (user, orgs) = tokio::try_join!(read("user"), read("orgs")).map_err(|_| FAILED)?;
    if !user.status().is_success() || !orgs.status().is_success() {
        return Err(INVALID);
    }
    let user = user.json::<User>().await.map_err(|_| INVALID)?;
    let orgs = orgs
        .json::<Vec<Organization>>()
        .await
        .map_err(|_| INVALID)?;
    let selected = orgs
        .into_iter()
        .find(|item| item.id == org)
        .ok_or(INVALID)?;
    if !valid_id(&user.id) {
        return Err(INVALID);
    }
    let label = selected
        .name
        .into_iter()
        .chain(user.email)
        .map(|s| s.trim().to_owned())
        .find(|s| {
            !s.is_empty()
                && s != &org
                && s != &user.id
                && s.chars().count() <= 120
                && !s.chars().any(char::is_control)
        });
    Ok(Session {
        client: DeviceClient::OpenQuota,
        access: grant.access_token,
        refresh: grant.refresh_token,
        expires,
        user: user.id,
        org,
        label,
    })
}

async fn login(
    server: &str,
    cancel: &mut oneshot::Receiver<()>,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Option<Session>, String> {
    let client = crate::providers::cli_login::sign_in_client()?;
    tokio::select! {
        biased;
        _ = cancel => Ok(None),
        result = async {
            let grant = authorize(&client, server, open).await?;
            workspace(&client, server, grant).await
        } => result.map(Some).map_err(String::from),
    }
}

pub(crate) async fn sign_in(
    cancel: &mut oneshot::Receiver<()>,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Option<Session>, String> {
    login(SERVER, cancel, open).await
}

#[cfg(test)]
mod tests {
    use super::super::{client::OpenCodeClient, tests::mock_console, RateLimits};
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tauri::async_runtime::block_on;

    const CODE: &str = r#"{"device_code":"fixture","user_code":"TEST-CODE","verification_uri_complete":"/console/device?user_code=TEST-CODE&client_id=openquota","expires_in":60,"interval":1}"#;
    const GRANT: &str = r#"{"access_token":"initial","refresh_token":"original","expires_in":3600,"org_id":"org2"}"#;

    #[test]
    fn console_sign_in_uses_our_client_and_the_workspace_selected_in_the_browser() {
        let pending = AtomicBool::new(true);
        let server = mock_console(move |path, request| match path {
            "/auth/device/code"
                if request.contains("client_id=openquota")
                    && request.contains("supports_org_scope=true") =>
            {
                (200, CODE)
            }
            "/auth/device/token"
                if request.contains("client_id=openquota")
                    && request.contains("device_code=fixture") =>
            {
                if pending.swap(false, Ordering::SeqCst) {
                    (400, r#"{"error":"authorization_pending"}"#)
                } else {
                    (200, GRANT)
                }
            }
            "/api/user" | "/api/orgs"
                if request.contains("authorization: bearer initial")
                    && request.contains("x-org-id: org2") =>
            {
                if path == "/api/user" {
                    (200, r#"{"id":"member","email":"test@example.invalid"}"#)
                } else {
                    (
                        200,
                        r#"[{"id":"org1","name":"Other"},{"id":"org2","name":"Studio"}]"#,
                    )
                }
            }
            _ => (403, "{}"),
        });
        let (_send, mut cancel) = oneshot::channel();
        let result = block_on(login(&server, &mut cancel, |url, code| {
            code == "TEST-CODE"
                && url
                    == "https://opencode.ai/console/device?user_code=TEST-CODE&client_id=openquota"
        }))
        .unwrap()
        .unwrap();
        assert_eq!(result.user, "member");
        assert_eq!(result.org, "org2");
        assert_eq!(result.label.as_deref(), Some("Studio"));
        assert_eq!(result.client.id(), "openquota");
    }

    #[test]
    fn cancellation_stops_before_polling_and_untrusted_prompts_never_open() {
        let server = mock_console(|_, _| (200, CODE));
        let (send, mut cancel) = oneshot::channel();
        let result = block_on(login(&server, &mut cancel, |_, _| send.send(()).is_ok()));
        assert!(result.unwrap().is_none());

        let mut challenge: Challenge = serde_json::from_str(CODE).unwrap();
        challenge.verification_uri_complete = challenge.confirmation_url().unwrap();
        assert!(challenge.confirmation_url().is_ok());
        challenge.verification_uri_complete = "/console/device?user_code=TEST-CODE".into();
        assert!(challenge.confirmation_url().is_ok());
        for bad in [
            "https://opencode.ai.example.org/console/device?user_code=TEST-CODE&client_id=openquota",
            "/console/device?user_code=OTHER",
            "/console/device?user_code=TEST-CODE&client_id=other",
            "/console/device?user_code=TEST-CODE&user_code=OTHER",
            "/console/device?user_code=TEST-CODE&next=elsewhere",
        ] {
            challenge.verification_uri_complete = bad.into();
            assert!(challenge.confirmation_url().is_err());
        }
    }

    #[test]
    fn polling_honors_delays_and_stops_on_denial_expiry_or_rate_limits() {
        let mut interval = 5;
        let retry = |error: &str| PollError {
            error: error.into(),
            interval: None,
        };
        retry("slow_down").retry(&mut interval).unwrap();
        assert_eq!(interval, 10);
        assert!(retry("access_denied").retry(&mut interval).is_err());
        assert_eq!(retry("expired_token").retry(&mut interval), Err(EXPIRED));
        let server = mock_console(|_, _| (429, "{}"));
        let (_send, mut cancel) = oneshot::channel();
        let error = block_on(login(&server, &mut cancel, |_, _| {
            panic!("unexpected browser")
        }));
        assert_eq!(error.err().as_deref(), Some(LIMITED));
    }

    #[test]
    fn cannot_link_an_unscoped_token_or_an_org_outside_the_signed_in_memberships() {
        let server = mock_console(|path, _| match path {
            "/api/user" => (200, r#"{"id":"member"}"#),
            "/api/orgs" => (200, r#"[{"id":"org1","name":"Other"}]"#),
            _ => (403, "{}"),
        });
        block_on(async {
            let client = crate::providers::cli_login::sign_in_client().unwrap();
            for org in [None, Some("org2".to_owned())] {
                let mut grant: Grant = serde_json::from_str(GRANT).unwrap();
                grant.org_id = org;
                assert_eq!(
                    workspace(&client, &server, grant).await.err(),
                    Some(INVALID)
                );
            }
        });
    }

    #[test]
    fn existing_and_new_connections_renew_with_their_original_client() {
        let saved =
            r#"{"access":"initial","refresh":"original","user":"u","org":"org2","expires":0}"#;
        let previous = serde_json::from_str::<Session>(saved).unwrap();
        let mut current = serde_json::from_str::<Session>(saved).unwrap();
        current.client = DeviceClient::OpenQuota;
        assert_eq!(previous.identity(), current.identity());
        for (session, expected) in [(previous, "opencode-cli"), (current, "openquota")] {
            let mut session: Session = serde_json::from_str(&session.encode().unwrap()).unwrap();
            let server = mock_console(move |path, request| {
                if path == "/auth/device/token"
                    && request.contains("grant_type=refresh_token")
                    && request.contains(&format!("client_id={expected}"))
                {
                    (
                        200,
                        r#"{"access_token":"updated","refresh_token":"rotated","expires_in":3600,"org_id":"org2"}"#,
                    )
                } else {
                    (400, "{}")
                }
            });
            let client = OpenCodeClient::for_test(&server, Duration::from_secs(2));
            client.renew(&mut session, &RateLimits::default()).unwrap();
            assert_eq!(session.refresh, "rotated");
            assert_eq!(session.client.id(), expected);
        }
    }
}
