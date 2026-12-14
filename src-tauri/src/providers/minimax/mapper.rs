use chrono::DateTime;
use serde_json::Value;

use crate::models::{QuotaFormat, QuotaWindow};

use super::MiniMaxError;

const WEEKLY_PERIOD_SECONDS: u64 = 7 * 24 * 60 * 60;
const DEFAULT_INTERVAL_PERIOD_SECONDS: u64 = 5 * 60 * 60;

fn check_api_status(body: &Value) -> Result<(), MiniMaxError> {
    let Some(base) = body.get("base_resp") else {
        return Ok(());
    };
    let code = &base["status_code"];
    let code = code.as_u64().or_else(|| code.as_str()?.parse().ok());
    match code {
        Some(0) => Ok(()),
        Some(1004 | 1016) => Err(MiniMaxError::InvalidKey),
        Some(1003 | 2057) => Err(MiniMaxError::AccessDenied),
        Some(1002) => Err(MiniMaxError::RateLimited),
        Some(code) => {
            // 2062 can mean either a rate limit or a missing subscription.
            let message = base["status_msg"]
                .as_str()
                .unwrap_or_default()
                .to_ascii_lowercase();
            if message.contains("no token plan") || message.contains("no active m plan") {
                Err(MiniMaxError::NoTokenPlan)
            } else if code == 2062 {
                Err(MiniMaxError::RateLimited)
            } else {
                Err(MiniMaxError::InvalidResponse)
            }
        }
        None => Err(MiniMaxError::InvalidResponse),
    }
}

pub fn map_usage(body: &Value) -> Result<Vec<QuotaWindow>, MiniMaxError> {
    check_api_status(body)?;
    let general = body["model_remains"]
        .as_array()
        .and_then(|models| models.iter().find(|model| model["model_name"] == "general"))
        .ok_or(MiniMaxError::InvalidResponse)?;

    let quotas: Vec<_> = [Window::Interval, Window::Weekly]
        .into_iter()
        .filter_map(|window| quota_from_model(general, window))
        .collect();
    if quotas.is_empty() {
        return Err(MiniMaxError::InvalidResponse);
    }
    Ok(quotas)
}

enum Window {
    Interval,
    Weekly,
}

fn quota_from_model(model: &Value, window: Window) -> Option<QuotaWindow> {
    let (prefix, id, label, start_key, end_key, default_period) = match window {
        Window::Interval => (
            "interval",
            "session",
            "Session",
            "start_time",
            "end_time",
            DEFAULT_INTERVAL_PERIOD_SECONDS,
        ),
        Window::Weekly => (
            "weekly",
            "weekly",
            "Weekly",
            "weekly_start_time",
            "weekly_end_time",
            WEEKLY_PERIOD_SECONDS,
        ),
    };
    let status = number(model.get(format!("current_{prefix}_status")));
    let used_percent = match status {
        Some(3.0) => 0.0,
        Some(2.0) => 100.0,
        _ => usage_percent(model, prefix)?,
    };

    let end = number(model.get(end_key)).filter(|end| *end > 0.0);
    let period_seconds = match (number(model.get(start_key)), end) {
        (Some(start), Some(end)) if end - start >= 1000.0 => ((end - start) / 1000.0) as u64,
        _ => default_period,
    };
    Some(QuotaWindow {
        id: id.into(),
        label: if status == Some(3.0) {
            format!("{label} (Unlimited)")
        } else {
            label.into()
        },
        used_percent,
        resets_at: end.and_then(|ms| DateTime::from_timestamp_millis(ms as i64)),
        period_seconds,
        format: QuotaFormat::Percent,
        used_value: None,
        limit_value: None,
        unit: None,
        estimated: false,
        source_note: None,
    })
}

fn usage_percent(model: &Value, prefix: &str) -> Option<f64> {
    let field = |suffix: &str| model.get(format!("current_{prefix}_{suffix}"));
    let (used, total) = if let Some(used) = field("used_percent") {
        let total = match field("total_percent") {
            Some(total) => percent(total)?,
            None => 100.0,
        };
        (percent(used)?, total)
    } else {
        // Legacy Token Plan responses report remaining percentage points and a weekly multiplier.
        let remaining = percent(field("remaining_percent")?)?;
        let total = match (prefix, model.get("weekly_boost_permille")) {
            ("weekly", Some(boost)) => number(Some(boost))? / 10.0,
            _ => 100.0,
        };
        (total - remaining, total)
    };
    if total <= 0.0 || !(0.0..=total).contains(&used) {
        return None;
    }
    Some(used / total * 100.0)
}

