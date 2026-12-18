use std::time::Duration;

use chrono::Utc;
use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;
use thiserror::Error;

use crate::models::{
    ApiKeyStatus, MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind,
    ProviderLink, ProviderSnapshot, StatusMetric, StatusTone, UsageHistory,
};

use super::{api_key::ApiKeyStore, ProviderError, UsageProvider};

const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";
const ENVIRONMENT_NAMES: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY"];
const CONFIG_PATHS: &[&str] = &[
    "~/.config/openquota/gemini.json",
    "~/.config/gemini/key.json",
];

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "geminiToken".into(),
        display_name: "Gemini API".into(),
        short_name: "GA".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![
            ProviderLink::new("API Keys", "https://aistudio.google.com/apikey"),
            ProviderLink::new("Usage", "https://aistudio.google.com/usage"),
        ],
        metrics: vec![MetricDefinition::status(
            "geminiToken.connection",
            "API Token",
            "connection",
            true,
            MetricSection::AlwaysVisible,
            true,
            "API",
        )],
    }
}

#[derive(Debug, Error)]
enum GeminiTokenError {
    #[error("Add a Gemini API key in Customize or set GEMINI_API_KEY.")]
    MissingKey,
    #[error("The Gemini API key is invalid. Create or check it at aistudio.google.com/apikey.")]
    InvalidKey,
    #[error("Could not reach the Gemini API. Check your internet connection.")]
    ConnectionFailed,
    #[error("Gemini API returned an invalid response.")]
    InvalidResponse,
    #[error("Gemini API request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("The Gemini API key could not be read or updated.")]
    CredentialStorage,
}

impl From<GeminiTokenError> for ProviderError {
    fn from(error: GeminiTokenError) -> Self {
        let kind = match error {
            GeminiTokenError::MissingKey | GeminiTokenError::InvalidKey => {
                ProviderErrorKind::Authentication
            }
            GeminiTokenError::ConnectionFailed => ProviderErrorKind::Network,
            GeminiTokenError::RequestFailed(429) => ProviderErrorKind::RateLimited,
            GeminiTokenError::RequestFailed(401 | 403) => ProviderErrorKind::Authentication,
            GeminiTokenError::RequestFailed(_) | GeminiTokenError::InvalidResponse => {
                ProviderErrorKind::InvalidResponse
            }
            GeminiTokenError::CredentialStorage => ProviderErrorKind::CredentialStorage,
        };
        ProviderError::new(kind, error.to_string())
    }
}

pub struct GeminiTokenProvider {
    auth: ApiKeyStore,
    client: Result<Client, GeminiTokenError>,
    models_url: String,
}

impl GeminiTokenProvider {
    pub fn new() -> Result<Self, ProviderError> {
        Ok(Self {
            auth: ApiKeyStore::new_with_sources("geminiToken", ENVIRONMENT_NAMES, CONFIG_PATHS),
            client: http_client(Duration::from_secs(15)),
            models_url: MODELS_URL.to_owned(),
        })
    }

    #[cfg(test)]
    fn with_dependencies(auth: ApiKeyStore, models_url: &str) -> Self {
        Self {
            auth,
            client: http_client(Duration::from_secs(1)),
            models_url: models_url.to_owned(),
        }
    }

