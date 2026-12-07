use chrono::{DateTime, Utc};
use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::ClaudeError;

pub(super) struct UsageEndpoint(reqwest::Url);

impl UsageEndpoint {
    pub(super) fn from_base(base: &str) -> Result<Self, ClaudeError> {
        let mut url = reqwest::Url::parse(base.trim_end_matches('/'))
            .map_err(|_| ClaudeError::InvalidOAuthUrl)?;
        let host = url.host_str().ok_or(ClaudeError::InvalidOAuthUrl)?;
        if !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(ClaudeError::InvalidOAuthUrl);
        }
        if url.scheme() != "https" {
            let loopback = host == "localhost"
                || host
                    .trim_matches(['[', ']'])
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback());
            if url.scheme() != "http" || !loopback {
                return Err(ClaudeError::InvalidOAuthUrl);
            }
        }
        url.path_segments_mut()
            .map_err(|_| ClaudeError::InvalidOAuthUrl)?
            .pop_if_empty()
            .extend(["api", "oauth", "usage"]);
        Ok(Self(url))
    }
}

#[derive(Clone)]
pub struct ClaudeClient {
    client: Client,
    timeout: std::time::Duration,
}

impl ClaudeClient {
    pub fn new() -> Result<Self, ClaudeError> {
        Self::with_timeout(std::time::Duration::from_secs(15))
    }

    fn with_timeout(timeout: std::time::Duration) -> Result<Self, ClaudeError> {
        Ok(Self {
            timeout,
            client: Client::builder()
                .https_only(true)
                .timeout(timeout)
                .build()
                .map_err(|_| ClaudeError::ConnectionFailed)?,
        })
    }

    pub fn fetch_usage(
        &self,
        token: &str,
        endpoint: &UsageEndpoint,
    ) -> Result<(StatusCode, Value, Option<u64>), ClaudeError> {
        let started = std::time::Instant::now();
        // Plain HTTP is accepted only for a validated loopback endpoint.
        let client = if endpoint.0.scheme() == "http" {
            Client::builder()
                .no_proxy()
                .resolve_to_addrs(
                    "localhost",
                    &[
                        (std::net::Ipv4Addr::LOCALHOST, 0).into(),
                        (std::net::Ipv6Addr::LOCALHOST, 0).into(),
                    ],
                )
                .redirect(reqwest::redirect::Policy::none())
                .timeout(self.timeout)
                .build()
                .map_err(|_| ClaudeError::ConnectionFailed)?
        } else {
            self.client.clone()
        };
        let response = client
            .get(endpoint.0.clone())
            .bearer_auth(token.trim())
            .header("Accept", "application/json")
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", "claude-code/2.1.69")
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "claude usage request failed (transport)");
                ClaudeError::ConnectionFailed
            })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "claude usage HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| parse_retry_after(value, Utc::now()));
        let body = if status.is_success() {
            response.json().map_err(|_| ClaudeError::InvalidResponse)?
        } else {
            Value::Null
        };
        Ok((status, body, retry_after))
    }
}

fn parse_retry_after(value: &str, now: DateTime<Utc>) -> Option<u64> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds);
    }
    let date = DateTime::parse_from_rfc2822(value).ok()?.to_utc();
    let milliseconds = date.signed_duration_since(now).num_milliseconds().max(0) as u64;
    Some(milliseconds.div_ceil(1000))
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;

    use chrono::{TimeZone, Utc};

    use super::{parse_retry_after, ClaudeClient, UsageEndpoint};
    use crate::providers::{claude::ClaudeError, test_http};

    fn endpoint(base: &str) -> UsageEndpoint {
        UsageEndpoint::from_base(base).unwrap()
    }

    #[test]
    fn remote_endpoints_require_tls_and_loopback_redirects_are_not_followed() {
        for url in [
            "http://example.org",
            "http://localhost.example.org",
            "ftp://localhost",
            "https://user@example.org",
            "https://user:password@example.org",
            "https://example.org?key=value",
            "https://example.org#fragment",
        ] {
            assert!(matches!(
                UsageEndpoint::from_base(url),
                Err(ClaudeError::InvalidOAuthUrl)
            ));
        }
        for url in [
            "https://api.anthropic.com",
            "http://localhost:8000",
            "http://127.0.0.2",
            "http://[::1]",
        ] {
            assert!(UsageEndpoint::from_base(url).is_ok());
        }

        assert_eq!(
            endpoint("https://example.org/gateway/").0.as_str(),
            "https://example.org/gateway/api/oauth/usage"
        );
        let base = test_http::serve_once(307, &[("Location", "http://127.0.0.1:1/redirect")], "");
        let localhost = base.replace("127.0.0.1", "localhost");
        let (status, _, _) = ClaudeClient::new()
            .unwrap()
            .fetch_usage("test-token", &endpoint(&localhost))
            .unwrap();
        assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    }

    #[test]
    fn usage_success_reads_json_and_retry_after() {
        let base = test_http::serve_once(200, &[("retry-after", "120")], r#"{"plan":"max"}"#);
        let (status, body, retry_after) = ClaudeClient::new()
            .unwrap()
            .fetch_usage("secret-token", &endpoint(&base))
            .unwrap();

        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["plan"], "max");
        assert_eq!(retry_after, Some(120));
    }

    #[test]
    fn malformed_usage_and_timeout_return_safe_errors() {
        let malformed = test_http::serve_once(200, &[], "secret-token: not-json");
        let error = ClaudeClient::new()
            .unwrap()
            .fetch_usage("secret-token", &endpoint(&malformed))
            .unwrap_err();
        assert!(matches!(error, ClaudeError::InvalidResponse));
        assert!(!error.to_string().contains("secret-token"));

        let timeout = test_http::serve_once_after(
            test_http::TIMEOUT_TEST_RESPONSE_DELAY,
            200,
            &[],
            r#"{"plan":"max"}"#,
        );
        let error = ClaudeClient::with_timeout(test_http::TIMEOUT_TEST_CLIENT_LIMIT)
            .unwrap()
            .fetch_usage("secret-token", &endpoint(&timeout))
            .unwrap_err();
        assert!(matches!(error, ClaudeError::ConnectionFailed));
        assert!(!error.to_string().contains("secret-token"));
    }

    #[test]
    fn retry_after_accepts_seconds_and_http_dates() {
        let now = Utc.with_ymd_and_hms(2015, 10, 21, 7, 27, 0).unwrap();
        assert_eq!(parse_retry_after("120", now), Some(120));
        assert_eq!(
            parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT", now),
            Some(60)
        );
    }
}
