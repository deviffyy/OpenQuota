pub mod auth;
pub mod client;
pub mod csv;
pub(crate) mod login;
pub mod mapper;
pub(crate) mod profiles;
pub(crate) mod session;

use super::{
    folder_profile::FolderProfile, CacheIdentity, ProviderError, ProviderRefresh, RegistrySnapshot,
    UsageProvider,
};

use std::sync::Arc;

use chrono::{Days, Local, TimeZone, Utc};
use reqwest::StatusCode;
use serde_json::Value;
use thiserror::Error;

use crate::{
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderLink, ProviderSnapshot,
        UsageHistory, UsagePeriodSelection,
    },
    pricing::PricingStore,
};

use self::{
    auth::CursorAuthState,
    client::{CursorClient, CursorResponse},
    csv::parse_usage_csv,
    mapper::{
        map_live_usage, map_request_usage, map_summary_usage, request_fallback,
        stripe_balance_cents, usage_history, PlanUsageFacts,
    },
};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "cursor".into(),
        display_name: "Cursor".into(),
        short_name: "Cu".into(),
        fallback_enabled: true,
        local_usage_source_note: Some("From your Cursor usage export".into()),
        links: vec![
            ProviderLink::new("Status", "https://status.cursor.com/"),
            ProviderLink::new("Dashboard", "https://www.cursor.com/dashboard"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "cursor.usage",
                "Total Usage",
                "usage",
                false,
                true,
                MetricSection::AlwaysVisible,
                false,
                "U",
            ),
            MetricDefinition::quota(
                "cursor.auto",
                "Auto Usage",
                "auto",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "A",
            )
            .hide_when_missing(),
            MetricDefinition::quota(
                "cursor.api",
                "API Usage",
                "api",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "AP",
            )
            .hide_when_missing(),
            MetricDefinition::quota_or_value(
                "cursor.onDemand",
                "Extra Usage",
                "onDemand",
                true,
                MetricSection::OnDemand,
                false,
                "E",
            )
            .hide_when_missing(),
            MetricDefinition::quota(
                "cursor.requests",
                "Requests",
                "requests",
                false,
                false,
                MetricSection::OnDemand,
                false,
                "R",
            ),
            MetricDefinition::value(
                "cursor.credits",
                "Credits",
                "credits",
                false,
                MetricSection::OnDemand,
                false,
                "C",
                None,
            ),
            MetricDefinition::trend("cursor.trend"),
            MetricDefinition::usage(
                "cursor.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "cursor.yesterday",
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                "cursor.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
        ],
    }
}

#[derive(Debug, Error)]
pub enum CursorError {
    #[error("Not logged in. Sign in via Cursor app or run `agent login`.")]
    NotLoggedIn,
    #[error("Token expired. Sign in via Cursor app or run `agent login`.")]
    TokenExpired,
    #[error("Could not connect to Cursor. Check your internet connection.")]
    ConnectionFailed,
    #[error("Cursor returned an invalid usage response.")]
    InvalidResponse,
    #[error("Cursor usage request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("{0}")]
    RequestBasedUnavailable(String),
    #[error("Total usage limit missing from API response.")]
    TotalUsageLimitMissing,
    #[error("No active Cursor subscription.")]
    NoActiveSubscription,
}

pub struct CursorProvider {
    pricing: Arc<PricingStore>,
    client: CursorClient,
    profile: Option<(FolderProfile, profiles::Source)>,
}

impl CursorProvider {
    pub fn new(pricing: Arc<PricingStore>) -> Result<Self, CursorError> {
        Ok(Self {
            pricing,
            client: CursorClient::new()?,
            profile: None,
        })
    }

