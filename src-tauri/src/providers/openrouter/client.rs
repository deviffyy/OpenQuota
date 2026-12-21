use std::{collections::HashMap, sync::Mutex, time::Duration};

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::models::ValueMetric;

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

struct History {
    checked: DateTime<Utc>,
    totals: Vec<ValueMetric>,
}

pub struct OpenRouterClient {
    client: Client,
    limits: RateLimits,
    credits_url: String,
    key_url: String,
    keys_url: String,
    activity_url: String,
    history: Mutex<HashMap<(String, Uuid), History>>,
}

impl OpenRouterClient {
    pub fn new() -> Result<Self, OpenRouterError> {
        Self::with_endpoints(
            CREDITS_URL,
            KEY_URL,
            KEYS_URL,
            "https://openrouter.ai/api/v1/activity",
            Duration::from_secs(15),
        )
    }

    fn with_endpoints(
        credits_url: &str,
        key_url: &str,
        keys_url: &str,
        activity_url: &str,
        timeout: Duration,
    ) -> Result<Self, OpenRouterError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| OpenRouterError::ConnectionFailed)?;
        Ok(Self {
            client,
            limits: RateLimits::default(),
            credits_url: credits_url.to_owned(),
            key_url: key_url.to_owned(),
            keys_url: keys_url.to_owned(),
            activity_url: activity_url.to_owned(),
            history: Mutex::default(),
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

    // Organization keys otherwise return activity across ALL workspaces.
    // Cache only the two totals for this credential, workspace and UTC day.
    pub fn history(&self, api_key: &str, workspace: Uuid, now: DateTime<Utc>) -> Vec<ValueMetric> {
        let key = (
            crate::providers::api_key::fingerprint("openrouter", api_key),
            workspace,
        );
        if let Ok(mut cache) = self.history.lock() {
            cache.retain(|_, entry| {
                entry.checked.date_naive() == now.date_naive()
                    && (0..3600).contains(&(now - entry.checked).num_seconds())
            });
            if let Some(entry) = cache.get(&key) {
                return entry.totals.clone();
            }
        }

        let url = format!(
            "{}?workspace_id={workspace}&group_by=workspace",
            self.activity_url
        );
        let Ok(response) = self.fetch(&url, api_key, "activity") else {
            return Vec::new();
        };
        let totals = match response.status {
            StatusCode::OK => {
                let Some(totals) =
                    super::mapper::history(&response.body, workspace, now.date_naive())
                else {
                    return Vec::new();
                };
                totals
            }
            // Listing workspace keys and reading activity are separate permissions.
            StatusCode::FORBIDDEN => Vec::new(),
            _ => return Vec::new(),
        };
        if let Ok(mut cache) = self.history.lock() {
            cache.insert(
                key,
                History {
                    checked: now,
                    totals: totals.clone(),
                },
            );
        }
        totals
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
        Self::with_endpoints(credits_url, key_url, "", "", timeout).unwrap()
    }

    pub fn for_workspace_test(credits: &str, key: &str, keys: &str) -> Self {
        Self::with_endpoints(credits, key, keys, "", Duration::from_secs(2)).unwrap()
    }
}

#[cfg(test)]
mod tests {

    use super::*;
    use crate::providers::test_http;

    #[test]
    fn activity_cache_is_scoped_to_the_credential_workspace_and_day() {
        let workspace = Uuid::new_v4();
        let now: DateTime<Utc> = "2026-01-01T23:57:00Z".parse().unwrap();
        let body = serde_json::json!({"data":[{"workspace_id":workspace.to_string(),
            "date":"2025-12-31","usage":6,"model":"private-model"}]});
        let activity = test_http::serve_once(200, &[], &body.to_string());
        let mut client = OpenRouterClient::for_workspace_test("", "", "");
        client.activity_url = activity;
        let values = client.history("test-a", workspace, now);
        assert_eq!(values[0].values[0].number, 6.0);
        assert!(!serde_json::to_string(&values)
            .unwrap()
            .contains("private-model"));
        client.activity_url.clear();
        assert_eq!(client.history("test-a", workspace, now), values);
        assert!(client.history("test-b", workspace, now).is_empty());
        assert!(client.history("test-a", Uuid::new_v4(), now).is_empty());
        assert!(client
            .history("test-a", workspace, now + chrono::Duration::minutes(4))
            .is_empty());
    }
}
