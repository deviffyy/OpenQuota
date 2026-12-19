use std::{collections::HashMap, sync::Mutex};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Duration, Local, Utc};
use ring::{hmac, rand::SystemRandom};

pub(super) fn parse_retry_after(value: &str, now: DateTime<Utc>) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds);
    }
    let date = DateTime::parse_from_rfc2822(value).ok()?.to_utc();
    let milliseconds = date.signed_duration_since(now).num_milliseconds().max(0) as u64;
    Some(milliseconds.div_ceil(1000))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("Rate limited. Try again after {}.", .0.with_timezone(&Local).format("%H:%M:%S"))]
pub(crate) struct RateLimited(DateTime<Utc>);

// Each runtime owns its waits. An automatic provider may see several logins,
// while replacing a connection creates a fresh runtime and retires its waits.
pub(super) struct RateLimits {
    waits: Mutex<HashMap<String, (RateLimited, u32)>>,
    secret: Option<hmac::Key>,
}

impl Default for RateLimits {
    fn default() -> Self {
        Self {
            waits: Mutex::default(),
            secret: hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).ok(),
        }
    }
}

impl RateLimits {
    // Waits never leave this runtime. If the OS can't supply randomness,
    // honor the server's delay for the endpoint without retaining the key.
    pub fn key_bucket(&self, key: &str, endpoint: &str) -> String {
        let Some(secret) = &self.secret else {
            return endpoint.to_owned();
        };
        let tag = hmac::sign(secret, key.as_bytes());
        format!("{endpoint}:{}", URL_SAFE_NO_PAD.encode(tag.as_ref()))
    }

    /// Some APIs serve credits and key usage separately. A throttled endpoint
    /// must not suppress the other reading or a different key's request.
    pub fn send_for_key<E: From<RateLimited>>(
        &self,
        key: &str,
        endpoint: &str,
        send: impl FnOnce() -> Result<reqwest::blocking::Response, E>,
    ) -> Result<reqwest::blocking::Response, E> {
        let identity = self.key_bucket(key, endpoint);
        self.check(&identity)?;
        let response = send()?;
        if response.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            let retry = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok());
            return Err(self.record(&identity, retry).into());
        }
        if response.status().is_success() {
            self.clear(&identity);
        }
        Ok(response)
    }

    pub fn check(&self, identity: &str) -> Result<(), RateLimited> {
        let limits = self.waits.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(limit, _)) = limits.get(identity) {
            if Utc::now() < limit.0 {
                return Err(limit);
            }
        }
        Ok(())
    }

    pub fn record(&self, identity: &str, retry_after: Option<&str>) -> RateLimited {
        let now = Utc::now();
        let mut limits = self.waits.lock().unwrap_or_else(|e| e.into_inner());
        let failures = limits.get(identity).map_or(0, |(_, count)| *count);
        let until = retry_after
            .and_then(|value| parse_retry_after(value, now))
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(Duration::try_seconds)
            .and_then(|delay| now.checked_add_signed(delay))
            .unwrap_or_else(|| now + Duration::minutes((5 << failures).min(60)));
        let limit = RateLimited(until);
        limits.insert(identity.to_owned(), (limit, (failures + 1).min(4)));
        limit
    }

    pub fn clear(&self, identity: &str) {
        self.waits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(identity);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wait_keys_are_private_to_a_runtime_and_endpoint() {
        let limits = RateLimits::default();
        let key = "test-only-access-key";
        let quota = limits.key_bucket(key, "quota");
        assert!(!quota.contains(key));
        assert_ne!(quota, RateLimits::default().key_bucket(key, "quota"));
        limits.record(&quota, Some("300"));
        assert!(limits.check(&limits.key_bucket(key, "quota")).is_err());
        assert!(limits.check(&limits.key_bucket("other", "quota")).is_ok());
        assert!(limits.check(&limits.key_bucket(key, "credits")).is_ok());
    }

    #[test]
    fn key_requests_honor_retry_after_before_reading_the_response_body() {
        let limits = RateLimits::default();
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .build()
            .unwrap();
        let url =
            crate::providers::test_http::serve_once(429, &[("Retry-After", "90")], "not JSON");
        let start = Utc::now();
        let send = || {
            limits.send_for_key("synthetic", "quota", || {
                Ok::<_, RateLimited>(client.get(&url).send().unwrap())
            })
        };
        let wait = send().unwrap_err();
        assert!(wait.0 >= start + Duration::seconds(90));
        assert!(wait.0 <= Utc::now() + Duration::seconds(90));
        assert_eq!(send().unwrap_err(), wait);
    }

    #[test]
    fn waits_are_per_login_and_respect_the_server() {
        let limits = RateLimits::default();
        let now = Utc::now();
        let until = limits.record("work", Some("90"));
        assert!(until.0 >= now + Duration::seconds(90));
        assert!(until.0 <= Utc::now() + Duration::seconds(90));
        assert_eq!(limits.check("work"), Err(until));
        assert!(limits.check("personal").is_ok());
        assert!(RateLimits::default().check("work").is_ok());
        limits.record("personal", Some("0"));
        assert!(limits.check("personal").is_ok());
        limits.clear("work");
        assert!(limits.check("work").is_ok());
    }

    #[test]
    fn missing_or_invalid_delays_grow_to_an_hour_and_success_resets_them() {
        let limits = RateLimits::default();
        for minutes in [5, 10, 20, 40, 60, 60] {
            let start = Utc::now();
            let wait = limits.record("work", Some("invalid")).0;
            assert!(wait >= start + Duration::minutes(minutes));
            assert!(wait <= Utc::now() + Duration::minutes(minutes));
        }
        limits.clear("work");
        assert!(limits.record("work", None).0 <= Utc::now() + Duration::minutes(5));
    }
}
