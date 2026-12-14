mod auth;
mod client;
mod mapper;

use std::sync::Arc;

use chrono::Utc;
use reqwest::StatusCode;
use thiserror::Error;

use crate::models::{
    ApiKeyStatus, MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind,
    ProviderLink, ProviderSnapshot, UsageHistory,
};

use self::{
    auth::MiniMaxAuthStore,
    client::{EndpointResponse, MiniMaxClient},
    mapper::map_usage,
};

use super::{ProviderError, UsageProvider};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "minimax".into(),
        display_name: "MiniMax".into(),
        short_name: "M".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![
            ProviderLink::new("Dashboard", "https://platform.minimax.io/console/usage"),
            ProviderLink::new("API Keys", "https://platform.minimax.io/console/plan"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "minimax.session",
                "Session",
                "session",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "S",
            ),
            MetricDefinition::quota(
                "minimax.weekly",
                "Weekly",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "W",
            ),
        ],
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(super) enum MiniMaxError {
    #[error("Add a MiniMax API key in Customize or set MINIMAX_API_KEY.")]
    MissingKey,
    #[error("The MiniMax API key is invalid. Check it at minimax.io.")]
    InvalidKey,
    #[error("Could not reach MiniMax. Check your internet connection.")]
    ConnectionFailed,
    #[error("MiniMax usage data is temporarily unavailable.")]
    InvalidResponse,
    #[error("MiniMax request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("Use an M Plan subscription key from the MiniMax global console.")]
    AccessDenied,
    #[error("MiniMax rate limit reached. Try again later.")]
    RateLimited,
    #[error("No active MiniMax subscription. Check your plan at minimax.io.")]
    NoTokenPlan,
    #[error("The MiniMax API key could not be read or updated.")]
    CredentialStorage,
}

impl From<MiniMaxError> for ProviderError {
    fn from(error: MiniMaxError) -> Self {
        let kind = match error {
            MiniMaxError::MissingKey | MiniMaxError::InvalidKey => {
                ProviderErrorKind::Authentication
            }
            MiniMaxError::ConnectionFailed | MiniMaxError::RequestFailed(500..=599) => {
                ProviderErrorKind::Network
            }
            MiniMaxError::RateLimited => ProviderErrorKind::RateLimited,
            MiniMaxError::AccessDenied | MiniMaxError::NoTokenPlan => ProviderErrorKind::Permission,
            MiniMaxError::RequestFailed(_) | MiniMaxError::InvalidResponse => {
                ProviderErrorKind::InvalidResponse
            }
            MiniMaxError::CredentialStorage => ProviderErrorKind::CredentialStorage,
        };
        ProviderError::new(kind, error.to_string())
    }
}

pub struct MiniMaxProvider {
    auth: MiniMaxAuthStore,
    client: Arc<MiniMaxClient>,
}

impl MiniMaxProvider {
    pub fn new() -> Result<Self, ProviderError> {
        Ok(Self {
            auth: MiniMaxAuthStore::new(),
            client: Arc::new(MiniMaxClient::new().map_err(ProviderError::from)?),
        })
    }

    #[cfg(test)]
    fn with_dependencies(auth: MiniMaxAuthStore, client: MiniMaxClient) -> Self {
        Self {
            auth,
            client: Arc::new(client),
        }
    }

    fn refresh_snapshot(&self, api_key: &str) -> Result<ProviderSnapshot, ProviderError> {
        let response = required_response(self.client.fetch(api_key))?;
        let quotas = map_usage(&response.body)?;
        Ok(ProviderSnapshot {
            provider_id: "minimax".into(),
            // The general quota pool is shared by several tiers and does not identify the plan.
            plan: None,
            quotas,
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        })
    }
}

impl UsageProvider for MiniMaxProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        self.auth.has_local_credentials()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        let api_key = self
            .auth
            .load()
            .map_err(ProviderError::from)?
            .ok_or_else(|| ProviderError::from(MiniMaxError::MissingKey))?;
        self.refresh_snapshot(api_key.as_str())
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        Some(self.auth.status().map_err(ProviderError::from))
    }

    fn supports_api_key_configuration(&self) -> bool {
        true
    }

    fn save_api_key(&self, value: &str) -> Result<(), ProviderError> {
        self.auth.save(value).map_err(ProviderError::from)
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        self.auth.delete().map_err(ProviderError::from)
    }
}

