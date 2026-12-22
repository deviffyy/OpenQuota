//! Profile token counts are separate from device logs and cost estimates.
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::Mutex,
};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    auth::CodexAuthState,
    browser,
    profiles::CodexProfiles,
    reports::{Breakdown, Route},
    CodexError,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ActivityKind {
    #[default]
    Tokens,
    Models,
    Credits,
}

#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Activity {
    Profile(ProfileActivity),
    Breakdown(Breakdown),
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProfileActivity {
    lifetime_tokens: Option<u64>,
    daily: BTreeMap<NaiveDate, u64>,
}

impl ProfileActivity {
    pub(super) fn parse(response: &Value) -> Result<Self, CodexError> {
        let stats = response.get("stats").unwrap_or(&response["summary"]);
        let lifetime_tokens = stats
            .get("lifetime_tokens")
            .or_else(|| stats.get("lifetimeTokens"))
            .and_then(Value::as_u64);
        let buckets = stats
            .get("daily_usage_buckets")
            .or_else(|| response.get("dailyUsageBuckets"));
        let mut daily = BTreeMap::new();
        for entry in buckets.and_then(Value::as_array).into_iter().flatten() {
            let date = entry
                .get("start_date")
                .or_else(|| entry.get("startDate"))
                .and_then(Value::as_str)
                .and_then(|d| d.parse::<NaiveDate>().ok())
                .filter(|d| d.to_string().len() == 10)
                .ok_or(CodexError::InvalidResponse)?;
            let tokens = entry["tokens"]
                .as_u64()
                .ok_or(CodexError::InvalidResponse)?;
            if daily
                .insert(date, tokens)
                .is_some_and(|previous| previous != tokens)
            {
                return Err(CodexError::InvalidResponse);
            }
        }
        if lifetime_tokens.is_none() && daily.is_empty() {
            return Err(CodexError::InvalidResponse);
        }
        // Respect reported dates. Missing days have no reading.
        while daily.len() > 30 {
            daily.pop_first();
        }
        Ok(Self {
            lifetime_tokens,
            daily,
        })
    }
}

// Only expanded account cards request a summary. Keep one report per card in
// memory across quota refreshes. Neither credentials nor usage go to disk.
#[derive(Default)]
pub(crate) struct Summaries(Mutex<HashMap<String, Summary>>);

struct Summary {
    identity: String,
    kind: ActivityKind,
    as_of: DateTime<Utc>,
    report: Option<Activity>,
}

impl Summaries {
    pub(crate) fn get(
        &self,
        id: &str,
        identity: &str,
        kind: ActivityKind,
        now: DateTime<Utc>,
    ) -> Option<Result<Activity, CodexError>> {
        let mut entries = self.0.lock().ok()?;
        entries.retain(|_, entry| {
            entry.as_of.date_naive() == now.date_naive()
                && (Duration::zero()..Duration::hours(1)).contains(&(now - entry.as_of))
        });
        let entry = entries.get(id)?;
        (entry.identity == identity && entry.kind == kind)
            .then(|| entry.report.clone().ok_or(CodexError::ReportUnavailable))
    }

    pub(crate) fn remember(
        &self,
        id: String,
        identity: String,
        kind: ActivityKind,
        as_of: DateTime<Utc>,
        result: &Result<Activity, CodexError>,
    ) {
        let report = match result {
            Ok(report) => Some(report.clone()),
            // Unsupported plans or CLI versions should not be polled every few minutes.
            Err(
                CodexError::AccessDenied
                | CodexError::ReportUnavailable
                | CodexError::CliUnavailable,
            ) => None,
            // Existing report-specific retry limits still apply.
            Err(_) => return,
        };
        if let Ok(mut entries) = self.0.lock() {
            entries.insert(
                id,
                Summary {
                    identity,
                    kind,
                    as_of,
                    report,
                },
            );
        }
    }

    pub(crate) fn clear(&self, id: Option<&str>) {
        if let Ok(mut entries) = self.0.lock() {
            if let Some(id) = id {
                entries.remove(id);
            } else {
                entries.clear();
            }
        }
    }
}

struct PendingReport<'a> {
    requests: &'a Mutex<HashSet<String>>,
    key: &'a str,
}

impl Drop for PendingReport<'_> {
    fn drop(&mut self) {
        self.requests
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.key);
    }
}

