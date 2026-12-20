//! RFC 8628 polling for providers returning OAuth errors with HTTP 400.
//! Each provider validates its own browser URL and decides what identifies an account.
use std::time::Duration;

use reqwest::{Client, StatusCode};
use serde::{de::DeserializeOwned, Deserialize};
use tokio::time::{sleep, timeout};

const FAILED: &str = "Could not complete device sign-in. Try again.";
const EXPIRED: &str = "Sign-in expired. Request a new code.";

#[derive(Deserialize)]
pub(super) struct Challenge {
    device_code: String,
    pub user_code: String,
    pub verification_uri: Option<String>,
    pub verification_uri_complete: Option<String>,
    expires_in: u64,
    interval: Option<u64>,
}

impl Challenge {
    pub fn valid(&self) -> bool {
        !self.device_code.trim().is_empty()
            && self.expires_in > 0
            && (4..=32).contains(&self.user_code.len())
            && self
                .user_code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }

    pub async fn poll<T: DeserializeOwned>(
        &self,
        client: &Client,
        url: &str,
        client_id: &str,
    ) -> Result<T, &'static str> {
        let lifetime = self.expires_in.min(1800);
        let mut interval = self.interval.unwrap_or(5).max(1);
        timeout(Duration::from_secs(lifetime), async {
            loop {
                if interval >= lifetime {
                    return Err(EXPIRED);
                }
                sleep(Duration::from_secs(interval)).await;
                let response = client
                    .post(url)
                    .form(&[
                        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                        ("device_code", self.device_code.as_str()),
                        ("client_id", client_id),
                    ])
                    .send()
                    .await
                    .map_err(|_| FAILED)?;
                match response.status() {
                    StatusCode::OK => return response.json::<T>().await.map_err(|_| FAILED),
                    StatusCode::BAD_REQUEST => response
                        .json::<PollError>()
                        .await
                        .map_err(|_| FAILED)?
                        .retry(&mut interval)?,
                    StatusCode::TOO_MANY_REQUESTS => {
                        return Err("Too many sign-in attempts. Try again later.")
                    }
                    _ => return Err(FAILED),
                }
            }
        })
        .await
        .map_err(|_| EXPIRED)?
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
            "access_denied" => Err("Sign-in was declined."),
            "expired_token" => Err(EXPIRED),
            _ => Err(FAILED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn polling_honors_delays_and_stops_on_denial_or_expiry() {
        let mut interval = 5;
        let retry = |error: &str| PollError {
            error: error.into(),
            interval: None,
        };
        retry("authorization_pending").retry(&mut interval).unwrap();
        assert_eq!(interval, 5);
        retry("slow_down").retry(&mut interval).unwrap();
        assert_eq!(interval, 10);
        PollError {
            error: "slow_down".into(),
            interval: Some(23),
        }
        .retry(&mut interval)
        .unwrap();
        assert_eq!(interval, 23);
        assert!(retry("access_denied").retry(&mut interval).is_err());
        assert_eq!(retry("expired_token").retry(&mut interval), Err(EXPIRED));
    }
}
