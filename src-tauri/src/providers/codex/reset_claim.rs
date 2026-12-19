use std::{collections::HashMap, sync::Mutex};

use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{auth::CodexAuthState, browser, client::CodexClient, profiles::CodexProfiles};
use crate::models::{ProviderViewState, SnapshotSource};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResetRequest {
    pub provider_id: String,
    pub refreshed_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub redeem_request_id: String,
}

impl ResetRequest {
    // Consent belongs to the exact live reading in the confirmation dialog.
    // Account identity and the credit ID never come from the webview.
    pub fn matches(&self, state: &ProviderViewState, identity: &str) -> bool {
        if state.source != SnapshotSource::Live
            || state.covered
            || state.refreshing
            || state.stale
            || state.error.is_some()
            || state.snapshot_identity.as_deref() != Some(identity)
            || self.expires_at <= Utc::now()
        {
            return false;
        }
        state.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.provider_id == self.provider_id
                && snapshot.refreshed_at == self.refreshed_at
                && snapshot.value_metrics.iter().any(|metric| {
                    metric.id == "rateLimitResets"
                        && metric.values.first().is_some_and(|v| v.number >= 1.0)
                        && metric
                            .expiries_at
                            .iter()
                            .filter(|expiry| **expiry == self.expires_at)
                            .count()
                            == 1
                })
        })
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ResetClaimOutcome {
    Success,
    NothingToReset,
    NoCredit,
    Failed,
}

pub struct CodexResetClaimService {
    pub(crate) in_flight: tokio::sync::Mutex<()>,
    client: CodexClient,
    matched_credit_ids: Mutex<HashMap<String, MatchedCredit>>,
}

#[derive(Clone)]
struct MatchedCredit {
    identity: String,
    expiry: DateTime<Utc>,
    id: String,
}

impl CodexResetClaimService {
    pub fn new() -> Result<Self, super::CodexError> {
        Ok(Self::with_client(CodexClient::new()?))
    }

    pub(super) fn with_client(client: CodexClient) -> Self {
        Self {
            in_flight: tokio::sync::Mutex::new(()),
            client,
            matched_credit_ids: Mutex::new(HashMap::new()),
        }
    }

    fn selected_credit(
        &self,
        request: &ResetRequest,
        identity: &str,
        body: &Value,
    ) -> Result<String, ResetClaimOutcome> {
        let mut cache = self
            .matched_credit_ids
            .lock()
            .map_err(|_| ResetClaimOutcome::Failed)?;
        let expiry = request.expires_at;
        if let Some(cached) = cache.get(&request.redeem_request_id) {
            return if cached.identity == identity && cached.expiry == expiry {
                Ok(cached.id.clone())
            } else {
                Err(ResetClaimOutcome::Failed)
            };
        }
        let id = credit_id_for_expiry(body, expiry).ok_or(ResetClaimOutcome::NoCredit)?;
        if cache.len() >= 256 {
            cache.retain(|_, credit| credit.expiry > Utc::now());
            if cache.len() >= 256 {
                return Err(ResetClaimOutcome::Failed);
            }
        }
        cache.insert(
            request.redeem_request_id.clone(),
            MatchedCredit {
                identity: identity.to_owned(),
                expiry,
                id: id.clone(),
            },
        );
        Ok(id)
    }