fn required_response(
    response: Result<EndpointResponse, MiniMaxError>,
) -> Result<EndpointResponse, MiniMaxError> {
    let response = response?;
    match response.status {
        StatusCode::UNAUTHORIZED => Err(MiniMaxError::InvalidKey),
        StatusCode::FORBIDDEN => Err(MiniMaxError::AccessDenied),
        StatusCode::TOO_MANY_REQUESTS => Err(MiniMaxError::RateLimited),
        status if status.is_success() => Ok(response),
        status => Err(MiniMaxError::RequestFailed(status.as_u16())),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use crate::{
        models::ProviderErrorKind,
        providers::{api_key::*, test_http, UsageProvider},
    };

    use super::{auth::MiniMaxAuthStore, client::MiniMaxClient, definition, MiniMaxProvider};

    #[derive(Default)]
    struct MemorySecrets(Mutex<HashMap<String, Vec<u8>>>);

    impl SecretBackend for MemorySecrets {
        fn read(&self, account: &str) -> Result<Option<SecretBytes>, String> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(account)
                .cloned()
                .map(SecretBytes::new))
        }
        fn write(&self, account: &str, value: &[u8]) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_owned(), value.to_vec());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    struct Environment(HashMap<String, String>);
    impl EnvironmentReader for Environment {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    fn auth(key: Option<&str>) -> MiniMaxAuthStore {
        MiniMaxAuthStore::with_store(ApiKeyStore::with_backends(
            "minimax",
            "MINIMAX_API_KEY",
            Arc::new(MemorySecrets::default()),
            Arc::new(Environment(
                key.map(|value| HashMap::from([("MINIMAX_API_KEY".into(), value.into())]))
                    .unwrap_or_default(),
            )),
        ))
    }

    const REMAINS_BODY: &str = r#"{"model_remains":[{
        "model_name":"general",
        "current_interval_used_percent":"8%","current_interval_total_percent":"100%",
        "current_interval_status":1,"end_time":1796731215319,
        "current_weekly_used_percent":"19%","current_weekly_total_percent":"100%",
        "current_weekly_status":1,"weekly_end_time":1797274352477}],
        "base_resp":{"status_code":0,"status_msg":"success"}}"#;

    #[test]
    fn refresh_maps_weekly_and_interval() {
        let url = test_http::serve_once(200, &[], REMAINS_BODY);
        let provider = MiniMaxProvider::with_dependencies(
            auth(Some("secret")),
            MiniMaxClient::for_test(&url, Duration::from_secs(1)),
        );

        let snapshot = provider.refresh().unwrap();
        assert_eq!(snapshot.provider_id, "minimax");
        assert_eq!(snapshot.plan, None);
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session", "weekly"]
        );
        assert_eq!(snapshot.quotas[0].used_percent, 8.0);
        assert_eq!(snapshot.quotas[1].used_percent, 19.0);
        assert_eq!(
            snapshot.quotas[1].resets_at.unwrap().timestamp_millis(),
            1797274352477
        );
    }

    #[test]
    fn missing_invalid_and_rate_limited_keys_are_distinct() {
        let missing = MiniMaxProvider::with_dependencies(
            auth(None),
            MiniMaxClient::for_test(
                &test_http::serve_once(200, &[], REMAINS_BODY),
                Duration::from_secs(1),
            ),
        )
        .refresh()
        .unwrap_err();
        assert_eq!(missing.kind(), ProviderErrorKind::Authentication);

        for (status, expected) in [
            (401, ProviderErrorKind::Authentication),
            (403, ProviderErrorKind::Permission),
            (429, ProviderErrorKind::RateLimited),
            (503, ProviderErrorKind::Network),
        ] {
            let invalid = MiniMaxProvider::with_dependencies(
                auth(Some("bad-key")),
                MiniMaxClient::for_test(
                    &test_http::serve_once(status, &[], "{}"),
                    Duration::from_secs(1),
                ),
            )
            .refresh()
            .unwrap_err();
            assert_eq!(invalid.kind(), expected);
            assert!(!invalid.to_string().contains("bad-key"));
        }
    }

    #[test]
    fn http_success_can_contain_a_plan_api_error() {
        for (code, expected) in [
            (1016, ProviderErrorKind::Authentication),
            (1004, ProviderErrorKind::Authentication),
            (1003, ProviderErrorKind::Permission),
            (2057, ProviderErrorKind::Permission),
            (1002, ProviderErrorKind::RateLimited),
            (2062, ProviderErrorKind::RateLimited),
            (9999, ProviderErrorKind::InvalidResponse),
        ] {
            let body =
                serde_json::json!({"base_resp":{"status_code":code,"status_msg":"private detail"}});
            let url = test_http::serve_once(200, &[], &body.to_string());
            let provider = MiniMaxProvider::with_dependencies(
                auth(Some("secret")),
                MiniMaxClient::for_test(&url, Duration::from_secs(1)),
            );
            let error = provider.refresh().unwrap_err();
            assert_eq!(error.kind(), expected, "code {code}");
            assert!(!error.to_string().contains("private detail"));
        }
    }

    #[test]
    fn definition_exposes_expected_identity_and_metrics() {
        let definition = definition();
        assert_eq!(definition.id, "minimax");
        assert_eq!(definition.display_name, "MiniMax");
        assert_eq!(
            definition
                .links
                .iter()
                .map(|link| link.label.as_str())
                .collect::<Vec<_>>(),
            ["Dashboard", "API Keys"]
        );
    }
}
