mod client;
mod mapper;

use std::{env, fs, path::PathBuf, time::Duration};

use chrono::Utc;
use reqwest::StatusCode;
use thiserror::Error;

use crate::models::{
    MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind, ProviderLink,
    ProviderSnapshot, UsageHistory,
};

use self::{
    client::{GeminiClient, GeminiResponse},
    mapper::{map_plan, map_quotas},
};

use super::{ProviderError, UsageProvider};

const LOAD_CODE_ASSIST_URL: &str = "https://cloudcode-pa.googleapis.com/v1internal:loadCodeAssist";
const RETRIEVE_QUOTA_URL: &str = "https://cloudcode-pa.googleapis.com/v1internal:retrieveUserQuota";

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "gemini".into(),
        display_name: "Gemini".into(),
        short_name: "G".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![
            ProviderLink::new("Status", "https://status.cloud.google.com/"),
            ProviderLink::new("Usage", "https://aistudio.google.com/usage"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "gemini.pro",
                "Gemini Pro",
                "geminiPro",
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                "P",
            ),
            MetricDefinition::quota(
                "gemini.flash",
                "Gemini Flash",
                "geminiFlash",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "F",
            ),
            MetricDefinition::quota(
                "gemini.flashLite",
                "Flash Lite",
                "geminiFlashLite",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "FL",
            ),
        ],
    }
}

#[derive(Debug, Error)]
enum GeminiError {
    #[error("Gemini CLI is not signed in. Run `gemini` and sign in with your Google account.")]
    NotLoggedIn,
    #[error("Your Gemini sign-in expired. Run `gemini` to sign in again.")]
    TokenExpired,
    #[error("Gemini CLI credentials could not be read. Run `gemini` to sign in again.")]
    InvalidCredentials,
    #[error("Could not reach Google Gemini. Check your internet connection.")]
    ConnectionFailed,
    #[error("Gemini returned an invalid usage response.")]
    InvalidResponse,
    #[error("Gemini request failed (HTTP {0}).")]
    RequestFailed(u16),
}

impl From<GeminiError> for ProviderError {
    fn from(error: GeminiError) -> Self {
        let kind = match error {
            GeminiError::NotLoggedIn
            | GeminiError::TokenExpired
            | GeminiError::InvalidCredentials => ProviderErrorKind::Authentication,
            GeminiError::ConnectionFailed => ProviderErrorKind::Network,
            GeminiError::RequestFailed(429) => ProviderErrorKind::RateLimited,
            GeminiError::RequestFailed(401 | 403) => ProviderErrorKind::Authentication,
            GeminiError::RequestFailed(_) | GeminiError::InvalidResponse => {
                ProviderErrorKind::InvalidResponse
            }
        };
        ProviderError::new(kind, error.to_string())
    }
}

struct OAuthCredentials {
    access_token: String,
    expiry_date_ms: Option<i64>,
}

pub struct GeminiProvider {
    client: Result<GeminiClient, GeminiError>,
    credentials_path: PathBuf,
}

impl GeminiProvider {
    pub fn new() -> Self {
        Self {
            client: GeminiClient::new(
                LOAD_CODE_ASSIST_URL,
                RETRIEVE_QUOTA_URL,
                Duration::from_secs(15),
            ),
            credentials_path: credentials_path(),
        }
    }

    #[cfg(test)]
    fn with_dependencies(client: GeminiClient, credentials_path: PathBuf) -> Self {
        Self {
            client: Ok(client),
            credentials_path,
        }
    }