    pub fn claim(
        &self,
        request: &ResetRequest,
        identity: &str,
        profiles: &CodexProfiles,
        still_current: impl Fn() -> bool,
    ) -> ResetClaimOutcome {
        let redeem_request_id = &request.redeem_request_id;
        if redeem_request_id.trim().is_empty()
            || redeem_request_id.len() > 128
            || request.expires_at <= Utc::now()
        {
            return ResetClaimOutcome::Failed;
        }
        let candidates = if request.provider_id == "codex" {
            CodexAuthState::load_candidates()
        } else {
            // A saved account must never fall back to the active CLI login.
            let Ok(profile) = profiles.resolve(&request.provider_id, identity) else {
                return ResetClaimOutcome::Failed;
            };
            if profile.browser {
                return tauri::async_runtime::block_on(browser::claim_reset(
                    &profile.home,
                    identity,
                    redeem_request_id,
                    |credits| self.selected_credit(request, identity, credits),
                    still_current,
                ));
            }
            profile.login(Some(identity)).map(|login| vec![login])
        };
        let Ok(candidates) = candidates else {
            return ResetClaimOutcome::Failed;
        };
        for candidate in candidates
            .into_iter()
            .filter(|c| c.profile_key().as_deref() == Some(identity))
        {
            let Ok(list) = self
                .client
                .fetch_reset_credits(&candidate.access_token, candidate.account_id.as_deref())
            else {
                return ResetClaimOutcome::Failed;
            };
            if matches!(
                list.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) {
                continue;
            }
            if !list.status.is_success() || !list.body.is_object() {
                return ResetClaimOutcome::Failed;
            }
            let credit_id = match self.selected_credit(request, identity, &list.body) {
                Ok(id) => id,
                Err(outcome) => return outcome,
            };
            if !candidate
                .reload()
                .is_ok_and(|current| current.profile_key().as_deref() == Some(identity))
                || !still_current()
            {
                return ResetClaimOutcome::Failed;
            }
            let response = match self.client.consume_reset_credit(
                &candidate.access_token,
                candidate.account_id.as_deref(),
                &credit_id,
                redeem_request_id,
            ) {
                Ok(response) => response,
                Err(_) => {
                    crate::app_error!("provider:codex", "reset claim consume request failed");
                    return ResetClaimOutcome::Failed;
                }
            };
            if matches!(
                response.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) {
                continue;
            }
            let outcome = outcome_from_consume(response.status, &response.body);
            if outcome == ResetClaimOutcome::Failed {
                crate::app_error!(
                    "provider:codex",
                    "reset claim consume returned an unsupported response (HTTP {})",
                    response.status.as_u16()
                );
            }
            return outcome;
        }
        ResetClaimOutcome::Failed
    }
}

fn credit_id_for_expiry(body: &Value, expiry: DateTime<Utc>) -> Option<String> {
    let mut matches = body
        .get("credits")?
        .as_array()?
        .iter()
        .filter_map(|credit| {
            if credit
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|status| status != "available")
            {
                return None;
            }
            if credit
                .get("resetType")
                .is_some_and(|kind| kind != "codexRateLimits")
            {
                return None;
            }
            let candidate = parse_expiry(
                credit
                    .get("expires_at")
                    .or_else(|| credit.get("expiresAt"))?,
            )?;
            (candidate
                .signed_duration_since(expiry)
                .num_milliseconds()
                .abs()
                < 1_000)
                .then(|| {
                    credit
                        .get("id")?
                        .as_str()
                        .filter(|id| !id.trim().is_empty())
                        .map(str::to_owned)
                })?
        });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

fn parse_expiry(value: &Value) -> Option<DateTime<Utc>> {
    if let Some(text) = value.as_str() {
        return DateTime::parse_from_rfc3339(text)
            .ok()
            .map(|date| date.to_utc());
    }
    let seconds = value.as_f64().filter(|value| value.is_finite())?;
    DateTime::from_timestamp_millis((seconds * 1_000.0).round() as i64)
}

