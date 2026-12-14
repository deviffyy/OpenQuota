use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::models::{QuotaFormat, QuotaWindow};

use super::KimiError;

const WEEKLY_PERIOD_SECONDS: u64 = 7 * 24 * 60 * 60;
const DEFAULT_WINDOW_PERIOD_SECONDS: u64 = 5 * 60 * 60;

#[derive(Debug, PartialEq)]
pub struct KimiMappedUsage {
    pub plan: Option<String>,
    pub quotas: Vec<QuotaWindow>,
}

pub fn map_usage(body: &Value) -> Result<KimiMappedUsage, KimiError> {
    Ok(KimiMappedUsage {
        plan: plan_name(body),
        quotas: map_quotas(body)?,
    })
}

fn plan_name(body: &Value) -> Option<String> {
    let raw = body
        .get("user")?
        .get("membership")?
        .get("level")?
        .as_str()?;
    let stripped = raw.trim().strip_prefix("LEVEL_").unwrap_or(raw).trim();
    if stripped.is_empty() {
        None
    } else {
        Some(title_case(stripped))
    }
}

fn title_case(value: &str) -> String {
    let mut out = String::new();
    let mut new_word = true;
    for ch in value.chars() {
        if ch == '_' {
            new_word = true;
            out.push(' ');
            continue;
        }
        if new_word {
            out.extend(ch.to_uppercase());
            new_word = false;
        } else {
            out.extend(ch.to_lowercase());
        }
    }
    out
}

fn map_quotas(body: &Value) -> Result<Vec<QuotaWindow>, KimiError> {
    let session = body["limits"]
        .as_array()
        .and_then(|limits| {
            limits
                .iter()
                .find(|entry| window_period_seconds(entry) == Some(DEFAULT_WINDOW_PERIOD_SECONDS))
        })
        .map(|entry| &entry["detail"])
        .unwrap_or(&Value::Null);
    let summaries = &body["usages"];
    let quotas: Vec<_> = [
        quota(
            "session",
            "Session",
            DEFAULT_WINDOW_PERIOD_SECONDS,
            session,
            &summaries["limit_5h"],
        ),
        quota(
            "weekly",
            "Weekly",
            WEEKLY_PERIOD_SECONDS,
            &body["usage"],
            &summaries["limit_7d"],
        ),
    ]
    .into_iter()
    .flatten()
    .collect();

    if quotas.is_empty() {
        return Err(KimiError::InvalidResponse);
    }
    Ok(quotas)
}

fn quota(
    id: &str,
    label: &str,
    period_seconds: u64,
    detail: &Value,
    summary: &Value,
) -> Option<QuotaWindow> {
    // Kimi can report a zero summary ratio even when the detailed window is exhausted.
    let used_ratio = counter_ratio(detail).or_else(|| {
        number(summary.get("used_ratio")).filter(|ratio| (0.0..=1.0).contains(ratio))
    })?;
    Some(QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: used_ratio * 100.0,
        resets_at: iso_time(detail.get("resetTime"))
            .or_else(|| iso_time(summary.get("reset_time"))),
        period_seconds,
        format: QuotaFormat::Percent,
        used_value: None,
        limit_value: None,
        unit: None,
        estimated: false,
        source_note: None,
    })
}

fn counter_ratio(detail: &Value) -> Option<f64> {
    let limit = number(detail.get("limit")).filter(|limit| *limit > 0.0)?;
    if let Some(used) = number(detail.get("used")).filter(|used| *used >= 0.0) {
        return Some(used.min(limit) / limit);
    }
    let remaining =
        number(detail.get("remaining")).filter(|value| (0.0..=limit).contains(value))?;
    Some((limit - remaining) / limit)
}

