use std::collections::HashSet;

use chrono::{DateTime, Datelike, Duration, Months, NaiveDate, Utc};
use serde_json::Value;
use uuid::Uuid;

use super::OpenRouterError;
use crate::models::{MetricValue, MetricValueKind, QuotaFormat, QuotaWindow, ValueMetric};

#[derive(Debug, Default, PartialEq)]
pub struct CreditsMetrics {
    pub quota: Option<QuotaWindow>,
    pub balance: Option<ValueMetric>,
}

#[derive(Debug, Default, PartialEq)]
pub struct KeyMetrics {
    pub plan: Option<String>,
    pub quotas: Vec<QuotaWindow>,
    pub values: Vec<ValueMetric>,
}

pub fn data_object(body: &Value) -> Option<&serde_json::Map<String, Value>> {
    body.get("data")?.as_object()
}

pub fn map_credits(data: &serde_json::Map<String, Value>) -> CreditsMetrics {
    let (Some(total_usage), Some(total_credits)) = (
        number(data.get("total_usage")),
        number(data.get("total_credits")),
    ) else {
        return CreditsMetrics::default();
    };
    let used = total_usage.max(0.0);
    let total = total_credits.max(0.0);
    CreditsMetrics {
        quota: (total > 0.0).then(|| dollars_quota("credits", "Credits", used, total)),
        balance: Some(dollars_value("balance", "Balance", (total - used).max(0.0))),
    }
}

const PERIODS: [(&str, &str, &str); 3] = [
    ("today", "Today", "usage_daily"),
    ("week", "This Week", "usage_weekly"),
    ("month", "This Month", "usage_monthly"),
];

// Only publish complete totals. Key identifiers stay in this refresh and never enter the snapshot.
pub fn workspace_spend(
    mut page: impl FnMut(usize) -> Result<Value, OpenRouterError>,
) -> Result<(Vec<ValueMetric>, Option<Uuid>), OpenRouterError> {
    use OpenRouterError::InvalidResponse;
    const PAGE_SIZE: usize = 100;
    // Bound requests even if the server keeps returning full pages with new identifiers.
    const MAX_PAGES: usize = 50;
    let mut seen = HashSet::new();
    let mut workspace = None;
    let mut totals = [0.0; PERIODS.len()];
    for index in 0..MAX_PAGES {
        let body = page(index * PAGE_SIZE)?;
        let rows = body["data"].as_array().ok_or(InvalidResponse)?;
        if rows.len() > PAGE_SIZE {
            return Err(InvalidResponse);
        }
        for row in rows {
            let hash = row["hash"]
                .as_str()
                .filter(|v| !v.is_empty())
                .ok_or(InvalidResponse)?;
            if !seen.insert(hash.to_owned()) {
                return Err(InvalidResponse);
            }
            let id = row["workspace_id"].as_str().unwrap_or_default();
            if workspace.get_or_insert_with(|| id.to_owned()) != id {
                return Err(InvalidResponse);
            }
            for (sum, (_, _, field)) in totals.iter_mut().zip(PERIODS) {
                *sum += number(row.get(field))
                    .filter(|n| *n >= 0.0)
                    .ok_or(InvalidResponse)?;
                if !sum.is_finite() {
                    return Err(InvalidResponse);
                }
            }
        }
        if rows.len() < PAGE_SIZE {
            let totals = PERIODS
                .into_iter()
                .zip(totals)
                .map(|((id, label, _), sum)| dollars_value(id, label, sum))
                .collect();
            let id = workspace.and_then(|id| id.parse().ok());
            return Ok((totals, id));
        }
    }
    Err(InvalidResponse)
}

// Only the preceding 30 completed UTC days belong to the activity report.
// Reject a mixed or partial response rather than attributing it to this card.
pub fn history(body: &Value, workspace: Uuid, today: NaiveDate) -> Option<Vec<ValueMetric>> {
    let mut yesterday = 0.0;
    let mut total = 0.0;
    for row in body["data"].as_array()? {
        if row["workspace_id"].as_str()?.parse::<Uuid>().ok()? != workspace {
            return None;
        }
        let date = row["date"]
            .as_str()?
            .split(['T', ' '])
            .next()?
            .parse::<NaiveDate>()
            .ok()?;
        let amount = number(row.get("usage")).filter(|v| *v >= 0.0)?;
        match (today - date).num_days() {
            1 => yesterday += amount,
            2..=30 => (),
            _ => return None,
        }
        total += amount;
    }
    total.is_finite().then(|| {
        vec![
            dollars_value("yesterday", "Yesterday", yesterday),
            dollars_value("prior30", "Prior 30 Days", total),
        ]
    })
}

fn reset_window(quota: &mut QuotaWindow, interval: Option<&str>, today: NaiveDate) {
    let (start, end) = match interval {
        Some("daily") => (today, today + Duration::days(1)),
        Some("weekly") => {
            let start = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
            (start, start + Duration::days(7))
        }
        Some("monthly") => {
            let Some(start) = today.with_day(1) else {
                return;
            };
            (start, start + Months::new(1))
        }
        _ => return,
    };
    quota.period_seconds = (end - start).num_seconds() as u64;
    quota.resets_at = end.and_hms_opt(0, 0, 0).map(|time| time.and_utc());
}