fn outcome_from_consume(status: StatusCode, body: &Value) -> ResetClaimOutcome {
    if !status.is_success() {
        return ResetClaimOutcome::Failed;
    }
    match body.get("code").and_then(Value::as_str) {
        Some("reset" | "already_redeemed") => ResetClaimOutcome::Success,
        Some("nothing_to_reset") => ResetClaimOutcome::NothingToReset,
        Some("no_credit") => ResetClaimOutcome::NoCredit,
        _ => ResetClaimOutcome::Failed,
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use reqwest::StatusCode;
    use serde_json::json;

    use super::{credit_id_for_expiry, outcome_from_consume, ResetClaimOutcome};

    #[test]
    fn confirmation_is_bound_to_a_live_member_and_the_exact_visible_credit() {
        use crate::models::{ProviderSnapshot, ProviderViewState, SnapshotSource};
        let now = Utc::now();
        let expiry = now + chrono::Duration::hours(1);
        let mut request = super::ResetRequest {
            provider_id: "codex".into(),
            refreshed_at: now,
            expires_at: expiry,
            redeem_request_id: "request".into(),
        };
        let mut state=ProviderViewState{
            source:SnapshotSource::Live,
            snapshot_identity:Some("member-a".into()),
            snapshot:Some(ProviderSnapshot{
                provider_id:"codex".into(),plan:None,quotas:vec![],status_metrics:vec![],notices:vec![],
                value_metrics:vec![serde_json::from_value(json!({
                    "id":"rateLimitResets","label":"Rate Limit Resets","values":[{"number":1,"kind":"count"}],"expiriesAt":[expiry]
                })).unwrap()],
                usage:Default::default(),warnings:vec![],refreshed_at:now
            }),
            ..Default::default()
        };
        assert!(request.matches(&state, "member-a"));
        assert!(!request.matches(&state, "member-b"));
        request.refreshed_at -= chrono::Duration::seconds(1);
        assert!(!request.matches(&state, "member-a"));
        request.refreshed_at = now;
        request.provider_id = "codex@11112222".into();
        assert!(!request.matches(&state, "member-a"));
        request.provider_id = "codex".into();
        for change in [
            (|s: &mut ProviderViewState| s.covered = true) as fn(&mut ProviderViewState),
            |s| s.source = SnapshotSource::Cache,
            |s| s.stale = true,
            |s| s.refreshing = true,
            |s| s.error = Some("429".into()),
            |s| s.snapshot_identity = None,
            |s| s.snapshot = None,
            |s| s.snapshot.as_mut().unwrap().value_metrics.clear(),
        ] {
            let mut invalid = state.clone();
            change(&mut invalid);
            assert!(!request.matches(&invalid, "member-a"));
        }
        state.snapshot.as_mut().unwrap().value_metrics[0]
            .expiries_at
            .push(expiry);
        assert!(!request.matches(&state, "member-a"));
        request.expires_at = now;
        state.snapshot.as_mut().unwrap().value_metrics[0].expiries_at = vec![now];
        assert!(!request.matches(&state, "member-a"));
    }

    #[test]
    fn retry_cannot_change_the_confirmed_credit_or_member() {
        let service = super::CodexResetClaimService::new().unwrap();
        let _in_flight = service.in_flight.try_lock().unwrap();
        assert!(service.in_flight.try_lock().is_err());
        let expiry = Utc::now() + chrono::Duration::hours(1);
        let mut request = super::ResetRequest {
            provider_id: "codex@11112222".into(),
            refreshed_at: Utc::now(),
            expires_at: expiry,
            redeem_request_id: "same-request".into(),
        };
        let body = |id: &str| json!({"credits":[{"id":id,"status":"available","expiresAt":expiry.timestamp(),"resetType":"codexRateLimits"}]});
        assert_eq!(
            service
                .selected_credit(&request, "work", &body("first"))
                .unwrap(),
            "first"
        );
        assert_eq!(
            service
                .selected_credit(&request, "work", &body("next"))
                .unwrap(),
            "first"
        );
        assert_eq!(
            service.selected_credit(&request, "personal", &body("next")),
            Err(ResetClaimOutcome::Failed)
        );
        request.expires_at += chrono::Duration::minutes(10);
        assert_eq!(
            service.selected_credit(&request, "work", &body("next")),
            Err(ResetClaimOutcome::Failed)
        );
    }

    #[test]
    fn ambiguous_expiries_cannot_select_an_arbitrary_credit() {
        let expiry = Utc::now();
        let body = json!({"credits":[
            {"id":"one","expires_at":expiry.timestamp()},
            {"id":"two","expires_at":expiry.timestamp()}
        ]});
        assert!(credit_id_for_expiry(&body, expiry).is_none());
    }

    #[test]
    fn matches_only_an_available_credit_at_the_selected_expiry() {
        let expiry = Utc.with_ymd_and_hms(2026, 7, 20, 12, 0, 0).unwrap();
        let body = json!({"credits": [
            {"id": "consumed", "status": "consumed", "expires_at": expiry.timestamp()},
            {"id": "chosen", "expires_at": "2026-07-20T12:00:00.500Z"},
            {"id": "later", "status": "available", "expires_at": expiry.timestamp() + 60}
        ]});

        assert_eq!(
            credit_id_for_expiry(&body, expiry).as_deref(),
            Some("chosen")
        );
    }

    #[test]
    fn maps_idempotent_consume_codes_and_rejects_unknown_responses() {
        for code in ["reset", "already_redeemed"] {
            assert_eq!(
                outcome_from_consume(StatusCode::OK, &json!({"code": code})),
                ResetClaimOutcome::Success
            );
        }
        assert_eq!(
            outcome_from_consume(StatusCode::OK, &json!({"code": "nothing_to_reset"})),
            ResetClaimOutcome::NothingToReset
        );
        assert_eq!(
            outcome_from_consume(StatusCode::OK, &json!({"code": "no_credit"})),
            ResetClaimOutcome::NoCredit
        );
        assert_eq!(
            outcome_from_consume(StatusCode::BAD_GATEWAY, &json!({"code": "reset"})),
            ResetClaimOutcome::Failed
        );
    }
}
