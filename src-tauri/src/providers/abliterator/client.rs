use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::AbliteratorError;

#[derive(Debug)]
pub struct EndpointResponse {
    pub status: StatusCode,
    pub body: Value,
}

pub struct AbliteratorClient {
    client: Client,
    key_url: String,
    activity_url: String,
}

impl AbliteratorClient {
    pub fn new(
        key_url: &str,
        activity_url: &str,
        timeout: Duration,
    ) -> Result<Self, AbliteratorError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| AbliteratorError::ConnectionFailed)?;
        Ok(Self {
            client,
            key_url: key_url.to_owned(),
            activity_url: activity_url.to_owned(),
        })
    }

    pub fn fetch_key(&self, api_key: &str) -> Result<EndpointResponse, AbliteratorError> {
        self.fetch(&self.key_url, api_key, "key")
    }

    pub fn fetch_activity(&self, api_key: &str) -> Result<EndpointResponse, AbliteratorError> {
        self.fetch(&self.activity_url, api_key, "activity")
    }

    fn fetch(
        &self,
        url: &str,
        api_key: &str,
        endpoint: &str,
    ) -> Result<EndpointResponse, AbliteratorError> {
        let started = std::time::Instant::now();
        let response = self
            .client
            .get(url)
            .bearer_auth(api_key)
            .header("Accept", "application/json")
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "abliterator {endpoint} request failed (transport)");
                AbliteratorError::ConnectionFailed
            })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "abliterator {endpoint} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let text = response
            .text()
            .map_err(|_| AbliteratorError::InvalidResponse)?;
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(EndpointResponse { status, body })
    }
}