fn window_period_seconds(entry: &Value) -> Option<u64> {
    let window = entry.get("window")?;
    let duration = number(window.get("duration")).filter(|value| *value > 0.0)?;
    let factor = match window.get("timeUnit").and_then(Value::as_str) {
        Some("TIME_UNIT_HOUR") => 3600.0,
        Some("TIME_UNIT_SECOND") => 1.0,
        Some("TIME_UNIT_MINUTE") => 60.0,
        _ => return None,
    };
    Some((duration * factor) as u64)
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        })
        .filter(|value| value.is_finite())
}

fn iso_time(value: Option<&Value>) -> Option<DateTime<Utc>> {
    let text = value?.as_str()?;
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|datetime| datetime.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::{json, Value};

    use super::{map_usage, plan_name, DEFAULT_WINDOW_PERIOD_SECONDS};
    use crate::models::QuotaFormat;

    fn captured() -> Value {
        serde_json::json!({
            "user": {"membership":{"level":"LEVEL_BASIC"}},
            "usage": {"limit":"100","used":"25","resetTime":"2026-08-10T02:17:43.139020Z"},
            "limits": [{"window":{"duration":300,"timeUnit":"TIME_UNIT_MINUTE"},
                        "detail":{"limit":"100","remaining":"80",
                                  "resetTime":"2026-08-07T06:17:43.139020Z"}}],
            "parallel": {"limit":"10"}
        })
    }

    #[test]
    fn captured_payload_maps_usage_window_and_plan() {
        let mapped = map_usage(&captured()).unwrap();

        assert_eq!(mapped.plan.as_deref(), Some("Basic"));
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session", "weekly"]
        );

        let session = &mapped.quotas[0];
        assert_eq!(session.used_percent, 20.0);
        assert_eq!(session.period_seconds, 5 * 60 * 60);

        let weekly = &mapped.quotas[1];
        assert_eq!(weekly.used_percent, 25.0);
        assert_eq!(weekly.format, QuotaFormat::Percent);
        assert_eq!(weekly.used_value, None);
        assert_eq!(weekly.limit_value, None);
        assert_eq!(weekly.unit, None);
        assert_eq!(weekly.period_seconds, 7 * 24 * 60 * 60);
        assert_eq!(
            weekly.resets_at.map(|datetime| datetime.timestamp()),
            Some(
                Utc.with_ymd_and_hms(2026, 8, 10, 2, 17, 43)
                    .single()
                    .unwrap()
                    .timestamp()
            )
        );
    }

    #[test]
    fn weekly_quota_can_stand_alone() {
        let mapped = map_usage(&json!({
            "user": {"membership": {"level": "LEVEL_PRO"}},
            "usage": {"limit": "50", "used": "0", "resetTime": null}
        }))
        .unwrap();

        assert_eq!(mapped.plan.as_deref(), Some("Pro"));
        assert_eq!(mapped.quotas.len(), 1);
        assert_eq!(mapped.quotas[0].id, "weekly");
        assert_eq!(mapped.quotas[0].used_percent, 0.0);
        assert_eq!(mapped.quotas[0].resets_at, None);

        assert!(map_usage(&json!({"limits":[]})).is_err());
    }

    #[test]
    fn exhausted_session_without_remaining_takes_precedence_over_stale_summary() {
        let mapped = map_usage(&json!({
            "limits": [{
                "window": {"duration": 300, "timeUnit": "TIME_UNIT_MINUTE"},
                "detail": {"limit": "100", "used": "100", "resetTime": "2026-09-18T18:33:41Z"}
            }],
            "usages": {
                "limit_5h": {"used_ratio": 0},
                "limit_month_total": {"used_ratio": 0.25}
            }
        }))
        .unwrap();
        assert_eq!(mapped.quotas.len(), 1);
        assert_eq!(mapped.quotas[0].id, "session");
        assert_eq!(mapped.quotas[0].used_percent, 100.0);
        assert!(mapped.quotas[0].resets_at.is_some());
    }

    #[test]
    fn over_limit_counters_stay_exhausted_despite_stale_summary_ratios() {
        let mut body = captured();
        body["usage"]["used"] = json!("101");
        body["limits"][0]["detail"] = json!({"limit":"100","used":"101","remaining":"0"});
        body["usages"] = json!({"limit_5h":{"used_ratio":0},"limit_7d":{"used_ratio":0}});

        let mapped = map_usage(&body).unwrap();
        assert_eq!(mapped.quotas.len(), 2);
        assert_eq!(mapped.quotas[0].used_percent, 100.0);
        assert_eq!(mapped.quotas[1].used_percent, 100.0);
    }

    #[test]
    fn accepts_explicit_window_ratios_when_counts_are_missing() {
        let mapped = map_usage(&json!({"usages":{
            "limit_5h":{"used_ratio":0.25,"reset_time":"2026-08-07T06:17:43Z"},
            "limit_7d":{"used_ratio":"0.5"}
        }}))
        .unwrap();
        assert_eq!(mapped.quotas.len(), 2);
        assert_eq!(mapped.quotas[0].used_percent, 25.0);
        assert_eq!(
            mapped.quotas[0].resets_at.unwrap(),
            Utc.with_ymd_and_hms(2026, 8, 7, 6, 17, 43).unwrap()
        );
        assert_eq!(mapped.quotas[1].used_percent, 50.0);
    }

    #[test]
    fn weekly_remaining_without_used_is_valid_but_zero_limits_are_not() {
        let mut body = captured();
        body["usage"] = json!({"limit":"100","remaining":"100"});
        body["limits"][0]["detail"] = json!({"limit":"0","remaining":"0"});
        let mapped = map_usage(&body).unwrap();
        assert_eq!(mapped.quotas.len(), 1);
        assert_eq!(mapped.quotas[0].id, "weekly");
        assert_eq!(mapped.quotas[0].used_percent, 0.0);

        body["usage"] = json!({"limit":"0","used":"0"});
        body["usages"] = json!({"limit_5h":{"used_ratio":-1},"limit_7d":{"used_ratio":2}});
        assert_eq!(map_usage(&body), Err(super::KimiError::InvalidResponse));
    }

    #[test]
    fn session_quota_selects_the_five_hour_window_regardless_of_order() {
        let mapped = map_usage(&json!({
            "user": {"membership": {"level": "LEVEL_PRO"}},
            "usage": {"limit": "100", "used": "0"},
            "limits": [
                {"window": {"duration": 1, "timeUnit": "TIME_UNIT_HOUR"},
                 "detail": {"limit": "100", "remaining": "0"}},
                {"window": {"duration": 5, "timeUnit": "TIME_UNIT_HOUR"},
                 "detail": {"limit": "100", "remaining": "75"}}
            ]
        }))
        .unwrap();
        let session = mapped
            .quotas
            .iter()
            .find(|quota| quota.id == "session")
            .unwrap();
        assert_eq!(session.used_percent, 25.0);
        assert_eq!(session.period_seconds, DEFAULT_WINDOW_PERIOD_SECONDS);
    }

    #[test]
    fn an_invalid_weekly_section_keeps_a_valid_session_quota() {
        let mut body = captured();
        body["usage"]["used"] = json!("not-a-number");

        let mapped = map_usage(&body).unwrap();
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session"]
        );
    }

    #[test]
    fn an_invalid_session_section_keeps_a_valid_weekly_quota() {
        let mut body = captured();
        body["limits"][0]["detail"]["remaining"] = json!("not-a-number");

        let mapped = map_usage(&body).unwrap();
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["weekly"]
        );
    }

    #[test]
    fn plan_level_is_optional_and_title_cased() {
        assert_eq!(
            plan_name(&json!({"user":{"membership":{"level":"LEVEL_BASIC"}}})).as_deref(),
            Some("Basic")
        );
        assert_eq!(
            plan_name(&json!({"user":{"membership":{"level":"LEVEL_YEARLY_PRO"}}})).as_deref(),
            Some("Yearly Pro")
        );
        assert_eq!(plan_name(&json!({"user":{"membership":{}}})), None);
        assert_eq!(plan_name(&json!({})), None);
    }
}
