mod client;
mod mapper;

use std::sync::Arc;

use chrono::Utc;
use reqwest::StatusCode;
use thiserror::Error;

use crate::models::{
    ApiKeyStatus, MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind,
    ProviderLink, ProviderSnapshot, UsagePeriodSelection,
};

use self::{
    client::{AbliteratorClient, EndpointResponse},
    mapper::{map_activity, map_key, object},
};

use super::{api_key::ApiKeyStore, ProviderError, UsageProvider};

const KEY_URL: &str = "https://abliterator.ai/api/v1/key";
const ACTIVITY_URL: &str = "https://abliterator.ai/api/v1/activity";
const ENVIRONMENT_NAMES: &[&str] = &["ABLITERATOR_API_KEY", "ABLITERATOR_KEY"];
const CONFIG_PATHS: &[&str] = &["~/.config/openquota/abliterator.json"];

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "abliterator".into(),
        display_name: "Abliterator".into(),
        short_name: "Ab".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![
            ProviderLink::new("Usage", "https://abliterator.ai/account"),
            ProviderLink::new("Docs", "https://abliterator.ai/docs/usage-and-billing"),
        ],
        metrics: vec![
            MetricDefinition::value(
                "abliterator.balance",
                "Balance",
                "balance",
                true,
                MetricSection::AlwaysVisible,
                true,
                "B",
                None,
            ),
            MetricDefinition::value(
                "abliterator.creditRemaining",
                "Credit Left",
                "creditRemaining",
                true,
                MetricSection::AlwaysVisible,
                true,
                "C",
                None,
            ),
            MetricDefinition::value(
                "abliterator.planCredit",
                "Plan Credit",
                "planCredit",
                true,
                MetricSection::OnDemand,
                false,
                "P",
                None,
            ),
            MetricDefinition::value(
                "abliterator.usage",
                "Key Spend",
                "usage",
                true,
                MetricSection::OnDemand,
                false,
                "U",
                None,
            ),
            MetricDefinition::usage(
                "abliterator.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "abliterator.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
            MetricDefinition::usage(
                "abliterator.lastYear",
                "Last Year",
                UsagePeriodSelection::LastYear,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::quota(
                "abliterator.keyLimit",
                "Key Limit",
                "keyLimit",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "K",
            ),
        ],
    }
}

#[derive(Debug, Clone, Error)]
pub(super) enum AbliteratorError {
    #[error("Add an Abliterator API key in Customize or set ABLITERATOR_API_KEY.")]
    MissingKey,
    #[error("The Abliterator API key is invalid. Check it at abliterator.ai/account.")]
    InvalidKey,
    #[error("Could not reach Abliterator. Check your internet connection.")]
    ConnectionFailed,
    #[error("Abliterator returned an invalid response.")]
    InvalidResponse,
    #[error("Abliterator request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("The Abliterator API key could not be read or updated.")]
    CredentialStorage,
}

impl From<AbliteratorError> for ProviderError {
    fn from(error: AbliteratorError) -> Self {
        let kind = match error {
            AbliteratorError::MissingKey | AbliteratorError::InvalidKey => {
                ProviderErrorKind::Authentication
            }
            AbliteratorError::ConnectionFailed => ProviderErrorKind::Network,
            AbliteratorError::RequestFailed(429) => ProviderErrorKind::RateLimited,
            AbliteratorError::RequestFailed(401 | 403) => ProviderErrorKind::Authentication,
            AbliteratorError::RequestFailed(_) | AbliteratorError::InvalidResponse => {
                ProviderErrorKind::InvalidResponse
            }
            AbliteratorError::CredentialStorage => ProviderErrorKind::CredentialStorage,
        };
        ProviderError::new(kind, error.to_string())
    }
}

pub struct AbliteratorProvider {
    auth: ApiKeyStore,
    client: Arc<AbliteratorClient>,
}

impl AbliteratorProvider {
    pub fn new() -> Result<Self, ProviderError> {
        Ok(Self {
            auth: ApiKeyStore::new_with_sources("abliterator", ENVIRONMENT_NAMES, CONFIG_PATHS),
            client: Arc::new(
                AbliteratorClient::new(KEY_URL, ACTIVITY_URL, std::time::Duration::from_secs(15))
                    .map_err(ProviderError::from)?,
            ),
        })
    }

    #[cfg(test)]
    fn with_dependencies(auth: ApiKeyStore, client: AbliteratorClient) -> Self {
        Self {
            auth,
            client: Arc::new(client),
        }
    }

