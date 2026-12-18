use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::{json, Value};

use super::GeminiError;

#[derive(Debug)]
pub struct GeminiResponse {
    pub status: StatusCode,
    pub body: Value,
}

pub struct GeminiClient {
    client: Client,
    load_code_assist_url: String,
    retrieve_quota_url: String,
}

impl GeminiClient {
    pub fn new(
        load_code_assist_url: &str,
        retrieve_quota_url: &str,
        timeout: Duration,
    ) -> Result<Self, GeminiError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| GeminiError::ConnectionFailed)?;
        Ok(Self {
            client,
            load_code_assist_url: load_code_assist_url.to_owned(),
            retrieve_quota_url: retrieve_quota_url.to_owned(),
        })
    }

    #[cfg(test)]
    pub fn for_test(
        load_code_assist_url: &str,
        retrieve_quota_url: &str,
        timeout: Duration,
    ) -> Self {
        Self::new(load_code_assist_url, retrieve_quota_url, timeout).unwrap()
    }

    pub fn load_code_assist(&self, token: &str) -> Result<GeminiResponse, GeminiError> {
        self.post(
            &self.load_code_assist_url,
            token,
            json!({
                "metadata": {
                    "pluginType": "GEMINI_CLI",
                    "ideType": "IDE_UNSPECIFIED",
                    "platform": "PLATFORM_UNSPECIFIED"
                }
            }),
            "loadCodeAssist",
        )
    }

    pub fn retrieve_quota(
        &self,
        token: &str,
        project: Option<&str>,
    ) -> Result<GeminiResponse, GeminiError> {
        let body = match project {
            Some(project) => json!({ "project": project }),
            None => json!({}),
        };
        self.post(&self.retrieve_quota_url, token, body, "retrieveUserQuota")
    }

    fn post(
        &self,
        url: &str,
        token: &str,
        body: Value,
        endpoint: &str,
    ) -> Result<GeminiResponse, GeminiError> {
        let started = std::time::Instant::now();
        let response = self
            .client
            .post(url)
            .bearer_auth(token)
            .header("Accept", "application/json")
            .json(&body)
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "gemini {endpoint} request failed (transport)");
                GeminiError::ConnectionFailed
            })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "gemini {endpoint} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let text = response.text().map_err(|_| GeminiError::InvalidResponse)?;
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(GeminiResponse { status, body })
    }
}