    fn refresh_with_auth(
        &self,
        auth: &CursorAuthState,
        now: chrono::DateTime<Utc>,
    ) -> Result<ProviderSnapshot, CursorError> {
        let current_token = &auth.access_token;
        let usage_response = self.client.fetch_usage(current_token)?;
        require_success(&usage_response, self.is_browser_profile())?;
        let usage = json_object(&usage_response)?;
        let plan = self.optional_json("plan", self.client.fetch_plan(current_token).map(Some));
        let plan_unavailable = plan.is_none();
        let plan_name = plan
            .as_ref()
            .and_then(|p| p.pointer("/planInfo/planName"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        if plan.as_ref().is_some_and(|p| p["isMerged"] == true) {
            let credits = self.optional_json(
                "merged-credits",
                self.client.fetch_merged_credits(current_token).map(Some),
            );
            let status = self.optional_json(
                "usage-status",
                self.client.fetch_usage_status(current_token),
            );
            let mapped = mapper::map_merged_usage(
                &usage,
                plan_name.as_deref(),
                credits.as_ref(),
                status.as_ref(),
            )?;
            return Ok(snapshot(
                mapped,
                self.fetch_usage_history(current_token, now),
                Vec::new(),
                now,
            ));
        }

        if let Some(message) = request_fallback(&usage, plan_name.as_deref(), plan_unavailable) {
            let mapped = self.usage_summary_and_request_result(
                current_token,
                plan_name.as_deref(),
                message,
            )?;
            let history = self.fetch_usage_history(current_token, now);
            return Ok(snapshot(mapped, history, Vec::new(), now));
        }
        if PlanUsageFacts::new(&usage).should_try_generic_request_fallback() {
            if let Ok(mapped) = self.request_based_result(
                current_token,
                plan_name.as_deref(),
                "Cursor request-based usage data unavailable. Try again later.",
            ) {
                return Ok(snapshot(mapped, UsageHistory::default(), Vec::new(), now));
            }
        }

        let credits = self
            .client
            .fetch_credits(current_token)
            .ok()
            .filter(|response| response.status.is_success())
            .and_then(|response| response.json());
        let stripe = self
            .client
            .fetch_stripe_balance(current_token)
            .ok()
            .flatten()
            .filter(|response| response.status.is_success())
            .and_then(|response| response.json());
        let mapped = map_live_usage(
            &usage,
            plan_name.as_deref(),
            credits.as_ref(),
            stripe_balance_cents(stripe.as_ref()),
        )?;
        let history = self.fetch_usage_history(current_token, now);
        Ok(snapshot(mapped, history, Vec::new(), now))
    }

    fn request_based_result(
        &self,
        access_token: &str,
        plan_name: Option<&str>,
        unavailable_message: &str,
    ) -> Result<mapper::CursorMappedUsage, CursorError> {
        let response = self
            .client
            .fetch_request_usage(access_token)
            .map_err(|_| CursorError::RequestBasedUnavailable(unavailable_message.into()))?
            .filter(|response| response.status.is_success())
            .ok_or_else(|| CursorError::RequestBasedUnavailable(unavailable_message.into()))?;
        let body = response
            .json()
            .ok_or_else(|| CursorError::RequestBasedUnavailable(unavailable_message.into()))?;
        map_request_usage(&body, plan_name, unavailable_message)
    }

    fn usage_summary_and_request_result(
        &self,
        access_token: &str,
        plan_name: Option<&str>,
        unavailable_message: &str,
    ) -> Result<mapper::CursorMappedUsage, CursorError> {
        let summary = self.optional_json(
            "usage-summary",
            self.client.fetch_usage_summary(access_token),
        );
        let request_usage = self.optional_json(
            "request-based usage",
            self.client.fetch_request_usage(access_token),
        );
        map_summary_usage(
            summary.as_ref(),
            request_usage.as_ref(),
            plan_name,
            unavailable_message,
        )
    }

    fn optional_json(
        &self,
        label: &str,
        response: Result<Option<CursorResponse>, CursorError>,
    ) -> Option<Value> {
        let response = match response {
            Ok(Some(response)) => response,
            Ok(None) => {
                crate::app_warn!(
                    "plugin:cursor",
                    "optional {label} request could not be prepared from the current session"
                );
                return None;
            }
            Err(_) => {
                crate::app_warn!("plugin:cursor", "optional {label} request failed");
                return None;
            }
        };
        if !response.status.is_success() {
            crate::app_warn!(
                "plugin:cursor",
                "optional {label} request returned HTTP {}",
                response.status.as_u16()
            );
            return None;
        }
        let body = response.json().filter(Value::is_object);
        if body.is_none() {
            crate::app_warn!("plugin:cursor", "optional {label} response was invalid");
        }
        body
    }

    fn fetch_usage_history(&self, access_token: &str, now: chrono::DateTime<Utc>) -> UsageHistory {
        let local_now = now.with_timezone(&Local);
        let start_date = local_now.date_naive().checked_sub_days(Days::new(29));
        let Some(start) = start_date
            .and_then(|date| date.and_hms_opt(0, 0, 0))
            .and_then(|date| Local.from_local_datetime(&date).earliest())
        else {
            return UsageHistory::default();
        };
        let Some(response) = self
            .client
            .fetch_usage_csv(
                access_token,
                start.timestamp_millis(),
                now.timestamp_millis(),
            )
            .ok()
            .flatten()
            .filter(|response| response.status.is_success())
        else {
            return UsageHistory::default();
        };
        let Ok(csv) = std::str::from_utf8(&response.body) else {
            return UsageHistory::default();
        };
        let pricing = self.pricing.current();
        let rows = parse_usage_csv(csv, &pricing);
        usage_history(&rows, now, &pricing)
    }
}

fn snapshot(
    mapped: mapper::CursorMappedUsage,
    usage: UsageHistory,
    warnings: Vec<String>,
    refreshed_at: chrono::DateTime<Utc>,
) -> ProviderSnapshot {
    ProviderSnapshot {
        provider_id: "cursor".into(),
        plan: mapped.plan,
        quotas: mapped.quotas,
        value_metrics: mapped.value_metrics,
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage,
        warnings,
        refreshed_at,
    }
}

fn require_success(response: &CursorResponse, browser: bool) -> Result<(), CursorError> {
    if response.status.is_success() {
        Ok(())
    } else if response.status == StatusCode::UNAUTHORIZED
        || (!browser && response.status == StatusCode::FORBIDDEN)
    {
        Err(CursorError::TokenExpired)
    } else {
        Err(CursorError::RequestFailed(response.status.as_u16()))
    }
}

fn json_object(response: &CursorResponse) -> Result<Value, CursorError> {
    response
        .json()
        .filter(Value::is_object)
        .ok_or(CursorError::InvalidResponse)
}

impl UsageProvider for CursorProvider {
    fn definition(&self) -> ProviderDefinition {
        self.profile
            .as_ref()
            .map_or_else(definition, |(profile, _)| profile.definition(definition()))
    }

    fn is_local_profile(&self) -> bool {
        self.profile.is_some()
    }

    fn is_browser_profile(&self) -> bool {
        matches!(&self.profile, Some((_, profiles::Source::Browser(_))))
    }

    fn supports_account_names(&self) -> bool {
        self.profile.is_some()
    }

    fn account_identity(&self) -> Option<&str> {
        self.profile
            .as_ref()
            .map(|(profile, _)| profile.identity.as_str())
    }

    fn cache_identity(&self) -> CacheIdentity<'_> {
        self.account_identity()
            .map_or(CacheIdentity::Unscoped, CacheIdentity::Resolved)
    }

    fn has_local_credentials(&self) -> bool {
        self.profile.is_some() || CursorAuthState::has_local_credentials()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|reading| reading.snapshot)
    }

