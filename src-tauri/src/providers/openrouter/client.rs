use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::OpenRouterError;
use crate::providers::rate_limit::RateLimits;

const CREDITS_URL: &str = "https://openrouter.ai/api/v1/credits";
const KEY_URL: &str = "https://openrouter.ai/api/v1/key";
const KEYS_URL: &str = "https://openrouter.ai/api/v1/keys";

#[derive(Debug)]
pub struct EndpointResponse {
    pub status: StatusCode,
    pub body: Value,
}

pub struct OpenRouterClient {
    client: Client,
    limits: RateLimits,
    credits_url: String,
    key_url: String,
    keys_url: String,
}

impl OpenRouterClient {
    pub fn new() -> Result<Self, OpenRouterError> {
        Self::with_endpoints(CREDITS_URL, KEY_URL, KEYS_URL, Duration::from_secs(15))
    }

    fn with_endpoints(
        credits_url: &str,
        key_url: &str,
        keys_url: &str,
        timeout: Duration,
    ) -> Result<Self, OpenRouterError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| OpenRouterError::ConnectionFailed)?;
        Ok(Self {
            client,
            limits: RateLimits::default(),
            credits_url: credits_url.to_owned(),
            key_url: key_url.to_owned(),
            keys_url: keys_url.to_owned(),
        })
    }

    pub fn fetch_credits(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.fetch(&self.credits_url, api_key, "credits")
    }

    pub fn fetch_key(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.fetch(&self.key_url, api_key, "key")
    }

    pub fn workspace_page(&self, api_key: &str, offset: usize) -> Result<Value, OpenRouterError> {
        // The management key selects the workspace. Inactive keys can still have spend.
        let url = format!(
            "{}?include_disabled=true&include_expired=true&offset={offset}",
            self.keys_url
        );
        let response = self.fetch(&url, api_key, "keys")?;
        match response.status {
            StatusCode::OK => Ok(response.body),
            StatusCode::FORBIDDEN => Err(OpenRouterError::WorkspaceDenied),
            status => Err(OpenRouterError::RequestFailed(status.as_u16())),
        }
    }

    fn fetch(
        &self,
        url: &str,
        api_key: &str,
        endpoint: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        let started = std::time::Instant::now();
        let response = self.limits.send_for_key(api_key, endpoint, || {
            self.client
                .get(url)
                .bearer_auth(api_key)
                .header("Accept", "application/json")
                .send()
                .map_err(|_| {
                    crate::app_warn!("http", "openrouter {endpoint} request failed (transport)");
                    OpenRouterError::ConnectionFailed
                })
        })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "openrouter {endpoint} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let text = response
            .text()
            .map_err(|_| OpenRouterError::InvalidResponse)?;
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(EndpointResponse { status, body })
    }
}

#[cfg(test)]
impl OpenRouterClient {
    pub fn for_test(credits_url: &str, key_url: &str, timeout: Duration) -> Self {
        Self::with_endpoints(credits_url, key_url, "", timeout).unwrap()
    }

    pub fn for_workspace_test(credits: &str, key: &str, keys: &str) -> Self {
        Self::with_endpoints(credits, key, keys, Duration::from_secs(2)).unwrap()
    }
}
