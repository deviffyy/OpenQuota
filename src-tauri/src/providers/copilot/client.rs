use std::time::Duration;

use reqwest::{blocking::Client, StatusCode, Url};
use serde_json::Value;

use super::CopilotError;

pub(super) const GITHUB: &str = "github.com";

// Named CLI credentials must only be sent to their own GitHub Cloud host.
pub(super) fn valid_host(host: &str) -> bool {
    host == GITHUB
        || host.strip_suffix(".ghe.com").is_some_and(|tenant| {
            !tenant.is_empty()
                && tenant.len() <= 63
                && !tenant.starts_with('-')
                && !tenant.ends_with('-')
                && tenant
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
}

#[derive(Debug)]
pub(super) struct CopilotResponse {
    pub(super) status: StatusCode,
    pub(super) body: Value,
}

pub(super) struct CopilotClient {
    client: Client,
    pub(super) host: String,
    usage_url: String,
    orgs_url: String,
    api_base_url: String,
    token_url: String,
}

impl CopilotClient {
    pub(super) fn new() -> Result<Self, CopilotError> {
        Self::for_host(GITHUB)
    }

    pub(super) fn for_host(host: &str) -> Result<Self, CopilotError> {
        if !valid_host(host) {
            return Err(CopilotError::InvalidResponse);
        }
        let base = format!("https://api.{host}/");
        let mut client = Self::with_endpoints(
            &format!("{base}copilot_internal/user"),
            &format!("{base}user/orgs?per_page=100"),
            &base,
            format!("https://{host}/login/oauth/access_token"),
            Duration::from_secs(15),
        )?;
        client.host = host.to_owned();
        Ok(client)
    }

    pub(super) fn qualify(&self, login: &str) -> String {
        if self.host == GITHUB {
            login.to_owned()
        } else {
            format!("{login}@{}", self.host)
        }
    }

    fn with_endpoints(
        usage_url: &str,
        orgs_url: &str,
        api_base_url: &str,
        token_url: String,
        timeout: Duration,
    ) -> Result<Self, CopilotError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .build()
            .map_err(|_| CopilotError::ConnectionFailed)?;
        Url::parse(usage_url).map_err(|_| CopilotError::InvalidResponse)?;
        Url::parse(orgs_url).map_err(|_| CopilotError::InvalidResponse)?;
        Url::parse(api_base_url).map_err(|_| CopilotError::InvalidResponse)?;
        Ok(Self {
            client,
            host: GITHUB.into(),
            usage_url: usage_url.to_owned(),
            orgs_url: orgs_url.to_owned(),
            api_base_url: api_base_url.to_owned(),
            token_url,
        })
    }

    pub(super) fn renew(
        &self,
        id: &str,
        refresh: &str,
    ) -> Result<super::login::Grant, CopilotError> {
        // Refresh tokens are single-use. Never repeat a POST on a redirect.
        let builder = Client::builder().redirect(reqwest::redirect::Policy::none());
        #[cfg(test)]
        let builder = builder.no_proxy();
        let response = builder
            .timeout(Duration::from_secs(15))
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| CopilotError::ConnectionFailed)?
            .post(&self.token_url)
            .header("Accept", "application/json")
            .form(&[
                ("client_id", id),
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
            ])
            .send()
            .map_err(|_| CopilotError::ConnectionFailed)?;
        match response.status() {
            StatusCode::OK => response.json().map_err(|_| CopilotError::InvalidResponse),
            StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                Err(CopilotError::InvalidToken)
            }
            status => Err(CopilotError::RequestFailed(status.as_u16())),
        }
    }

    pub(super) fn fetch_usage(&self, token: &str) -> Result<CopilotResponse, CopilotError> {
        let started = std::time::Instant::now();
        let response = self
            .client
            .get(&self.usage_url)
            .header("Authorization", format!("token {token}"))
            .header("Accept", "application/json")
            .header("Editor-Version", "vscode/1.96.2")
            .header("Editor-Plugin-Version", "copilot-chat/0.26.7")
            .header("User-Agent", "GitHubCopilotChat/0.26.7")
            .header("X-GitHub-Api-Version", "2025-04-01")
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "copilot usage request failed (transport)");
                CopilotError::ConnectionFailed
            })?;
        crate::app_debug!(
            "http",
            "copilot usage HTTP {} ({}ms)",
            response.status().as_u16(),
            started.elapsed().as_millis()
        );
        response_body(response)
    }

    pub(super) fn fetch_orgs(
        &self,
        token: &str,
        timeout: Duration,
    ) -> Result<CopilotResponse, CopilotError> {
        self.fetch_api_endpoint(&self.orgs_url, token, "organization list", timeout)
    }

    pub(super) fn fetch_org_usage(
        &self,
        org: &str,
        token: &str,
        timeout: Duration,
    ) -> Result<CopilotResponse, CopilotError> {
        let mut url = Url::parse(&self.api_base_url).map_err(|_| CopilotError::InvalidResponse)?;
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| CopilotError::InvalidResponse)?;
            segments
                .pop_if_empty()
                .push("orgs")
                .push(org)
                .push("settings")
                .push("billing")
                .push("usage")
                .push("summary");
        }
        self.fetch_api_endpoint(url.as_str(), token, "organization billing", timeout)
    }

    // Only the explicit organization connection supplies a billing token.
    // Never use it for personal usage or discovery of other organizations.
    pub(super) fn organization_request(
        &self,
        login: &str,
        token: &str,
        report: bool,
        waits: &crate::providers::rate_limit::RateLimits,
    ) -> Result<CopilotResponse, CopilotError> {
        use chrono::Datelike;
        let mut url = Url::parse(&self.api_base_url).map_err(|_| CopilotError::InvalidResponse)?;
        let mut path = url
            .path_segments_mut()
            .map_err(|_| CopilotError::InvalidResponse)?;
        path.pop_if_empty()
            .push(if report { "organizations" } else { "orgs" })
            .push(login);
        if report {
            path.extend(["settings", "billing", "ai_credit", "usage"]);
        }
        drop(path);
        if report {
            let now = chrono::Utc::now();
            url.query_pairs_mut()
                .append_pair("year", &now.year().to_string())
                .append_pair("month", &now.month().to_string());
        }
        let response = waits.send_for_key(token, "github-billing", || {
            self.client
                .get(url)
                .bearer_auth(token)
                .header("Accept", "application/vnd.github+json")
                .header(
                    "User-Agent",
                    concat!("OpenQuota/", env!("CARGO_PKG_VERSION")),
                )
                .header("X-GitHub-Api-Version", "2026-03-10")
                .send()
                .map_err(|_| CopilotError::ConnectionFailed)
        })?;
        response_body(response)
    }

    pub(super) fn fetch_user(&self, token: &str) -> Result<CopilotResponse, CopilotError> {
        let url = Url::parse(&self.api_base_url)
            .and_then(|url| url.join("user"))
            .map_err(|_| CopilotError::InvalidResponse)?;
        self.fetch_api_endpoint(url.as_str(), token, "account", Duration::from_secs(10))
    }

    fn fetch_api_endpoint(
        &self,
        url: &str,
        token: &str,
        endpoint: &str,
        timeout: Duration,
    ) -> Result<CopilotResponse, CopilotError> {
        let started = std::time::Instant::now();
        let response = self
            .client
            .get(url)
            .header("Authorization", format!("token {token}"))
            .header("Accept", "application/vnd.github+json")
            .header(
                "User-Agent",
                concat!("OpenQuota/", env!("CARGO_PKG_VERSION")),
            )
            .header("X-GitHub-Api-Version", "2022-11-28")
            .timeout(timeout)
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "copilot {endpoint} request failed (transport)");
                CopilotError::ConnectionFailed
            })?;
        crate::app_debug!(
            "http",
            "copilot {endpoint} HTTP {} ({}ms)",
            response.status().as_u16(),
            started.elapsed().as_millis()
        );
        response_body(response)
    }

    #[cfg(test)]
    pub(super) fn for_test(
        usage_url: &str,
        orgs_url: &str,
        api_base_url: &str,
        timeout: Duration,
    ) -> Self {
        Self::with_endpoints(
            usage_url,
            orgs_url,
            api_base_url,
            format!("{api_base_url}login/oauth/access_token"),
            timeout,
        )
        .unwrap()
    }
}

