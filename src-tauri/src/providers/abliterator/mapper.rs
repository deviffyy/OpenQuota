use std::collections::BTreeMap;

use chrono::{DateTime, Days, Local, Utc};
use serde_json::Value;

use crate::models::{
    DailyUsage, MetricValue, MetricValueKind, ModelUsageBreakdown, ModelUsageEntry, QuotaFormat,
    QuotaWindow, UsageHistory, UsagePeriod, ValueMetric,
};

#[derive(Debug, Default)]
pub struct KeyMetrics {
    pub plan: Option<String>,
    pub quotas: Vec<QuotaWindow>,
    pub values: Vec<ValueMetric>,
}

pub fn object(body: &Value) -> Option<&serde_json::Map<String, Value>> {
    body.get("data")
        .and_then(Value::as_object)
        .or_else(|| body.as_object())
}

fn number(data: &serde_json::Map<String, Value>, field: &str) -> Option<f64> {
    data.get(field)
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .filter(|value| value.is_finite())
}

fn plan_name(raw: &str) -> Option<String> {
    let plan = raw.trim();
    if plan.is_empty() {
        return None;
    }
    Some(match plan.to_ascii_lowercase().as_str() {
        "free" => "Free".into(),
        "developer" => "Developer".into(),
        "pro" => "Pro".into(),
        "scale" => "Scale".into(),
        "scale_plus" | "scaleplus" => "Scale+".into(),
        _ => plan.to_owned(),
    })
}

pub fn map_key(data: &serde_json::Map<String, Value>) -> KeyMetrics {
    let plan = data.get("plan").and_then(Value::as_str).and_then(plan_name);
    let mut values = Vec::new();
    let mut push = |id: &str, label: &str, field: &str| {
        if let Some(value) = number(data, field) {
            values.push(ValueMetric {
                id: id.into(),
                label: label.into(),
                values: vec![MetricValue {
                    number: value.max(0.0),
                    kind: MetricValueKind::Dollars,
                    label: None,
                    estimated: false,
                }],
                expiries_at: Vec::new(),
            });
        }
    };
    push("balance", "Balance", "balance");
    push("creditRemaining", "Credit Left", "credit_remaining");
    push("planCredit", "Plan Credit", "pass_credit");
    push("usage", "Key Spend", "usage");

    let quotas = number(data, "limit")
        .filter(|limit| *limit > 0.0)
        .map(|limit| {
            let used = number(data, "usage").unwrap_or(0.0).max(0.0);
            QuotaWindow {
                id: "keyLimit".into(),
                label: "Key Limit".into(),
                used_percent: (used / limit * 100.0).clamp(0.0, 100.0),
                resets_at: None,
                period_seconds: 0,
                format: QuotaFormat::Dollars,
                used_value: Some(used),
                limit_value: Some(limit),
                unit: None,
                estimated: false,
                source_note: None,
            }
        })
        .into_iter()
        .collect();
    KeyMetrics {
        plan,
        quotas,
        values,
    }
}

#[derive(Debug, Default)]
struct DayAggregate {
    tokens: u64,
    cost: f64,
    models: BTreeMap<String, (u64, f64)>,
}

