use std::time::Duration;

use reqwest::{blocking::Client, StatusCode, Url};

use super::{auth::token_subject, CursorError};

const USAGE_URL: &str = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage";
const PLAN_URL: &str = "https://api2.cursor.sh/aiserver.v1.DashboardService/GetPlanInfo";
const CREDITS_URL: &str =
    "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCreditGrantsBalance";
const REST_USAGE_URL: &str = "https://cursor.com/api/usage";
const USAGE_SUMMARY_URL: &str = "https://cursor.com/api/usage-summary";
const STRIPE_URL: &str = "https://cursor.com/api/auth/stripe";
const CSV_URL: &str = "https://cursor.com/api/dashboard/export-usage-events-csv";

#[derive(Debug)]
pub struct CursorResponse {
    pub status: StatusCode,
    pub body: Vec<u8>,
}

impl CursorResponse {
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CursorSession {
    pub user_id: String,
    pub session_token: String,
}

#[derive(Clone)]
pub(super) struct Endpoints {
    pub usage: String,
    pub plan: String,
    pub credits: String,
    pub rest_usage: String,
    pub usage_summary: String,
    pub merged_credits: String,
    pub usage_status: String,
    pub stripe: String,
    pub csv: String,
    pub profile: String,
    pub renew: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            usage: USAGE_URL.into(),
            plan: PLAN_URL.into(),
            credits: CREDITS_URL.into(),
            rest_usage: REST_USAGE_URL.into(),
            usage_summary: USAGE_SUMMARY_URL.into(),
            merged_credits:
                "https://api2.cursor.sh/aiserver.v1.DashboardService/GetComplatCreditBalance".into(),
            usage_status: "https://cursor.com/api/dashboard/v2/usage-status?scope=user".into(),
            stripe: STRIPE_URL.into(),
            csv: CSV_URL.into(),
            profile: "https://cursor.com/api/auth/me".into(),
            renew: "https://api2.cursor.sh/oauth/token".into(),
        }
    }
}

pub struct CursorClient {
    client: Client,
    endpoints: Endpoints,
}

impl CursorClient {
    pub fn new() -> Result<Self, CursorError> {
        Self::with_endpoints(Endpoints::default())
    }

    pub(super) fn with_endpoints(endpoints: Endpoints) -> Result<Self, CursorError> {
        let builder = Client::builder();
        #[cfg(test)]
        let builder = builder
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        let client = builder
            .connect_timeout(Duration::from_secs(8))
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| CursorError::ConnectionFailed)?;
        Ok(Self { client, endpoints })
    }

    pub(super) fn profile_name(&self, token: &str) -> Option<String> {
        let session = session(token)?;
        let response = self
            .send(
                "profile",
                self.client
                    .get(&self.endpoints.profile)
                    .header(
                        "Cookie",
                        format!("WorkosCursorSessionToken={}", session.session_token),
                    )
                    .timeout(Duration::from_secs(6)),
            )
            .ok()?;
        if !response.status.is_success() {
            return None;
        }
        let profile = response.json()?;
        ["email", "name"]
            .into_iter()
            .filter_map(|field| profile[field].as_str().map(str::trim))
            .find(|value| {
                !value.is_empty()
                    && value.chars().count() <= 120
                    && !value.chars().any(char::is_control)
            })
            .map(str::to_owned)
    }

    pub(super) fn renew(&self, refresh: &str) -> Result<CursorResponse, CursorError> {
        // Use a no-redirect client for the refresh grant. The CSV endpoint can redirect.
        let builder = Client::builder().redirect(reqwest::redirect::Policy::none());
        #[cfg(test)]
        let builder = builder.no_proxy();
        let client = builder
            .timeout(Duration::from_secs(12))
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| CursorError::ConnectionFailed)?;
        self.send(
            "renew",
            client.post(&self.endpoints.renew).json(&serde_json::json!({
                "grant_type": "refresh_token",
                "client_id": "KbZUR41cY7W6zRSdpSUJ7I7mLYBKOCmB",
                "refresh_token": refresh
            })),
        )
    }

    pub fn fetch_usage(&self, access_token: &str) -> Result<CursorResponse, CursorError> {
        self.connect_post("usage", &self.endpoints.usage, access_token)
    }

    pub fn fetch_plan(&self, access_token: &str) -> Result<CursorResponse, CursorError> {
        self.connect_post("plan", &self.endpoints.plan, access_token)
    }

    pub fn fetch_credits(&self, access_token: &str) -> Result<CursorResponse, CursorError> {
        self.connect_post("credits", &self.endpoints.credits, access_token)
    }

    pub fn fetch_request_usage(
        &self,
        access_token: &str,
    ) -> Result<Option<CursorResponse>, CursorError> {
        let Some(session) = session(access_token) else {
            return Ok(None);
        };
        let mut url =
            Url::parse(&self.endpoints.rest_usage).map_err(|_| CursorError::InvalidResponse)?;
        url.query_pairs_mut().append_pair("user", &session.user_id);
        self.send(
            "request-usage",
            self.client
                .get(url)
                .header(
                    "Cookie",
                    format!("WorkosCursorSessionToken={}", session.session_token),
                )
                .timeout(Duration::from_secs(10)),
        )
        .map(Some)
    }

    pub fn fetch_stripe_balance(
        &self,
        access_token: &str,
    ) -> Result<Option<CursorResponse>, CursorError> {
        let Some(session) = session(access_token) else {
            return Ok(None);
        };
        self.send(
            "stripe",
            self.client
                .get(&self.endpoints.stripe)
                .header(
                    "Cookie",
                    format!("WorkosCursorSessionToken={}", session.session_token),
                )
                .timeout(Duration::from_secs(10)),
        )
        .map(Some)
    }

    pub fn fetch_usage_summary(
        &self,
        access_token: &str,
    ) -> Result<Option<CursorResponse>, CursorError> {
        self.session_usage(access_token, "usage-summary", &self.endpoints.usage_summary)
    }

    pub fn fetch_usage_status(
        &self,
        access_token: &str,
    ) -> Result<Option<CursorResponse>, CursorError> {
        self.session_usage(access_token, "usage-status", &self.endpoints.usage_status)
    }

    pub fn fetch_merged_credits(&self, access_token: &str) -> Result<CursorResponse, CursorError> {
        self.connect_post(
            "merged-credits",
            &self.endpoints.merged_credits,
            access_token,
        )
    }

    fn session_usage(
        &self,
        access_token: &str,
        label: &str,
        url: &str,
    ) -> Result<Option<CursorResponse>, CursorError> {
        let Some(session) = session(access_token) else {
            return Ok(None);
        };
        self.send(
            label,
            self.client
                .get(url)
                .header(
                    "Cookie",
                    format!("WorkosCursorSessionToken={}", session.session_token),
                )
                .timeout(Duration::from_secs(10)),
        )
        .map(Some)
    }

    pub fn fetch_usage_csv(
        &self,
        access_token: &str,
        start_millis: i64,
        end_millis: i64,
    ) -> Result<Option<CursorResponse>, CursorError> {
        let Some(session) = session(access_token) else {
            return Ok(None);
        };
        let mut url = Url::parse(&self.endpoints.csv).map_err(|_| CursorError::InvalidResponse)?;
        url.query_pairs_mut()
            .append_pair("startDate", &start_millis.to_string())
            .append_pair("endDate", &end_millis.to_string())
            .append_pair("strategy", "tokens");
        self.send(
            "usage-csv",
            self.client
                .get(url)
                .header(
                    "Cookie",
                    format!("WorkosCursorSessionToken={}", session.session_token),
                )
                .header("Accept", "text/csv")
                .timeout(Duration::from_secs(30)),
        )
        .map(Some)
    }

    fn connect_post(
        &self,
        label: &str,
        url: &str,
        access_token: &str,
    ) -> Result<CursorResponse, CursorError> {
        self.send(
            label,
            self.client
                .post(url)
                .bearer_auth(access_token)
                .header("Content-Type", "application/json")
                .header("Connect-Protocol-Version", "1")
                .body("{}")
                .timeout(Duration::from_secs(10)),
        )
    }

    fn send(
        &self,
        label: &str,
        request: reqwest::blocking::RequestBuilder,
    ) -> Result<CursorResponse, CursorError> {
        #[cfg(test)]
        {
            let e = &self.endpoints;
            assert!([
                &e.usage,
                &e.plan,
                &e.credits,
                &e.rest_usage,
                &e.usage_summary,
                &e.usage_status,
                &e.merged_credits,
                &e.stripe,
                &e.csv,
                &e.profile,
                &e.renew,
            ]
            .iter()
            .all(|url| url.starts_with("http://127.0.0.1:")));
        }
        let started = std::time::Instant::now();
        let response = request.send().map_err(|_| {
            crate::app_warn!("http", "cursor {label} request failed (transport)");
            CursorError::ConnectionFailed
        })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "cursor {label} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let body = response
            .bytes()
            .map_err(|_| CursorError::InvalidResponse)?
            .to_vec();
        Ok(CursorResponse { status, body })
    }
}