    fn refresh_snapshot(&self, api_key: &str) -> Result<ProviderSnapshot, ProviderError> {
        let key_response = self.client.fetch_key(api_key)?;
        let key_body = if matches!(
            key_response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(AbliteratorError::InvalidKey.into());
        } else if !key_response.status.is_success() {
            return Err(AbliteratorError::RequestFailed(key_response.status.as_u16()).into());
        } else {
            let Some(data) = object(&key_response.body) else {
                return Err(AbliteratorError::InvalidResponse.into());
            };
            map_key(data)
        };
        let usage = self
            .client
            .fetch_activity(api_key)
            .ok()
            .filter(|response: &EndpointResponse| response.status.is_success())
            .map(|response| map_activity(&response.body, Utc::now()))
            .unwrap_or_default();
        Ok(ProviderSnapshot {
            provider_id: "abliterator".into(),
            plan: key_body.plan,
            quotas: key_body.quotas,
            value_metrics: key_body.values,
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage,
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        })
    }
}

impl UsageProvider for AbliteratorProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        self.auth.load().is_ok_and(|key| key.is_some())
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        let api_key = self
            .auth
            .load()
            .map_err(|_| ProviderError::from(AbliteratorError::CredentialStorage))?
            .ok_or_else(|| ProviderError::from(AbliteratorError::MissingKey))?;
        self.refresh_snapshot(api_key.as_str())
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        Some(
            self.auth
                .status()
                .map_err(|_| ProviderError::from(AbliteratorError::CredentialStorage)),
        )
    }

    fn supports_api_key_configuration(&self) -> bool {
        true
    }

    fn save_api_key(&self, value: &str) -> Result<(), ProviderError> {
        self.auth
            .save(value)
            .map_err(|_| ProviderError::from(AbliteratorError::CredentialStorage))
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        self.auth
            .delete()
            .map_err(|_| ProviderError::from(AbliteratorError::CredentialStorage))
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    use crate::{
        models::{ApiKeyStatus, ProviderErrorKind},
        providers::{
            api_key::{ApiKeyStore, EnvironmentReader, SecretBackend, SecretBytes},
            test_http, UsageProvider,
        },
    };

    use super::{client::AbliteratorClient, definition, AbliteratorProvider};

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
                .insert(account.into(), value.to_vec());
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
    fn auth(key: Option<&str>) -> ApiKeyStore {
        ApiKeyStore::with_backends(
            "abliterator",
            "ABLITERATOR_API_KEY",
            Arc::new(MemorySecrets::default()),
            Arc::new(Environment(
                key.map(|value| [("ABLITERATOR_API_KEY".to_owned(), value.to_owned())].into())
                    .unwrap_or_default(),
            )),
        )
    }

    fn provider(
        key: Option<&str>,
        key_status: u16,
        key_body: &str,
        activity_status: u16,
        activity_body: &str,
    ) -> AbliteratorProvider {
        let key_url = test_http::serve_once(key_status, &[], key_body);
        let activity_url = test_http::serve_once(activity_status, &[], activity_body);
        AbliteratorProvider::with_dependencies(
            auth(key),
            AbliteratorClient::new(&key_url, &activity_url, std::time::Duration::from_secs(1))
                .unwrap(),
        )
    }

    #[test]
    fn maps_key_and_activity_endpoints() {
        let activity_body = format!(
            r#"{{"data":[{{"created_at":"{}","prompt_tokens":100,"completion_tokens":50,"cost":0.01,"model":"deepseek"}}]}}"#,
            chrono::Utc::now().to_rfc3339()
        );
        let snapshot = provider(
            Some("secret"),
            200,
            r#"{"data":{"plan":"pro","balance":5,"credit_remaining":44,"pass_credit":30,"usage":1.5,"limit":10}}"#,
            200,
            &activity_body,
        )
        .refresh()
        .unwrap();
        assert_eq!(snapshot.plan.as_deref(), Some("Pro"));
        assert_eq!(snapshot.value_metrics.len(), 4);
        assert!(snapshot.usage.today.is_some());
    }

    #[test]
    fn missing_and_invalid_keys_are_authentication_errors() {
        let missing = provider(None, 200, "{}", 200, "{}").refresh().unwrap_err();
        assert_eq!(missing.kind(), ProviderErrorKind::Authentication);
        assert!(missing.to_string().contains("Add an Abliterator API key"));
        let invalid = provider(Some("bad"), 401, "{}", 401, "{}")
            .refresh()
            .unwrap_err();
        assert!(invalid.to_string().contains("invalid"));
    }

    #[test]
    fn api_key_capability_delegates_without_exposing_secret() {
        let provider = provider(
            Some("environment"),
            200,
            r#"{"data":{}}"#,
            200,
            r#"{"data":[]}"#,
        );
        assert_eq!(
            provider.api_key_status().unwrap().unwrap(),
            ApiKeyStatus::FromEnvironment
        );
        provider.save_api_key("saved").unwrap();
        assert_eq!(
            provider.api_key_status().unwrap().unwrap(),
            ApiKeyStatus::OverrideActive
        );
        provider.delete_api_key().unwrap();
        assert_eq!(definition().id, "abliterator");
    }
}
