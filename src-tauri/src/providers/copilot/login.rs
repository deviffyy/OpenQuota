use std::time::Duration;

use super::session::Session;
use reqwest::{header::ACCEPT, Client};
use serde::Deserialize;

use super::client::{valid_host, GITHUB};

const INVALID: &str =
    "GitHub could not complete sign-in. Try again or choose a GitHub CLI account.";
const EXPIRED: &str = "GitHub sign-in expired. Request a new code.";

// Public device client. Distributors can use their own application or opt out with an empty ID.
const OPENQUOTA_CLIENT_ID: &str = "Ov23liuBf9qKH19f85NO";

pub(crate) fn client_id() -> Option<&'static str> {
    let id = option_env!("OPENQUOTA_GITHUB_CLIENT_ID")
        .unwrap_or(OPENQUOTA_CLIENT_ID)
        .trim();
    (!id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)))
    .then_some(id)
}

pub(crate) fn domain(input: Option<&str>, expected: Option<&str>) -> Result<String, &'static str> {
    // Reconnect is bound to the saved identity, including its enterprise tenant.
    let host = match expected {
        Some(identity) => identity
            .strip_prefix("github:")
            .ok_or(INVALID)?
            .split_once(':')
            .map_or(GITHUB, |(host, _)| host),
        None => input
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(GITHUB),
    };
    let host = host.to_ascii_lowercase();
    if !valid_host(&host) {
        return Err("Use github.com or your company.ghe.com hostname.");
    }
    Ok(host)
}

#[derive(Deserialize)]
struct Challenge {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    interval: Option<u64>,
}

impl Challenge {
    fn confirm(
        &self,
        host: &str,
        open: impl FnOnce(&str, &str) -> bool,
    ) -> Result<(), &'static str> {
        let url = format!("https://{host}/login/device");
        if self.verification_uri.trim_end_matches('/') != url
            || self.device_code.is_empty()
            || self.expires_in == 0
            || !(4..=20).contains(&self.user_code.len())
            || !self
                .user_code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(INVALID);
        }
        if !open(&url, &self.user_code) {
            return Err("Could not open GitHub in your browser.");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub(super) struct Grant {
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub expires_in: Option<u64>,
    pub refresh_token_expires_in: Option<u64>,
    pub error: Option<String>,
    interval: Option<u64>,
}

impl Grant {
    fn result(self, interval: &mut u64, id: &str) -> Result<Option<Session>, &'static str> {
        match self.error.as_deref() {
            Some("authorization_pending") => Ok(None),
            Some("slow_down") => {
                *interval = (*interval + 5)
                    .max(self.interval.unwrap_or_default())
                    .min(900);
                Ok(None)
            }
            Some("access_denied") => Err("GitHub sign-in was declined."),
            Some("expired_token") => Err(EXPIRED),
            Some(_) => Err(INVALID),
            None => Session::from_grant(self, id).map(Some).ok_or(INVALID),
        }
    }
}

async fn post<T: serde::de::DeserializeOwned>(
    client: &Client,
    url: String,
    data: &[(&str, &str)],
) -> Result<T, &'static str> {
    let res = client
        .post(url)
        .header(ACCEPT, "application/json")
        .form(data)
        .send()
        .await
        .map_err(|_| INVALID)?;
    if !res.status().is_success() {
        return Err(INVALID);
    }
    res.json().await.map_err(|_| INVALID)
}

pub(crate) async fn sign_in(
    host: &str,
    open: impl FnOnce(&str, &str) -> bool,
) -> Result<Session, String> {
    let id = client_id().ok_or("This build supports GitHub CLI sign-in only.")?;
    let client = crate::providers::cli_login::sign_in_client()?;
    let challenge: Challenge = post(
        &client,
        format!("https://{host}/login/device/code"),
        &[("client_id", id), ("scope", "read:user")],
    )
    .await?;
    let mut interval = challenge.interval.unwrap_or(5).clamp(5, 900);
    let timeout = Duration::from_secs(challenge.expires_in.min(900));
    tokio::time::timeout(timeout, async {
        challenge.confirm(host, open)?;
        loop {
            tokio::time::sleep(Duration::from_secs(interval)).await;
            let grant: Grant = post(
                &client,
                format!("https://{host}/login/oauth/access_token"),
                &[
                    ("client_id", id),
                    ("device_code", &challenge.device_code),
                    ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ],
            )
            .await?;
            if let Some(token) = grant.result(&mut interval, id)? {
                return Ok(token);
            }
        }
    })
    .await
    .map_err(|_| EXPIRED)?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enterprise_sign_in_cannot_redirect_or_switch_hosts_on_reconnect() {
        assert_eq!(domain(None, None).unwrap(), GITHUB);
        assert_eq!(domain(Some("Work.GHE.com"), None).unwrap(), "work.ghe.com");
        assert!(domain(Some("github.com@evil.test"), None).is_err());
        assert_eq!(
            domain(Some("other.ghe.com"), Some("github:work.ghe.com:12")).unwrap(),
            "work.ghe.com"
        );
        let mut c = Challenge {
            device_code: "internal".into(),
            user_code: "ABCD-1234".into(),
            verification_uri: "https://evil.test/login/device".into(),
            expires_in: 180,
            interval: None,
        };
        assert!(c.confirm(GITHUB, |_, _| panic!()).is_err());
        c.verification_uri = "https://github.com/login/device".into();
        assert!(c.confirm("org.ghe.com", |_, _| panic!()).is_err());
        c.confirm(GITHUB, |url, code| {
            url == "https://github.com/login/device" && code == "ABCD-1234"
        })
        .unwrap();
    }

    #[test]
    fn honors_github_polling_delays_and_stops_on_denial() {
        let mut interval = 5;
        let mut read = |json: &str| {
            serde_json::from_str::<Grant>(json)
                .unwrap()
                .result(&mut interval, "test-app")
        };
        assert!(read(r#"{"error":"authorization_pending"}"#)
            .unwrap()
            .is_none());
        assert!(read(r#"{"error":"slow_down","interval":12}"#)
            .unwrap()
            .is_none());
        assert!(read(r#"{"error":"slow_down"}"#).unwrap().is_none());
        assert!(read(r#"{"error":"access_denied","access_token":"private"}"#).is_err());
        assert_eq!(read(r#"{"error":"expired_token"}"#).err().unwrap(), EXPIRED);
        assert_eq!(
            read(r#"{"access_token":"grant"}"#).unwrap().unwrap().access,
            "grant"
        );
        assert_eq!(interval, 17);
    }
}