    fn refresh_snapshot(&self, api_key: &str) -> Result<ProviderSnapshot, ProviderError> {
        let client = self
            .client
            .as_ref()
            .map_err(|error| ProviderError::new(ProviderErrorKind::Network, error.to_string()))?;
        let response = client
            .get(&self.models_url)
            .header("x-goog-api-key", api_key)
            .header("Accept", "application/json")
            .send()
            .map_err(|_| {
                crate::app_warn!("http", "gemini token models request failed (transport)");
                ProviderError::from(GeminiTokenError::ConnectionFailed)
            })?;
        let status = response.status();
        let text = response
            .text()
            .map_err(|_| ProviderError::from(GeminiTokenError::InvalidResponse))?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            return Err(GeminiTokenError::InvalidKey.into());
        }
        if !status.is_success() {
            return Err(GeminiTokenError::RequestFailed(status.as_u16()).into());
        }
        let models = body
            .get("models")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if models == 0 {
            return Err(GeminiTokenError::InvalidResponse.into());
        }
        Ok(ProviderSnapshot {
            provider_id: "geminiToken".into(),
            plan: Some("API token".into()),
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: vec![StatusMetric {
                id: "connection".into(),
                label: "API Token".into(),
                text: "Connected".into(),
                tone: StatusTone::Positive,
                subtitle: Some(format!(
                    "{models} Gemini model{} available with this token",
                    if models == 1 { "" } else { "s" }
                )),
            }],
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: vec![
                "Gemini API keys do not expose a live quota; spend history is tracked locally."
                    .into(),
            ],
            refreshed_at: Utc::now(),
        })
    }
}

fn http_client(timeout: Duration) -> Result<Client, GeminiTokenError> {
    Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(timeout)
        .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| GeminiTokenError::ConnectionFailed)
}

impl UsageProvider for GeminiTokenProvider {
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
            .map_err(|_| ProviderError::from(GeminiTokenError::CredentialStorage))?
            .ok_or_else(|| ProviderError::from(GeminiTokenError::MissingKey))?;
        self.refresh_snapshot(api_key.as_str())
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        Some(
            self.auth
                .status()
                .map_err(|_| ProviderError::from(GeminiTokenError::CredentialStorage)),
        )
    }

    fn supports_api_key_configuration(&self) -> bool {
        true
    }

    fn save_api_key(&self, value: &str) -> Result<(), ProviderError> {
        self.auth
            .save(value)
            .map_err(|_| ProviderError::from(GeminiTokenError::CredentialStorage))
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        self.auth
            .delete()
            .map_err(|_| ProviderError::from(GeminiTokenError::CredentialStorage))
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

    use super::{definition, GeminiTokenProvider};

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
            "geminiToken",
            "GEMINI_API_KEY",
            Arc::new(MemorySecrets::default()),
            Arc::new(Environment(
                key.map(|value| [("GEMINI_API_KEY".to_owned(), value.to_owned())].into())
                    .unwrap_or_default(),
            )),
        )
    }

    #[test]
    fn validates_key_and_reports_connected_models() {
        let url =
            test_http::serve_once(200, &[], r#"{"models":[{"name":"models/gemini-2.5-pro"}]}"#);
        let provider = GeminiTokenProvider::with_dependencies(auth(Some("secret")), &url);
        let snapshot = provider.refresh().unwrap();
        assert_eq!(snapshot.provider_id, "geminiToken");
        assert_eq!(snapshot.status_metrics[0].text, "Connected");
        assert_eq!(snapshot.plan.as_deref(), Some("API token"));
    }

    #[test]
    fn invalid_and_missing_keys_are_authentication_errors() {
        let url = test_http::serve_once(403, &[], "{}");
        let provider = GeminiTokenProvider::with_dependencies(auth(Some("bad")), &url);
        let error = provider.refresh().unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::Authentication);
        let url = test_http::serve_once(200, &[], "{}");
        let missing = GeminiTokenProvider::with_dependencies(auth(None), &url)
            .refresh()
            .unwrap_err();
        assert!(missing.to_string().contains("Add a Gemini API key"));
    }

    #[test]
    fn api_key_is_saved_without_being_exposed() {
        let provider = GeminiTokenProvider::with_dependencies(auth(None), "http://127.0.0.1:1");
        provider.save_api_key("saved").unwrap();
        assert_eq!(
            provider.api_key_status().unwrap().unwrap(),
            ApiKeyStatus::Saved
        );
        provider.delete_api_key().unwrap();
        assert_eq!(
            provider.api_key_status().unwrap().unwrap(),
            ApiKeyStatus::NotSet
        );
        assert_eq!(definition().id, "geminiToken");
    }
}