pub(super) fn user_id(access_token: &str) -> Option<String> {
    let subject = token_subject(Some(access_token))?;
    let parts = subject.split('|').collect::<Vec<_>>();
    let user_id = parts.get(1).copied().unwrap_or(parts[0]).trim();
    if user_id.is_empty() {
        return None;
    }
    Some(user_id.to_owned())
}

pub fn session(access_token: &str) -> Option<CursorSession> {
    let user_id = user_id(access_token)?;
    Some(CursorSession {
        session_token: format!("{user_id}%3A%3A{access_token}"),
        user_id,
    })
}

#[cfg(test)]
mod tests {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    use super::*;
    use crate::providers::test_http;

    fn jwt() -> String {
        let payload =
            URL_SAFE_NO_PAD.encode(r#"{"sub":"google-oauth2|user_abc123","exp":9999999999}"#);
        format!("a.{payload}.c")
    }

    fn client(base: &str) -> CursorClient {
        CursorClient::with_endpoints(Endpoints {
            usage: format!("{base}/usage"),
            plan: format!("{base}/plan"),
            credits: format!("{base}/credits"),
            rest_usage: format!("{base}/rest"),
            usage_summary: format!("{base}/summary"),
            merged_credits: format!("{base}/merged-credits"),
            usage_status: format!("{base}/usage-status"),
            stripe: format!("{base}/stripe"),
            csv: format!("{base}/csv"),
            profile: format!("{base}/profile"),
            renew: format!("{base}/renew"),
        })
        .unwrap()
    }

    #[test]
    fn session_uses_second_subject_component_and_encoded_separator() {
        let token = jwt();
        let session = session(&token).unwrap();
        assert_eq!(session.user_id, "user_abc123");
        assert_eq!(session.session_token, format!("user_abc123%3A%3A{token}"));
    }

    #[test]
    fn connect_success_returns_status_and_json_body() {
        let base = test_http::serve_once(200, &[], r#"{"enabled":true}"#);
        let response = client(&base).fetch_usage("secret-access").unwrap();
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(response.json().unwrap()["enabled"], true);
    }

    #[test]
    fn csv_without_jwt_session_skips_network() {
        assert!(client("http://127.0.0.1:1")
            .fetch_usage_csv("not-a-jwt", 1_000_000, 2_000_000)
            .unwrap()
            .is_none());
    }
}