    fn refresh_for_catalog(
        &self,
        catalog: &RegistrySnapshot,
    ) -> Result<ProviderRefresh, ProviderError> {
        if self.profile.is_none() && catalog.has_profiles("cursor") {
            return self.read_account(CursorAuthState::load, Utc::now());
        }
        self.refresh_for_service()
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        if let Some((profile, source)) = &self.profile {
            return match source {
                profiles::Source::Folder(home) => {
                    self.read_account(|| CursorAuthState::from_folder(home), Utc::now())
                }
                profiles::Source::Browser(session) => session.read(self, profile, Utc::now()),
            };
        }
        let auth = CursorAuthState::load().ok_or(CursorError::NotLoggedIn)?;
        Ok(ProviderRefresh {
            snapshot: self.refresh_with_auth(&auth, Utc::now())?,
            source: crate::models::SnapshotSource::Live,
            cache_identity: None,
            account_label: None,
            account: None,
        })
    }
}

impl From<CursorError> for ProviderError {
    fn from(error: CursorError) -> Self {
        use crate::models::ProviderErrorKind as Kind;
        let kind = match error {
            CursorError::NotLoggedIn
            | CursorError::TokenExpired
            | CursorError::RequestFailed(403) => Kind::Authentication,

            CursorError::RequestFailed(429) => Kind::RateLimited,
            CursorError::ConnectionFailed
            | CursorError::RequestFailed(_)
            | CursorError::RequestBasedUnavailable(_) => Kind::Network,
            CursorError::InvalidResponse
            | CursorError::TotalUsageLimitMissing
            | CursorError::NoActiveSubscription => Kind::InvalidResponse,
        };
        ProviderError::from_display(kind, error)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
    };

    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use chrono::{TimeZone, Utc};
    use tempfile::tempdir;