pub fn map_key(data: &serde_json::Map<String, Value>, today: NaiveDate) -> KeyMetrics {
    let values = PERIODS
        .into_iter()
        .filter_map(|(id, label, field)| {
            number(data.get(field)).map(|value| dollars_value(id, label, value.max(0.0)))
        })
        .collect();
    let mut quotas = Vec::new();
    if let Some(limit) = number(data.get("limit")).filter(|limit| *limit > 0.0) {
        // Usage may include spend from earlier periods. The reported remainder
        // already reflects the key's reset window and BYOK policy.
        let used = number(data.get("limit_remaining"))
            .map(|left| limit - left)
            .or_else(|| number(data.get("usage")));
        if let Some(used) = used.filter(|v| v.is_finite()) {
            let mut quota = dollars_quota("keyLimit", "Key Limit", used.max(0.0), limit);
            reset_window(
                &mut quota,
                data.get("limit_reset").and_then(Value::as_str),
                today,
            );
            quotas.push(quota);
        }
    }
    if let Some(budget) = data.get("effective_budget") {
        if let (Some(limit), Some(spent)) = (
            number(budget.get("limit_usd")).filter(|v| *v > 0.0),
            number(budget.get("spend_usd")).filter(|v| *v >= 0.0),
        ) {
            let mut quota = dollars_quota("budget", "Effective Budget", spent, limit);
            reset_window(&mut quota, budget["reset_interval"].as_str(), today);
            if let Some(at) = budget["resets_at"]
                .as_str()
                .and_then(|s| s.parse::<DateTime<Utc>>().ok())
            {
                quota.resets_at = Some(at);
            }
            quotas.push(quota);
        }
    }
    if let Some(free) = data.get("free_model_daily_requests") {
        if let (Some(limit), Some(used)) = (
            number(free.get("limit")).filter(|v| *v > 0.0 && v.fract() == 0.0),
            number(free.get("used")).filter(|v| *v >= 0.0 && v.fract() == 0.0),
        ) {
            let mut quota = dollars_quota("freeRequests", "Free Requests", used, limit);
            quota.format = QuotaFormat::Count;
            quota.unit = Some("requests".into());
            reset_window(&mut quota, Some("daily"), today);
            quotas.push(quota);
        }
    }
    let plan = data
        .get("is_free_tier")
        .and_then(Value::as_bool)
        .map(|free| {
            if free {
                "Free tier".to_owned()
            } else {
                "Pay as you go".to_owned()
            }
        });
    KeyMetrics {
        plan,
        quotas,
        values,
    }
}

fn dollars_quota(id: &str, label: &str, used: f64, limit: f64) -> QuotaWindow {
    QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: if limit > 0.0 {
            (used / limit * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        },
        resets_at: None,
        period_seconds: 0,
        format: QuotaFormat::Dollars,
        used_value: Some(used),
        limit_value: Some(limit),
        unit: None,
        estimated: false,
        source_note: None,
    }
}