fn response_body(response: reqwest::blocking::Response) -> Result<CopilotResponse, CopilotError> {
    let status = response.status();
    let text = response.text().map_err(|_| CopilotError::InvalidResponse)?;
    let body = serde_json::from_str(&text).unwrap_or(Value::Null);
    Ok(CopilotResponse { status, body })
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::mpsc,
        thread,
        time::Duration,
    };

    use super::CopilotClient;
    use crate::providers::{copilot::CopilotError, test_http};

    #[test]
    fn enterprise_credentials_use_only_the_matching_github_cloud_tenant() {
        let client = CopilotClient::for_host("example-2.ghe.com").unwrap();
        assert_eq!(client.api_base_url, "https://api.example-2.ghe.com/");
        assert_eq!(
            client.token_url,
            "https://example-2.ghe.com/login/oauth/access_token"
        );
        assert_eq!(
            CopilotClient::new().unwrap().token_url,
            "https://github.com/login/oauth/access_token"
        );
        assert_eq!(
            client.usage_url,
            "https://api.example-2.ghe.com/copilot_internal/user"
        );
        assert_eq!(
            client.orgs_url,
            "https://api.example-2.ghe.com/user/orgs?per_page=100"
        );
        for host in [
            "github.com.evil.test",
            "ghe.com",
            ".ghe.com",
            "one.two.ghe.com",
            "-org.ghe.com",
            "me:pwd@org.ghe.com",
            "org.ghe.com:443",
            "other.test/path.ghe.com",
            "127.0.0.1",
        ] {
            assert!(CopilotClient::for_host(host).is_err());
        }
    }

    fn capture_once(body: &str) -> (String, mpsc::Receiver<String>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let body = body.to_owned();
        let (sender, receiver) = mpsc::channel();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut request = Vec::new();
            loop {
                let mut chunk = [0_u8; 1024];
                let count = stream.read(&mut chunk).unwrap_or(0);
                if count == 0 {
                    break;
                }
                request.extend_from_slice(&chunk[..count]);
                if let Some(end) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    let length = String::from_utf8_lossy(&request[..end])
                        .lines()
                        .filter_map(|line| line.split_once(':'))
                        .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
                        .map_or(0, |(_, value)| value.trim().parse::<usize>().unwrap());
                    if request.len() >= end + 4 + length {
                        break;
                    }
                }
            }
            let _ = sender.send(String::from_utf8_lossy(&request).into_owned());
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        (format!("http://{address}"), receiver, handle)
    }

    #[test]
    fn refresh_uses_the_device_form_without_a_secret_and_never_follows_redirects() {
        let (url, request, handle) =
            capture_once(r#"{"access_token":"fresh","refresh_token":"next","expires_in":28800}"#);
        let client =
            CopilotClient::for_test(&url, &url, &format!("{url}/"), Duration::from_secs(1));
        let grant = client.renew("test-app", "private+value").unwrap();
        assert_eq!(grant.access_token.as_deref(), Some("fresh"));
        let request = request.recv_timeout(Duration::from_secs(2)).unwrap();
        handle.join().unwrap();
        let (head, form) = request.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /login/oauth/access_token HTTP/"));
        assert!(!head.to_ascii_lowercase().contains("authorization:"));
        assert!(!head.contains("private"));
        assert_eq!(
            form,
            "client_id=test-app&grant_type=refresh_token&refresh_token=private%2Bvalue"
        );
        let url = test_http::serve_once(307, &[("Location", "http://127.0.0.1:1/")], "");
        let client =
            CopilotClient::for_test(&url, &url, &format!("{url}/"), Duration::from_secs(1));
        assert!(matches!(
            client.renew("test-app", "private"),
            Err(CopilotError::RequestFailed(307))
        ));
    }

    #[test]
    fn usage_request_matches_the_copilot_client_contract_without_logging_secrets() {
        let (url, request, handle) = capture_once("{}");
        let base = format!("{url}/");
        let client = CopilotClient::for_test(&url, &url, &base, Duration::from_secs(1));

        client.fetch_usage("secret-token").unwrap();

        let request = request.recv_timeout(Duration::from_secs(1)).unwrap();
        let lower = request.to_ascii_lowercase();
        assert!(lower.contains("authorization: token secret-token"));
        assert!(lower.contains("editor-version: vscode/1.96.2"));
        assert!(lower.contains("editor-plugin-version: copilot-chat/0.26.7"));
        assert!(lower.contains("x-github-api-version: 2025-04-01"));
        handle.join().unwrap();
    }

    #[test]
    fn organization_slug_is_encoded_as_one_url_path_segment() {
        let (url, request, handle) = capture_once("{}");
        let base = format!("{url}/");
        let client = CopilotClient::for_test(&url, &url, &base, Duration::from_secs(1));

        client
            .fetch_org_usage("team/name", "secret-token", Duration::from_secs(1))
            .unwrap();

        let request = request.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(
            request.starts_with("GET /orgs/team%2Fname/settings/billing/usage/summary HTTP/1.1")
        );
        handle.join().unwrap();
    }

    #[test]
    fn transport_and_timeout_failures_are_safe_and_typed() {
        let client = CopilotClient::for_test(
            "http://127.0.0.1:1",
            "http://127.0.0.1:1",
            "http://127.0.0.1:1/",
            Duration::from_millis(100),
        );
        let error = client.fetch_usage("super-secret-token").unwrap_err();
        assert!(matches!(error, CopilotError::ConnectionFailed));
        assert!(!error.to_string().contains("super-secret-token"));

        let delayed =
            test_http::serve_once_after(test_http::TIMEOUT_TEST_RESPONSE_DELAY, 200, &[], "{}");
        let client = CopilotClient::for_test(
            &delayed,
            &delayed,
            &format!("{delayed}/"),
            test_http::TIMEOUT_TEST_CLIENT_LIMIT,
        );
        let error = client.fetch_usage("another-secret-token").unwrap_err();
        assert!(matches!(error, CopilotError::ConnectionFailed));
        assert!(!error.to_string().contains("another-secret-token"));
    }
}