impl CodexProfiles {
    pub(crate) fn activity(
        &self,
        id: &str,
        identity: &str,
        kind: ActivityKind,
        plan: Option<&str>,
    ) -> Result<Activity, CodexError> {
        let route = match kind {
            ActivityKind::Tokens => Route::Profile,
            ActivityKind::Models => Route::Models,
            ActivityKind::Credits => Route::credits(plan)?,
        };
        let key = format!("{kind:?}:{identity}");
        // Reserve before checking the wait. A late success must not clear a newer 429.
        // Never hold the mutex across the network or CLI call.
        if !self
            .pending_reports
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key.clone())
        {
            return Err(CodexError::Busy);
        }
        let _pending = PendingReport {
            requests: &self.pending_reports,
            key: &key,
        };
        self.activity_limits.check(&key)?;
        let result = self.read_activity(id, identity, route, &key);
        match result {
            Ok(_) => self.activity_limits.clear(&key),
            Err(CodexError::Busy) => return Err(self.activity_limits.record(&key, None).into()),
            _ => {}
        }
        result
    }

    fn read_activity(
        &self,
        id: &str,
        identity: &str,
        route: Route,
        key: &str,
    ) -> Result<Activity, CodexError> {
        let end = chrono::Utc::now().date_naive();
        let candidates = if id == "codex" {
            CodexAuthState::load_candidates()?
        } else {
            let profile = self.resolve(id, identity)?;
            if profile.browser {
                if route == Route::Profile {
                    return tauri::async_runtime::block_on(browser::activity(
                        &profile.home,
                        identity,
                    ))
                    .map(Activity::Profile);
                }
                let response = tauri::async_runtime::block_on(browser::workspace_report(
                    &profile.home,
                    identity,
                    self.client.clone(),
                    route,
                    end,
                ))?;
                return self.parse_report(response, route, end, key);
            }
            vec![profile.login(Some(identity))?]
        };
        for auth in candidates
            .into_iter()
            .filter(|auth| auth.profile_key().as_deref() == Some(identity))
        {
            let response = self.client.fetch_activity(
                route,
                end,
                &auth.access_token,
                auth.account_id
                    .as_deref()
                    .ok_or(CodexError::UnverifiedAccount)?,
            )?;
            if auth.reload()?.profile_key().as_deref() != Some(identity) {
                return Err(CodexError::AccountChanged);
            }
            if response.status != StatusCode::UNAUTHORIZED {
                return self.parse_report(response, route, end, key);
            }
        }
        Err(CodexError::SessionExpired)
    }

    fn parse_report(
        &self,
        response: super::client::UsageResponse,
        route: Route,
        end: NaiveDate,
        key: &str,
    ) -> Result<Activity, CodexError> {
        match response.status {
            StatusCode::UNAUTHORIZED => Err(CodexError::SessionExpired),
            StatusCode::FORBIDDEN => Err(CodexError::AccessDenied),
            StatusCode::NOT_FOUND => Err(CodexError::ReportUnavailable),
            StatusCode::TOO_MANY_REQUESTS => Err(self
                .activity_limits
                .record(key, response.headers.get("retry-after").map(String::as_str))
                .into()),
            status if status.is_success() => match route {
                Route::Profile => ProfileActivity::parse(&response.body).map(Activity::Profile),
                _ => route.parse(&response.body, end).map(Activity::Breakdown),
            },
            status => Err(CodexError::RequestFailed(status.as_u16())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn summaries_expire_by_hour_and_utc_day_and_never_follow_a_switched_login() {
        use ActivityKind::{Models, Tokens};
        let cache = Summaries::default();
        let start = "2026-12-30T22:00:00Z".parse::<DateTime<Utc>>().unwrap();
        let value = ProfileActivity::parse(&json!({"stats":{"lifetime_tokens":32}})).unwrap();
        let result = Ok(Activity::Profile(value));
        cache.remember("codex".into(), "work".into(), Tokens, start, &result);
        assert!(cache
            .get("codex", "work", Tokens, start + Duration::minutes(59))
            .unwrap()
            .is_ok());
        assert!(cache.get("codex", "home", Tokens, start).is_none());
        assert!(cache.get("codex", "work", Models, start).is_none());
        assert!(cache.get("codex@1234abcd", "work", Tokens, start).is_none());
        assert!(cache
            .get("codex", "work", Tokens, start + Duration::hours(1))
            .is_none());

        let late = start + Duration::minutes(119);
        cache.remember("codex".into(), "work".into(), Tokens, late, &result);
        assert!(cache
            .get("codex", "work", Tokens, late + Duration::minutes(1))
            .is_none());
    }

    #[test]
    fn manual_refresh_only_clears_the_selected_card_and_transient_failures_can_retry() {
        use ActivityKind::Models;
        let cache = Summaries::default();
        let now = Utc::now();
        cache.remember(
            "a".into(),
            "work".into(),
            Models,
            now,
            &Err(CodexError::ConnectionFailed),
        );
        assert!(cache.get("a", "work", Models, now).is_none());
        for id in ["a", "b"] {
            cache.remember(
                id.into(),
                "work".into(),
                Models,
                now,
                &Err(CodexError::AccessDenied),
            );
        }
        cache.clear(Some("a"));
        assert!(cache.get("a", "work", Models, now).is_none());
        assert!(matches!(
            cache.get("b", "work", Models, now),
            Some(Err(CodexError::ReportUnavailable))
        ));
        cache.clear(None);
        assert!(cache.get("b", "work", Models, now).is_none());
    }

    #[test]
    fn activity_maps_only_profile_totals_and_observed_days() {
        let cli = json!({"summary":{"lifetimeTokens":123},"dailyUsageBuckets":[
            {"startDate":"2026-05-29","tokens":10},{"startDate":"2026-05-27","tokens":0}
        ],"threadUsage":{"threadId":"private"}});
        let direct = json!({"stats":{"lifetime_tokens":123,"daily_usage_buckets":[
            {"start_date":"2026-05-27","tokens":0},{"start_date":"2026-05-29","tokens":10}
        ]},"email":"private"});
        for source in [cli, direct] {
            let data = ProfileActivity::parse(&source).unwrap();
            assert_eq!(
                serde_json::to_value(data).unwrap(),
                json!({"lifetimeTokens":123,"daily":{"2026-05-27":0,"2026-05-29":10}})
            );
        }
    }

    #[test]
    fn missing_and_contradictory_counts_are_not_zero() {
        for invalid in [
            json!({"summary":{},"dailyUsageBuckets":null}),
            json!({"dailyUsageBuckets":[{"startDate":"2026-02-30","tokens":1}]}),
            json!({"dailyUsageBuckets":[{"startDate":"2026-05-29","tokens":-1}]}),
            json!({"dailyUsageBuckets":[{"startDate":"2026-05-29","tokens":5},{"startDate":"2026-05-29","tokens":6}]}),
        ] {
            assert!(ProfileActivity::parse(&invalid).is_err());
        }
        let summary = ProfileActivity::parse(&json!({"summary":{"lifetimeTokens":0}})).unwrap();
        assert_eq!(summary.lifetime_tokens, Some(0));
        assert!(summary.daily.is_empty());
    }
}