    fn load_credentials(&self) -> Result<OAuthCredentials, GeminiError> {
        if let Ok(token) = env::var("GEMINI_ACCESS_TOKEN") {
            let token = token.trim();
            if !token.is_empty() {
                return Ok(OAuthCredentials {
                    access_token: token.to_owned(),
                    expiry_date_ms: None,
                });
            }
        }
        let text = fs::read_to_string(&self.credentials_path).map_err(|_| {
            if self.credentials_path.exists() {
                GeminiError::InvalidCredentials
            } else {
                GeminiError::NotLoggedIn
            }
        })?;
        let value: serde_json::Value =
            serde_json::from_str(&text).map_err(|_| GeminiError::InvalidCredentials)?;
        let access_token = value
            .get("access_token")
            .or_else(|| value.get("accessToken"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .ok_or(GeminiError::InvalidCredentials)?
            .to_owned();
        let expiry_date_ms = value
            .get("expiry_date")
            .or_else(|| value.get("expiryDate"))
            .and_then(|v| v.as_i64());
        Ok(OAuthCredentials {
            access_token,
            expiry_date_ms,
        })
    }

    fn refresh_snapshot(&self, token: &str) -> Result<ProviderSnapshot, ProviderError> {
        let client = self.client.as_ref().map_err(|error| {
            ProviderError::from(match error {
                GeminiError::NotLoggedIn => GeminiError::NotLoggedIn,
                GeminiError::TokenExpired => GeminiError::TokenExpired,
                GeminiError::InvalidCredentials => GeminiError::InvalidCredentials,
                GeminiError::ConnectionFailed => GeminiError::ConnectionFailed,
                GeminiError::InvalidResponse => GeminiError::InvalidResponse,
                GeminiError::RequestFailed(code) => GeminiError::RequestFailed(*code),
            })
        })?;
        let assist = required(client.load_code_assist(token))?;
        let project = mapper::project_id(&assist.body);
        let plan = map_plan(&assist.body);
        let quota = required(client.retrieve_quota(token, project.as_deref()))?;
        let quotas = map_quotas(&quota.body);
        if quotas.is_empty() {
            return Err(GeminiError::InvalidResponse.into());
        }
        Ok(ProviderSnapshot {
            provider_id: "gemini".into(),
            plan,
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

impl Default for GeminiProvider {
    fn default() -> Self {
        Self::new()
    }
}

fn credentials_path() -> PathBuf {
    let base = env::var("GEMINI_CONFIG_DIR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var("HOME")
                .ok()
                .map(|home| PathBuf::from(home).join(".gemini"))
        })
        .unwrap_or_else(|| PathBuf::from(".gemini"));
    base.join("oauth_creds.json")
}

fn required(response: Result<GeminiResponse, GeminiError>) -> Result<GeminiResponse, GeminiError> {
    let response = response?;
    if matches!(
        response.status,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ) {
        return Err(GeminiError::TokenExpired);
    }
    if !response.status.is_success() {
        return Err(GeminiError::RequestFailed(response.status.as_u16()));
    }
    Ok(response)
}

impl UsageProvider for GeminiProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        if env::var("GEMINI_ACCESS_TOKEN")
            .ok()
            .is_some_and(|value| !value.trim().is_empty())
        {
            return true;
        }
        self.credentials_path
            .metadata()
            .is_ok_and(|metadata| metadata.len() > 0)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        let credentials = self.load_credentials().map_err(ProviderError::from)?;
        if credentials.expiry_date_ms.is_some_and(|expiry| {
            let now_ms = Utc::now().timestamp_millis();
            expiry > 0 && expiry + 60_000 < now_ms
        }) {
            return Err(GeminiError::TokenExpired.into());
        }
        self.refresh_snapshot(&credentials.access_token)
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf, time::Duration};

    use crate::providers::{test_http, UsageProvider};

    use super::{client::GeminiClient, GeminiProvider};

    fn credentials_file(token: &str) -> (tempfile::TempDir, PathBuf) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("oauth_creds.json");
        fs::write(&path, format!(r#"{{"access_token":"{token}"}}"#)).unwrap();
        (directory, path)
    }

    #[test]
    fn maps_subscription_quotas_from_gemini_cli_credentials() {
        let (_directory, path) = credentials_file("secret");
        let assist = test_http::serve_once(
            200,
            &[],
            r#"{"cloudaicompanionProject":"proj-1","currentTier":{"id":"standard-tier","name":"Google AI Pro"}}"#,
        );
        let quota = test_http::serve_once(
            200,
            &[],
            r#"{"buckets":[{"modelId":"gemini-2.5-pro","remainingFraction":0.25,"resetTime":"2027-01-01T00:00:00Z"},{"modelId":"gemini-2.5-flash","remainingFraction":0.5,"resetTime":"2027-01-01T00:00:00Z"}]}"#,
        );
        let provider = GeminiProvider::with_dependencies(
            GeminiClient::for_test(&assist, &quota, Duration::from_secs(1)),
            path,
        );
        let snapshot = provider.refresh().unwrap();
        assert_eq!(snapshot.plan.as_deref(), Some("Google AI Pro"));
        assert_eq!(snapshot.quotas.len(), 2);
        assert_eq!(snapshot.quotas[0].id, "geminiPro");
        assert_eq!(snapshot.quotas[0].used_percent, 75.0);
        assert_eq!(snapshot.quotas[1].id, "geminiFlash");
    }

    #[test]
    fn expired_credentials_prompt_google_sign_in() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("oauth_creds.json");
        fs::write(&path, r#"{"access_token":"secret","expiry_date":1000}"#).unwrap();
        let assist = test_http::serve_once(200, &[], "{}");
        let quota = test_http::serve_once(200, &[], "{}");
        let provider = GeminiProvider::with_dependencies(
            GeminiClient::for_test(&assist, &quota, Duration::from_secs(1)),
            path,
        );
        let error = provider.refresh().unwrap_err();
        assert!(error.to_string().contains("expired"));
    }

    #[test]
    fn missing_credentials_report_not_logged_in() {
        let directory = tempfile::tempdir().unwrap();
        let assist = test_http::serve_once(200, &[], "{}");
        let quota = test_http::serve_once(200, &[], "{}");
        let provider = GeminiProvider::with_dependencies(
            GeminiClient::for_test(&assist, &quota, Duration::from_secs(1)),
            directory.path().join("missing.json"),
        );
        let error = provider.refresh().unwrap_err();
        assert!(error.to_string().contains("not signed in"));
    }
}