fn dollars_value(id: &str, label: &str, number: f64) -> ValueMetric {
    ValueMetric {
        id: id.into(),
        label: label.into(),
        values: vec![MetricValue {
            currency: None,
            number,
            kind: MetricValueKind::Dollars,
            label: None,
            estimated: false,
        }],
        expiries_at: Vec::new(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{data_object, map_credits, map_key, workspace_spend, OpenRouterError};

    #[test]
    fn workspace_spend_counts_each_page_once_and_never_publishes_a_partial_total() {
        let row = |i| {
            json!({"hash":format!("key-{i}"),"workspace_id":"work",
            "usage_daily":1,"usage_weekly":2,"usage_monthly":3})
        };
        let full = json!({"data":(0..100).map(row).collect::<Vec<_>>()});
        let (totals, _) = workspace_spend(|offset| match offset {
            0 => Ok(full.clone()),
            100 => Ok(json!({"data":[row(100)]})),
            _ => panic!("unexpected offset"),
        })
        .unwrap();
        assert_eq!(totals[2].values[0].number, 303.0);
        assert!(workspace_spend(|_| Ok(full.clone())).is_err());
        assert!(matches!(
            workspace_spend(|offset| if offset == 0 {
                Ok(full.clone())
            } else {
                Err(OpenRouterError::ConnectionFailed)
            }),
            Err(OpenRouterError::ConnectionFailed)
        ));
        for (field, invalid) in [
            ("workspace_id", json!("other")),
            ("usage_daily", json!(null)),
            ("usage_weekly", json!(-1)),
        ] {
            let mut other = row(1);
            other[field] = invalid;
            assert!(workspace_spend(|_| Ok(json!({"data":[row(0),other]}))).is_err());
        }
        let (empty, id) = workspace_spend(|_| Ok(json!({"data":[]}))).unwrap();
        assert!(id.is_none());
        assert_eq!(empty.len(), 3);
        assert!(empty.iter().all(|m| m.values[0].number == 0.0));
    }

    #[test]
    fn credits_map_to_a_dollar_meter_and_measured_balance() {
        let body = json!({"data":{"total_credits":277.47,"total_usage":178.20}});
        let mapped = map_credits(data_object(&body).unwrap());
        let quota = mapped.quota.unwrap();
        assert_eq!(quota.id, "credits");
        assert_eq!(quota.used_value, Some(178.20));
        assert_eq!(quota.limit_value, Some(277.47));
        assert!((mapped.balance.unwrap().values[0].number - 99.27).abs() < 0.001);
    }

    #[test]
    fn zero_purchased_credits_keep_balance_without_a_fake_meter() {
        let incomplete = json!({"data":{"total_usage":5}});
        assert!(map_credits(data_object(&incomplete).unwrap())
            .balance
            .is_none());
        let body = json!({"data":{"total_credits":0,"total_usage":0}});
        let mapped = map_credits(data_object(&body).unwrap());
        assert!(mapped.quota.is_none());
        assert_eq!(mapped.balance.unwrap().values[0].number, 0.0);
    }

    #[test]
    fn resets_use_utc_calendar_boundaries_and_the_reported_remaining_limit() {
        let data = json!({
            "limit":25,"usage":91,"limit_remaining":19,"limit_reset":"monthly",
            "effective_budget":{"limit_usd":100,"spend_usd":22,"reset_interval":"weekly"},
            "free_model_daily_requests":{"limit":50,"used":9}
        });
        let today = "2024-02-25".parse().unwrap();
        let quotas = map_key(data.as_object().unwrap(), today).quotas;
        assert_eq!(quotas.len(), 3);
        assert_eq!(quotas[0].used_value, Some(6.0));
        assert_eq!(quotas[0].period_seconds, 29 * 86400);
        assert_eq!(
            quotas[0].resets_at,
            Some("2024-03-01T00:00:00Z".parse().unwrap())
        );
        assert_eq!(quotas[1].used_percent, 22.0);
        assert_eq!(quotas[1].period_seconds, 7 * 86400);
        assert_eq!(
            quotas[1].resets_at,
            Some("2024-02-26T00:00:00Z".parse().unwrap())
        );
        assert_eq!(quotas[2].period_seconds, 86400);
        assert_eq!(quotas[2].resets_at, quotas[1].resets_at);
        assert_eq!(quotas[2].unit.as_deref(), Some("requests"));
        assert_eq!(quotas[2].format, super::QuotaFormat::Count);
    }

    #[test]
    fn missing_values_never_invent_a_zero_or_hide_a_valid_budget() {
        let data = json!({
            "limit":25,
            "effective_budget":{"limit_usd":100,"spend_usd":0,"resets_at":"2026-02-04T00:00:00Z"},
            "free_model_daily_requests":{"limit":50,"used":-1}
        });
        let quotas = map_key(data.as_object().unwrap(), "2026-02-02".parse().unwrap()).quotas;
        assert_eq!(quotas.len(), 1);
        assert_eq!(quotas[0].id, "budget");
        assert_eq!(
            quotas[0].resets_at,
            Some("2026-02-04T00:00:00Z".parse().unwrap())
        );
    }

    #[test]
    fn history_counts_completed_days_once_and_rejects_wrong_workspace_or_invalid_rows() {
        let today = "2026-01-01".parse().unwrap();
        let id = uuid::Uuid::new_v4();
        let mut report = json!({"data":[
            {"workspace_id":id.to_string(),"date":"2025-12-31","usage":2.0,"byok_usage_inference":10},
            {"workspace_id":id.to_string(),"date":"2025-12-31 00:00:00","usage":1},
            {"workspace_id":id.to_string(),"date":"2025-12-02","usage":4},
        ]});
        let values = super::history(&report, id, today).unwrap();
        assert_eq!(values[0].values[0].number, 3.0);
        assert_eq!(values[1].values[0].number, 7.0);
        for (field, bad) in [
            ("workspace_id", json!(uuid::Uuid::new_v4().to_string())),
            ("workspace_id", json!(null)),
            ("usage", json!(-0.1)),
            ("date", json!("2026-01-01")),
            ("date", json!("2025-12-01")),
        ] {
            let old = report["data"][2][field].take();
            report["data"][2][field] = bad;
            assert!(super::history(&report, id, today).is_none());
            report["data"][2][field] = old;
        }
    }

    #[test]
    fn key_metadata_maps_period_spend_plan_and_optional_cap() {
        let body = json!({"data":{
            "is_free_tier":false,
            "usage_daily":0,
            "usage_weekly":1.25,
            "usage_monthly":"4.5",
            "usage":2,
            "limit":5
        }});
        let mapped = map_key(data_object(&body).unwrap(), chrono::Utc::now().date_naive());
        assert_eq!(mapped.plan.as_deref(), Some("Pay as you go"));
        assert_eq!(
            mapped
                .values
                .iter()
                .map(|metric| (metric.id.as_str(), metric.values[0].number))
                .collect::<Vec<_>>(),
            [("today", 0.0), ("week", 1.25), ("month", 4.5)]
        );
        assert_eq!(mapped.quotas[0].used_value, Some(2.0));
    }
}