pub fn map_activity(body: &Value, now: DateTime<Utc>) -> UsageHistory {
    let records = body
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| body.as_array());
    let Some(records) = records else {
        return UsageHistory::default();
    };
    let today = now.with_timezone(&Local).date_naive();
    let last_30_start = today.checked_sub_days(Days::new(30));
    let year_start = today.checked_sub_days(Days::new(365));
    let mut days: BTreeMap<chrono::NaiveDate, DayAggregate> = BTreeMap::new();
    for record in records {
        let Some(created_at) = record
            .get("created_at")
            .or_else(|| record.get("createdAt"))
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        else {
            continue;
        };
        let cost = record
            .get("cost")
            .and_then(Value::as_f64)
            .filter(|value| value.is_finite())
            .unwrap_or(0.0)
            .max(0.0);
        let prompt = record
            .get("prompt_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = record
            .get("completion_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let tokens = prompt.saturating_add(completion);
        if tokens == 0 && cost <= 0.0 {
            continue;
        }
        let date = created_at.with_timezone(&Local).date_naive();
        let day = days.entry(date).or_default();
        day.tokens = day.tokens.saturating_add(tokens);
        day.cost += cost;
        let model = record
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("Abliterator");
        let entry = day.models.entry(model.to_owned()).or_default();
        entry.0 = entry.0.saturating_add(tokens);
        entry.1 += cost;
    }
    if days.is_empty() {
        return UsageHistory::default();
    }
    let daily = days
        .iter()
        .rev()
        .map(|(date, day)| DailyUsage {
            date: date.to_string(),
            tokens: day.tokens,
            estimated_cost_usd: Some(day.cost),
            estimate_complete: true,
        })
        .collect();
    let period_for = |filter: &dyn Fn(chrono::NaiveDate) -> bool| -> Option<UsagePeriod> {
        let mut tokens = 0u64;
        let mut cost = 0.0;
        let mut models: BTreeMap<String, (u64, f64)> = BTreeMap::new();
        let mut any = false;
        for (date, day) in &days {
            if !filter(*date) {
                continue;
            }
            any = true;
            tokens = tokens.saturating_add(day.tokens);
            cost += day.cost;
            for (model, (model_tokens, model_cost)) in &day.models {
                let entry = models.entry(model.clone()).or_default();
                entry.0 = entry.0.saturating_add(*model_tokens);
                entry.1 += *model_cost;
            }
        }
        any.then(|| UsagePeriod {
            tokens,
            estimated_cost_usd: Some(cost),
            cost_estimated: false,
            estimate_complete: true,
            model_breakdown: Some(ModelUsageBreakdown {
                models: models
                    .into_iter()
                    .map(|(model, (total_tokens, cost_usd))| ModelUsageEntry {
                        model,
                        total_tokens,
                        cost_usd: Some(cost_usd),
                        variants: None,
                    })
                    .collect(),
                source_note: "From Abliterator activity".into(),
            }),
            unknown_models: Vec::new(),
        })
    };
    let yesterday = today.checked_sub_days(Days::new(1));
    UsageHistory {
        today: period_for(&|date| date == today),
        yesterday: yesterday.and_then(|date| period_for(&|candidate| candidate == date)),
        last_30_days: period_for(&|date| last_30_start.is_none_or(|start| date >= start)),
        last_year: period_for(&|date| year_start.is_none_or(|start| date >= start)),
        daily,
        unknown_models: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::json;

    use super::{map_activity, map_key, object};

    #[test]
    fn maps_key_balance_plan_credit_and_spend_limit() {
        let body = json!({"data":{
            "plan":"scale_plus","balance":12.5,"credit_remaining":42.5,
            "pass_credit":30,"usage":7.5,"limit":20
        }});
        let mapped = map_key(object(&body).unwrap());
        assert_eq!(mapped.plan.as_deref(), Some("Scale+"));
        assert_eq!(mapped.values.len(), 4);
        assert_eq!(mapped.quotas[0].id, "keyLimit");
        assert_eq!(mapped.quotas[0].used_value, Some(7.5));
    }

    #[test]
    fn aggregates_recent_activity_into_daily_spend() {
        let now = Utc.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap();
        let body = json!({"data":[
            {"created_at":"2026-12-17T10:00:00Z","prompt_tokens":1000,"completion_tokens":500,"cost":0.01,"model":"deepseek"},
            {"created_at":"2026-12-17T11:00:00Z","prompt_tokens":2000,"completion_tokens":1000,"cost":0.02,"model":"deepseek"},
            {"created_at":"2026-12-10T11:00:00Z","prompt_tokens":100,"completion_tokens":50,"cost":0.005,"model":"kimi"}
        ]});
        let history = map_activity(&body, now);
        assert_eq!(history.today.as_ref().unwrap().tokens, 4500);
        assert!((history.today.as_ref().unwrap().estimated_cost_usd.unwrap() - 0.03).abs() < 1e-9);
        assert!(history.last_30_days.is_some());
        assert_eq!(history.daily.len(), 2);
    }
}