    use super::{
        auth::CursorAuthState,
        client::{CursorClient, Endpoints},
        definition, CursorProvider,
    };
    use crate::pricing::PricingStore;

    fn jwt(subject: &str) -> String {
        let payload = URL_SAFE_NO_PAD
            .encode(serde_json::json!({"sub": subject, "exp": 9_999_999_999_i64}).to_string());
        format!("a.{payload}.c")
    }

    fn routing_server(
        tokens: u64,
        inspect: impl Fn(&str) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        usage_server(tokens, false, inspect)
    }

    fn usage_server(
        tokens: u64,
        reject_first: bool,
        inspect: impl Fn(&str) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        thread::spawn(move || {
            for index in 0..(5 + usize::from(reject_first)) {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buffer = [0_u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or_default();
                let request = String::from_utf8_lossy(&buffer[..read]);
                inspect(&request);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                recorded.lock().unwrap().push(path.clone());
                let (status, content_type, body) = if reject_first && index == 0 {
                    (401, "application/json", "{}".into())
                } else if path.starts_with("/usage") {
                    (200, "application/json",
                        r#"{"enabled":true,"billingCycleStart":1782864000000,"billingCycleEnd":1785542400000,"planUsage":{"limit":40000,"remaining":32000,"totalPercentUsed":20,"autoPercentUsed":10,"apiPercentUsed":5}}"#.into())
                } else if path.starts_with("/plan") {
                    (
                        200,
                        "application/json",
                        r#"{"planInfo":{"planName":"pro plan"}}"#.to_owned(),
                    )
                } else if path.starts_with("/credits") {
                    (
                        200,
                        "application/json",
                        r#"{"hasCreditGrants":false}"#.to_owned(),
                    )
                } else if path.starts_with("/stripe") {
                    (
                        200,
                        "application/json",
                        r#"{"customerBalance":-1000}"#.to_owned(),
                    )
                } else {
                    (
                        200,
                        "text/csv",
                        format!("Date,Model,Input (w/o Cache Write),Output Tokens\n2026-07-15T12:00:00Z,composer-1,{tokens},0"),
                    )
                };
                let response = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (base, requests)
    }

    fn enterprise_server() -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        thread::spawn(move || {
            for _ in 0..5 {
                let Ok((mut stream, _)) = listener.accept() else {
                    return;
                };
                let mut buffer = [0_u8; 8192];
                let read = stream.read(&mut buffer).unwrap_or_default();
                let request = String::from_utf8_lossy(&buffer[..read]);
                let path = request
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/")
                    .to_owned();
                recorded.lock().unwrap().push(path.clone());
                let (content_type, body) = if path.starts_with("/usage") {
                    (
                        "application/json",
                        r#"{"enabled":true,"planUsage":{}}"#.to_owned(),
                    )
                } else if path.starts_with("/plan") {
                    (
                        "application/json",
                        r#"{"planInfo":{"planName":"Enterprise"}}"#.to_owned(),
                    )
                } else if path.starts_with("/summary") {
                    (
                        "application/json",
                        r#"{"billingCycleStart":"2026-07-01T00:00:00Z","billingCycleEnd":"2026-08-01T00:00:00Z","membershipType":"enterprise","individualUsage":{"plan":{"autoPercentUsed":0,"apiPercentUsed":6.25,"totalPercentUsed":6.25},"onDemand":{"enabled":true,"used":0,"limit":25000,"remaining":25000}}}"#.to_owned(),
                    )
                } else if path.starts_with("/rest") {
                    (
                        "application/json",
                        r#"{"gpt-4":{"numRequests":37,"numRequestsTotal":37,"maxRequestUsage":750},"startOfMonth":"2026-07-01T00:00:00Z"}"#.to_owned(),
                    )
                } else {
                    (
                        "text/csv",
                        "Date,Model,Input (w/o Cache Write),Output Tokens\n2026-07-15T12:00:00Z,composer-1,100,0".to_owned(),
                    )
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
            }
        });
        (base, requests)
    }

    #[test]
    fn definition_matches_cursor_layout_contract() {
        let definition = definition();
        assert!(definition.fallback_enabled);
        assert_eq!(
            definition
                .metrics
                .iter()
                .map(|metric| metric.id.as_str())
                .collect::<Vec<_>>(),
            [
                "cursor.usage",
                "cursor.auto",
                "cursor.api",
                "cursor.onDemand",
                "cursor.requests",
                "cursor.credits",
                "cursor.trend",
                "cursor.today",
                "cursor.yesterday",
                "cursor.last30",
            ]
        );
        assert!(definition.metrics[1].default_pinned);
        assert!(definition.metrics[2].default_pinned);
        assert!(!definition.metrics[4].default_enabled);
        assert!(!definition.metrics[5].default_enabled);
    }

    fn local_endpoints(base: &str) -> Endpoints {
        Endpoints {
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
        }
    }

    fn write_desktop_login(home: &std::path::Path, token: &str) {
        let root = home.join("User/globalStorage");
        std::fs::create_dir_all(&root).unwrap();
        let database = rusqlite::Connection::open(root.join("state.vscdb")).unwrap();
        database
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS ItemTable (key TEXT PRIMARY KEY, value TEXT);",
            )
            .unwrap();
        database
            .execute(
                "INSERT OR REPLACE INTO ItemTable VALUES ('cursorAuth/accessToken', ?1)",
                [token],
            )
            .unwrap();
    }

    #[test]
    fn each_desktop_folder_uses_its_own_login_for_quota_and_csv() {
        use crate::{providers::UsageProvider, storage::Storage};
        let dir = tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("cache.db")).unwrap();
        let pricing = Arc::new(
            PricingStore::new_without_refresh_for_test(dir.path().join("pricing")).unwrap(),
        );
        let now = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        let mut ids = std::collections::HashSet::new();
        for (user, tokens) in [("work", 113), ("personal", 257)] {
            let home = dir.path().join(user);
            let token = jwt(&format!("oidc|{user}"));
            write_desktop_login(&home, &token);
            let expected = token.clone();
            let (base, requests) = routing_server(tokens, move |request| {
                assert!(request.contains(&expected));
                if request.starts_with("GET /csv") {
                    assert!(request.contains(&format!("WorkosCursorSessionToken={user}%3A%3A")));
                }
            });
            let mut provider = CursorProvider {
                pricing: pricing.clone(),
                client: CursorClient::with_endpoints(local_endpoints(&base)).unwrap(),
                profile: None,
            };
            provider.bind(&storage, &home).unwrap();
            let reading = provider
                .read_account(|| CursorAuthState::from_folder(&home), now)
                .unwrap();
            let id = provider.definition().id;
            assert!(id.starts_with("cursor@") && ids.insert(id.clone()));
            assert_eq!(reading.snapshot.provider_id, id);
            assert_eq!(
                reading.cache_identity.as_deref(),
                provider.account_identity()
            );
            assert_eq!(reading.snapshot.usage.today.unwrap().tokens, tokens);
            assert_eq!(requests.lock().unwrap().len(), 5);
            assert_eq!(
                CursorAuthState::from_folder(&home).unwrap().access_token,
                token
            );

            write_desktop_login(&home, &jwt("oidc|replacement"));
            assert!(provider.refresh().unwrap_err().discards_snapshot());
            std::fs::remove_file(home.join("User/globalStorage/state.vscdb")).unwrap();
            assert!(provider.refresh().unwrap_err().discards_snapshot());
        }
    }

    #[test]
    fn only_unauthorized_usage_can_trigger_a_browser_retry() {
        use super::{require_success, CursorError, CursorResponse, StatusCode};
        let response = |status| CursorResponse {
            status,
            body: vec![],
        };
        assert!(matches!(
            require_success(&response(StatusCode::FORBIDDEN), false),
            Err(CursorError::TokenExpired)
        ));
        assert!(matches!(
            require_success(&response(StatusCode::FORBIDDEN), true),
            Err(CursorError::RequestFailed(403))
        ));
        assert!(matches!(
            require_success(&response(StatusCode::UNAUTHORIZED), true),
            Err(CursorError::TokenExpired)
        ));
    }

    #[test]
    fn browser_renews_before_expiry_or_once_on_unauthorized_and_keeps_a_valid_login_during_outage()
    {
        use crate::providers::{api_key::ApiKeyStore, test_http, UsageProvider};
        let dir = tempdir().unwrap();
        let pricing = Arc::new(
            PricingStore::new_without_refresh_for_test(dir.path().join("pricing")).unwrap(),
        );
        for (reject_first, offline) in [(false, false), (true, false), (false, true)] {
            let store = ApiKeyStore::in_memory();
            let expires = Utc::now() + chrono::Duration::days(if reject_first { 15 } else { 2 });
            let claims = serde_json::json!({"sub":"oidc|work", "exp":expires.timestamp(), "email":"work@example.invalid"});
            let current = format!("a.{}.c", URL_SAFE_NO_PAD.encode(claims.to_string()));
            let new = jwt("oidc|work");
            let previous = super::session::encode(&current, Some("rotate-only")).unwrap();
            store.save(&previous).unwrap();
            let sent = if offline {
                current.clone()
            } else {
                new.clone()
            };
            let first = current.clone();
            let (base, requests) = usage_server(100, reject_first, move |request| {
                assert!(
                    request.contains(&sent)
                        || (reject_first
                            && request.starts_with("POST /usage")
                            && request.contains(&first))
                );
                assert!(!request.contains("rotate-only"));
            });
            let renew = if offline {
                test_http::serve_once(503, &[], "{}")
            } else {
                test_http::serve_once(
                    200,
                    &[],
                    &serde_json::json!({"access_token":new}).to_string(),
                )
            };
            let mut endpoints = local_endpoints(&base);
            endpoints.renew = renew;
            if !offline {
                endpoints.profile = test_http::serve_once(200, &[], r#"{"name":"Work"}"#);
            }
            let provider = CursorProvider {
                pricing: pricing.clone(),
                client: CursorClient::with_endpoints(endpoints).unwrap(),
                profile: Some((
                    super::FolderProfile {
                        id: "cursor@1234abcd".into(),
                        identity: crate::hashing::sha256_hex(b"work"),
                    },
                    super::profiles::Source::Browser(super::session::Browser::new(store.clone())),
                )),
            };
            let result = provider.refresh_for_service().unwrap();
            assert_eq!(
                result.account_label.as_deref(),
                Some(if offline {
                    "work@example.invalid"
                } else {
                    "Work"
                })
            );
            assert_eq!(
                super::session::parts(store.load().unwrap().unwrap().as_str()),
                (if offline { current.as_str() } else { &new }, "rotate-only")
            );
            assert_eq!(
                requests.lock().unwrap().len(),
                5 + usize::from(reject_first)
            );
        }
    }

    #[test]
    fn browser_session_checks_identity_before_fetching_and_restores_without_a_folder() {
        use crate::{
            providers::{api_key::ApiKeyStore, UsageProvider},
            storage::Storage,
        };
        let dir = tempdir().unwrap();
        let db = Storage::open(&dir.path().join("cache.db")).unwrap();
        let pricing = Arc::new(
            PricingStore::new_without_refresh_for_test(dir.path().join("pricing")).unwrap(),
        );
        let token = jwt("oidc|work");
        let sent = token.clone();
        let (base, requests) = routing_server(100, move |r| assert!(r.contains(&sent)));
        let make = || CursorProvider {
            pricing: pricing.clone(),
            client: CursorClient::with_endpoints(Endpoints {
                profile: crate::providers::test_http::serve_once(
                    200,
                    &[],
                    r#"{"email":"work@example.invalid"}"#,
                ),
                ..local_endpoints(&base)
            })
            .unwrap(),
            profile: None,
        };
        let grant = || zeroize::Zeroizing::new(token.clone());
        assert!(make().connect(&db, grant(), Some("other")).is_err());
        assert!(requests.lock().unwrap().is_empty());
        let (provider, reading, session) = make().connect(&db, grant(), None).unwrap();
        assert!(provider.is_browser_profile());
        assert_eq!(
            reading.account_label.as_deref(),
            Some("work@example.invalid")
        );
        assert_eq!(session.as_str(), token);
        assert_eq!(requests.lock().unwrap().len(), 5);
        let id = &reading.snapshot.provider_id;
        let key = provider.account_identity().unwrap();
        assert_eq!(Some(key), reading.cache_identity.as_deref());
        db.save_provider_account_record("cursor", key, id, r#"{"cliLogin":true}"#)
            .unwrap();
        let saved = super::profiles::saved(&db, &pricing).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(saved[0].is_browser_profile());
        assert_eq!(saved[0].account_identity(), Some(key));
        let store = ApiKeyStore::in_memory();
        store.save(&jwt("oidc|personal")).unwrap();
        let mut changed = make();
        changed.profile = Some((
            super::FolderProfile::resolve(&db, "cursor", key.into()).unwrap(),
            super::profiles::Source::Browser(super::session::Browser::new(store)),
        ));
        assert!(changed.refresh().unwrap_err().discards_snapshot());
        assert_eq!(requests.lock().unwrap().len(), 5);
    }

    #[test]
    fn switching_cursor_login_during_export_discards_the_whole_reading() {
        let dir = tempdir().unwrap();
        let home = dir.path().join("profile");
        write_desktop_login(&home, &jwt("oidc|first"));
        let path = home.clone();
        let (base, requests) = routing_server(100, move |request| {
            if request.starts_with("GET /csv") {
                write_desktop_login(&path, &jwt("oidc|other"));
            }
        });
        let provider = CursorProvider {
            pricing: Arc::new(
                PricingStore::new_without_refresh_for_test(dir.path().join("pricing")).unwrap(),
            ),
            client: CursorClient::with_endpoints(local_endpoints(&base)).unwrap(),
            profile: None,
        };
        let result = provider.read_account(|| CursorAuthState::from_folder(&home), Utc::now());
        assert!(result.err().unwrap().discards_snapshot());
        assert_eq!(requests.lock().unwrap().len(), 5);
    }

    #[test]
    fn provider_keeps_optional_csv_spend_additive() {
        let directory = tempdir().unwrap();
        let (base, requests) = routing_server(100, |_| {});
        let endpoints = local_endpoints(&base);
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let provider = CursorProvider {
            pricing,
            client: CursorClient::with_endpoints(endpoints).unwrap(),
            profile: None,
        };
        let auth = CursorAuthState {
            access_token: jwt("google-oauth2|user_abc123"),
        };
        let now = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();

        let snapshot = provider.refresh_with_auth(&auth, now).unwrap();

        assert_eq!(snapshot.plan.as_deref(), Some("Pro Plan"));
        assert_eq!(snapshot.quotas.len(), 3);
        assert_eq!(snapshot.value_metrics[0].id, "credits");
        assert_eq!(snapshot.usage.today.as_ref().unwrap().tokens, 100);
        assert!(snapshot.warnings.is_empty());
        let requests = requests.lock().unwrap();
        assert_eq!(
            requests
                .iter()
                .filter(|path| path.starts_with("/usage"))
                .count(),
            1
        );
        assert!(requests.iter().any(|path| path.starts_with("/csv?")));
    }

    #[test]
    fn merged_login_uses_only_its_prepaid_balance_and_monthly_spend() {
        use crate::providers::test_http::serve_once;
        let root = tempdir().unwrap();
        let mut endpoints = local_endpoints("http://127.0.0.1:0");
        endpoints.usage = serve_once(
            200,
            &[],
            r#"{"planUsage":{"totalPercentUsed":42,"autoPercentUsed":42}}"#,
        );
        endpoints.plan = serve_once(
            200,
            &[],
            r#"{"isMerged":true,"planInfo":{"planName":"Ultra"}}"#,
        );
        endpoints.merged_credits = serve_once(200, &[], r#"{"usdRemainingCents":"724"}"#);
        endpoints.usage_status = serve_once(200, &[], r#"{"monthlyUsage":{"usedCents":345}}"#);
        endpoints.csv = serve_once(403, &[], "");
        let provider = CursorProvider {
            pricing: Arc::new(PricingStore::new(root.path().join("pricing")).unwrap()),
            client: CursorClient::with_endpoints(endpoints).unwrap(),
            profile: None,
        };
        let snapshot = provider
            .refresh_with_auth(
                &CursorAuthState {
                    access_token: jwt("google-oauth2|merged-user"),
                },
                Utc::now(),
            )
            .unwrap();
        assert_eq!(snapshot.quotas.len(), 1);
        assert_eq!(snapshot.quotas[0].used_percent, 42.0);
        assert_eq!(snapshot.value_metrics[0].values[0].number, 7.24);
        assert_eq!(snapshot.value_metrics[1].values[0].number, 3.45);
    }

    #[test]
    fn enterprise_fallback_combines_summary_requests_and_csv_history() {
        let directory = tempdir().unwrap();
        let (base, requests) = enterprise_server();
        let endpoints = local_endpoints(&base);
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let provider = CursorProvider {
            pricing,
            client: CursorClient::with_endpoints(endpoints).unwrap(),
            profile: None,
        };
        let auth = CursorAuthState {
            access_token: jwt("google-oauth2|enterprise-user"),
        };
        let now = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();

        let snapshot = provider.refresh_with_auth(&auth, now).unwrap();

        assert_eq!(snapshot.plan.as_deref(), Some("Enterprise"));
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["usage", "requests", "auto", "api", "onDemand"]
        );
        assert_eq!(snapshot.quotas[0].used_value, Some(37.0));
        assert_eq!(snapshot.quotas[0].limit_value, Some(750.0));
        assert_eq!(snapshot.usage.today.as_ref().unwrap().tokens, 100);
        let requests = requests.lock().unwrap();
        assert!(requests.iter().any(|path| path == "/summary"));
        assert!(requests
            .iter()
            .any(|path| path.starts_with("/rest?user=enterprise-user")));
        assert!(requests.iter().any(|path| path.starts_with("/csv?")));
    }
}