fn percent(value: &Value) -> Option<f64> {
    if let Some(text) = value
        .as_str()
        .and_then(|text| text.trim().strip_suffix('%'))
    {
        return text.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    }
    number(Some(value))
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

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::{json, Value};

    use super::map_usage;
    use crate::providers::minimax::MiniMaxError;

    fn captured() -> Value {
        serde_json::from_str(
            r#"{
            "model_remains":[{
                "start_time":1786060800000,"end_time":1786078800000,
                "remains_time":2185461,
                "current_interval_total_count":0,"current_interval_usage_count":0,
                "model_name":"general",
                "current_weekly_total_count":0,"current_weekly_usage_count":0,
                "weekly_start_time":1785715200000,"weekly_end_time":1786320000000,
                "weekly_remains_time":243385461,
                "current_interval_status":2,"current_interval_remaining_percent":0,
                "current_weekly_status":3,"current_weekly_remaining_percent":100
            }],
            "base_resp":{"status_code":0,"status_msg":"success"}
        }"#,
        )
        .unwrap()
    }

    #[test]
    fn captured_payload_includes_an_unlimited_weekly_window() {
        let mapped = map_usage(&captured()).unwrap();

        assert_eq!(
            mapped
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session", "weekly"]
        );

        let session = &mapped[0];
        assert_eq!(session.used_percent, 100.0);
        assert_eq!(
            session.resets_at,
            Utc.timestamp_millis_opt(1_786_078_800_000).single()
        );
        assert_eq!(session.period_seconds, 5 * 60 * 60);
    }

    #[test]
    fn rejects_payloads_without_the_general_model() {
        assert!(matches!(
            map_usage(&json!({
                "model_remains":[{
                    "model_name":"video","current_weekly_remaining_percent":40,
                    "current_interval_remaining_percent":90,
                    "weekly_start_time":0,"weekly_end_time":604800000,
                    "start_time":0,"end_time":18000000
                }],
                "base_resp":{"status_code":0}
            })),
            Err(MiniMaxError::InvalidResponse)
        ));
    }

    #[test]
    fn independent_windows_preserve_the_usable_quota() {
        let body = json!({"model_remains":[{
            "model_name":"general", "current_weekly_used_percent":"37.5%",
            "current_weekly_total_percent":"150%"
        }]});
        let mapped = map_usage(&body).unwrap();
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].id, "weekly");
        assert_eq!(mapped[0].used_percent, 25.0);
        assert_eq!(mapped[0].period_seconds, 7 * 24 * 60 * 60);

        for invalid in [json!(""), json!("NaN%"), json!("-1%"), json!("0%")] {
            let mapped = map_usage(&json!({"model_remains":[{
                "model_name":"general", "current_interval_used_percent":"40%",
                "current_weekly_used_percent":"0%", "current_weekly_total_percent":invalid
            }]}))
            .unwrap();
            assert_eq!(mapped.len(), 1);
            assert_eq!(mapped[0].id, "session");
            assert_eq!(mapped[0].used_percent, 40.0);
        }
    }

    #[test]
    fn rejects_unusable_percentages_instead_of_reporting_free_quota() {
        for mut model in [
            json!({"current_weekly_remaining_percent":0,"weekly_boost_permille":0}),
            json!({"current_interval_used_percent":"NaN%"}),
            json!({"current_interval_used_percent":"101%"}),
            json!({}),
        ] {
            model["model_name"] = json!("general");
            assert_eq!(
                map_usage(&json!({"model_remains":[model]})),
                Err(MiniMaxError::InvalidResponse)
            );
        }
    }

    #[test]
    fn exhausted_and_unlimited_windows_need_no_percentage() {
        let mapped = map_usage(&json!({"model_remains":[{
            "model_name":"general", "current_interval_status":3, "current_weekly_status":2
        }]}))
        .unwrap();
        assert_eq!(mapped[0].label, "Session (Unlimited)");
        assert_eq!(mapped[1].used_percent, 100.0);
    }

    #[test]
    fn weekly_boost_uses_multiplier_semantics() {
        let mut body = captured();
        body["model_remains"][0]["current_weekly_status"] = json!(1);
        body["model_remains"][0]["weekly_boost_permille"] = json!(1500);
        body["model_remains"][0]["current_weekly_remaining_percent"] = json!(150);
        let mapped = map_usage(&body).unwrap();
        let weekly = mapped.iter().find(|quota| quota.id == "weekly").unwrap();
        assert_eq!(weekly.used_percent, 0.0);
    }

    #[test]
    fn optional_status_fields_do_not_discard_valid_quota_data() {
        let mut body = captured();
        body["model_remains"][0]
            .as_object_mut()
            .unwrap()
            .remove("current_interval_status");
        body["model_remains"][0]
            .as_object_mut()
            .unwrap()
            .remove("current_weekly_status");
        let mapped = map_usage(&body).unwrap();
        assert_eq!(mapped.len(), 2);
        assert!(mapped
            .iter()
            .all(|quota| !quota.label.contains("Unlimited")));
    }

    #[test]
    fn unlimited_windows_are_not_reported_as_unavailable() {
        let mapped = map_usage(&captured()).unwrap();
        assert_eq!(
            mapped
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session", "weekly"]
        );
        let weekly = mapped.iter().find(|quota| quota.id == "weekly").unwrap();
        assert_eq!(weekly.label, "Weekly (Unlimited)");
    }

    #[test]
    fn only_explicit_missing_plan_errors_request_a_subscription() {
        assert!(matches!(
            map_usage(
                &json!({"base_resp":{"status_code":2062,"status_msg":"user has no token plan"}})
            ),
            Err(MiniMaxError::NoTokenPlan)
        ));
        assert!(matches!(
            map_usage(
                &json!({"base_resp":{"status_code":1001,"status_msg":"subscribe to a plan"}})
            ),
            Err(MiniMaxError::InvalidResponse)
        ));
        assert!(matches!(
            map_usage(&json!({"base_resp":{"status_code":500,"status_msg":"internal error"}})),
            Err(MiniMaxError::InvalidResponse)
        ));
        assert!(map_usage(&json!({"base_resp":{"status_code":0}})).is_err());
    }
}
