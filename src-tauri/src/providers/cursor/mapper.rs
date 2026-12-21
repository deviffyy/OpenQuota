use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::{
    models::{MetricValue, MetricValueKind, QuotaFormat, QuotaWindow, UsageHistory, ValueMetric},
    pricing::ModelPricing,
    providers::{cursor::csv::CursorCsvRow, daily_usage::DailyUsageAccumulator},
};

use super::CursorError;

const BILLING_PERIOD_SECONDS: u64 = 30 * 24 * 60 * 60;

#[derive(Debug)]
pub struct CursorMappedUsage {
    pub plan: Option<String>,
    pub quotas: Vec<QuotaWindow>,
    pub value_metrics: Vec<ValueMetric>,
}

#[derive(Debug)]
pub struct PlanUsageFacts {
    enabled: bool,
    has_plan_usage: bool,
    limit: Option<f64>,
    total_percent_used: Option<f64>,
    has_model_pools: bool,
    spend_limit_type: Option<String>,
    pooled_limit: f64,
}

impl PlanUsageFacts {
    pub fn new(usage: &Value) -> Self {
        let plan_usage = usage.get("planUsage").and_then(Value::as_object);
        let spend = usage.get("spendLimitUsage").and_then(Value::as_object);
        Self {
            enabled: usage.get("enabled").and_then(Value::as_bool) != Some(false),
            has_plan_usage: plan_usage.is_some(),
            has_model_pools: plan_usage.is_some_and(|p| {
                let percent = |name: &str| p.get(name).and_then(number);
                match (percent("autoPercentUsed"), percent("apiPercentUsed")) {
                    (Some(auto), Some(api)) => {
                        auto > 0.0 || api > 0.0 || percent("totalSpend") == Some(0.0)
                    }
                    _ => false,
                }
            }),
            limit: plan_usage
                .and_then(|value| value.get("limit"))
                .and_then(number),
            total_percent_used: plan_usage
                .and_then(|value| value.get("totalPercentUsed"))
                .and_then(number),
            spend_limit_type: spend
                .and_then(|value| value.get("limitType"))
                .and_then(Value::as_str)
                .map(str::to_ascii_lowercase),
            pooled_limit: spend
                .and_then(|value| value.get("pooledLimit"))
                .and_then(number)
                .unwrap_or_default(),
        }
    }

    fn plan_usage_unusable(&self) -> bool {
        !self.has_plan_usage || self.limit.is_none()
    }

    fn team_by_shape(&self) -> bool {
        self.spend_limit_type.as_deref() == Some("team") || self.pooled_limit > 0.0
    }

    pub fn should_try_generic_request_fallback(&self) -> bool {
        self.enabled
            && !self.has_model_pools
            && self.has_plan_usage
            && self.limit.is_none()
            && self.total_percent_used.is_none()
    }
}

pub fn request_fallback(
    usage: &Value,
    plan_name: Option<&str>,
    plan_unavailable: bool,
) -> Option<&'static str> {
    let facts = PlanUsageFacts::new(usage);
    if !facts.enabled || facts.has_model_pools {
        return None;
    }
    let plan = plan_name.unwrap_or_default().trim().to_ascii_lowercase();
    if facts.plan_usage_unusable() && plan == "enterprise" {
        return Some("Enterprise usage data unavailable. Try again later.");
    }
    if facts.plan_usage_unusable() && plan == "team" {
        return Some("Team request-based usage data unavailable. Try again later.");
    }
    if facts.plan_usage_unusable()
        && facts.total_percent_used.is_none()
        && plan.is_empty()
        && plan_unavailable
    {
        return Some("Cursor request-based usage data unavailable. Try again later.");
    }
    if facts.team_by_shape() && facts.has_plan_usage && facts.limit.is_none() {
        return Some("Cursor request-based usage data unavailable. Try again later.");
    }
    None
}

// Merged plans have one included pool. The monthly add-on uses a separate
// billing period, and legacy grants and model percentages overlap the pool.
pub fn map_merged_usage(
    usage: &Value,
    plan: Option<&str>,
    balance: Option<&Value>,
    status: Option<&Value>,
) -> Result<CursorMappedUsage, CursorError> {
    if usage["enabled"] == false {
        return Err(CursorError::NoActiveSubscription);
    }
    let used = number(&usage["planUsage"]["totalPercentUsed"])
        .ok_or(CursorError::TotalUsageLimitMissing)?;
    let (end, duration) = billing_cycle(usage);
    let mut quotas = vec![percent_quota("usage", "Total usage", used, end, duration)];
    let mut value_metrics = Vec::new();
    if let Some(balance) = balance.filter(|b| b.is_object()) {
        // A successful empty balance response represents zero prepaid credits.
        let amount = balance.get("usdRemainingCents").map_or(Some(0.0), number);
        if let Some(cents) = amount {
            value_metrics.push(dollar_value("credits", "Credits", cents.max(0.0) / 100.0));
        }
    }
    if let Some(month) = status
        .filter(|s| s.get("availability").is_none_or(|a| a == "available"))
        .and_then(|s| s.get("monthlyUsage"))
        .filter(|m| m.is_object() && m["additionalUsageOff"] != true)
    {
        let spent = number(&month["usedCents"]).unwrap_or_default().max(0.0) / 100.0;
        if month["limitCents"].is_null() {
            value_metrics.push(dollar_value("onDemand", "Extra Usage", spent));
        } else if let Some(cap) = number(&month["limitCents"]).filter(|v| *v > 0.0) {
            let reset = iso_timestamp(&month["resetsAt"]);
            let length = iso_timestamp(&month["periodStart"])
                .zip(reset)
                .filter(|(start, end)| end > start)
                .map(|(start, end)| (end - start).num_seconds() as u64)
                .unwrap_or(BILLING_PERIOD_SECONDS);
            quotas.push(quota(
                "onDemand",
                "Extra Usage",
                spent,
                cap / 100.0,
                QuotaFormat::Dollars,
                reset,
                length,
            ));
        }
    }
    Ok(CursorMappedUsage {
        plan: plan_label(plan),
        quotas,
        value_metrics,
    })
}

pub fn map_live_usage(
    usage: &Value,
    plan_name: Option<&str>,
    credit_grants: Option<&Value>,
    stripe_balance_cents: f64,
) -> Result<CursorMappedUsage, CursorError> {
    let facts = PlanUsageFacts::new(usage);
    let plan_usage = usage.get("planUsage").and_then(Value::as_object);
    if !facts.enabled || plan_usage.is_none() {
        return Err(CursorError::NoActiveSubscription);
    }
    if facts.limit.is_none() && facts.total_percent_used.is_none() && !facts.has_model_pools {
        return Err(CursorError::TotalUsageLimitMissing);
    }
    let plan_usage = plan_usage.expect("checked above");
    let used_cents = plan_usage
        .get("totalSpend")
        .and_then(number)
        .unwrap_or_else(|| {
            facts.limit.unwrap_or_default()
                - plan_usage
                    .get("remaining")
                    .and_then(number)
                    .unwrap_or_default()
        })
        .max(0.0);
    let computed_percent = facts
        .limit
        .filter(|limit| *limit > 0.0)
        .map(|limit| used_cents / limit * 100.0)
        .unwrap_or_default();
    let total_percent = facts.total_percent_used.unwrap_or(computed_percent);
    let (resets_at, period_seconds) = billing_cycle(usage);
    let plan = plan_name.unwrap_or_default().trim().to_ascii_lowercase();
    let team = plan == "team" || facts.team_by_shape();
    let mut quotas = Vec::new();
    if team && !facts.has_model_pools {
        let limit = facts.limit.ok_or_else(|| {
            CursorError::RequestBasedUnavailable(
                "Cursor request-based usage data unavailable. Try again later.".into(),
            )
        })?;
        quotas.push(quota(
            "usage",
            "Total usage",
            used_cents / 100.0,
            limit / 100.0,
            QuotaFormat::Dollars,
            resets_at,
            period_seconds,
        ));
    } else if !team || facts.total_percent_used.is_some() {
        quotas.push(percent_quota(
            "usage",
            "Total usage",
            total_percent,
            resets_at,
            period_seconds,
        ));
    }
    if let Some(used) = plan_usage.get("autoPercentUsed").and_then(number) {
        quotas.push(percent_quota(
            "auto",
            "Auto usage",
            used,
            resets_at,
            period_seconds,
        ));
    }
    if let Some(used) = plan_usage.get("apiPercentUsed").and_then(number) {
        quotas.push(percent_quota(
            "api",
            "API usage",
            used,
            resets_at,
            period_seconds,
        ));
    }

    let mut value_metrics = Vec::new();
    if let Some(spend) = usage.get("spendLimitUsage").and_then(Value::as_object) {
        let personal = spend
            .get("individualLimit")
            .and_then(number)
            .filter(|v| *v > 0.0);
        let pool = spend
            .get("pooledLimit")
            .and_then(number)
            .filter(|v| *v > 0.0);
        // The team total is never a substitute for a personal reading.
        let has_pool = facts.team_by_shape()
            || spend
                .get("pooledUsed")
                .and_then(number)
                .is_some_and(|v| v > 0.0);
        let shared = personal.is_none() && has_pool;
        let label = if shared { "Team Spend" } else { "Extra Usage" };
        let limit = personal.or(pool).unwrap_or_default();
        let (reported, remaining) = if shared {
            ("pooledUsed", "pooledRemaining")
        } else {
            ("individualUsed", "individualRemaining")
        };
        let spent = spend
            .get(reported)
            .and_then(number)
            .filter(|v| *v > 0.0)
            .or_else(|| {
                spend
                    .get(remaining)
                    .and_then(number)
                    .map(|left| (limit - left).max(0.0))
            })
            .or_else(|| {
                if (has_pool && !shared) || pool.is_some() {
                    None
                } else {
                    spend.get("totalSpend").and_then(number)
                }
            })
            .unwrap_or_default();
        if limit > 0.0 {
            quotas.push(quota(
                "onDemand",
                label,
                spent / 100.0,
                limit / 100.0,
                QuotaFormat::Dollars,
                resets_at,
                period_seconds,
            ));
        } else if spent > 0.0 {
            value_metrics.push(dollar_value("onDemand", label, spent / 100.0));
        }
    }
    if let Some(remaining) = credits_remaining(credit_grants, stripe_balance_cents) {
        value_metrics.push(dollar_value("credits", "Credits", remaining / 100.0));
    }

    Ok(CursorMappedUsage {
        plan: plan_label(plan_name),
        quotas,
        value_metrics,
    })
}

pub fn map_request_usage(
    usage: &Value,
    plan_name: Option<&str>,
    unavailable_message: &str,
) -> Result<CursorMappedUsage, CursorError> {
    let gpt4 = usage.get("gpt-4").and_then(Value::as_object);
    let limit = gpt4
        .and_then(|value| value.get("maxRequestUsage"))
        .and_then(number)
        .filter(|limit| *limit > 0.0)
        .ok_or_else(|| CursorError::RequestBasedUnavailable(unavailable_message.into()))?;
    let used = gpt4
        .and_then(|value| value.get("numRequests"))
        .and_then(number)
        .unwrap_or_default();
    let resets_at = usage
        .get("startOfMonth")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.to_utc() + chrono::Duration::seconds(BILLING_PERIOD_SECONDS as i64));
    Ok(CursorMappedUsage {
        plan: plan_label(plan_name),
        quotas: vec![quota(
            "requests",
            "Requests",
            used,
            limit,
            QuotaFormat::Count,
            resets_at,
            BILLING_PERIOD_SECONDS,
        )],
        value_metrics: Vec::new(),
    })
}

pub fn map_summary_usage(
    summary: Option<&Value>,
    request_usage: Option<&Value>,
    plan_name: Option<&str>,
    unavailable_message: &str,
) -> Result<CursorMappedUsage, CursorError> {
    let (resets_at, period_seconds) = summary_billing_cycle(summary, request_usage);
    let mut quotas = Vec::new();
    let mut value_metrics = Vec::new();

    let has_requests = request_usage
        .and_then(|usage| usage.get("gpt-4"))
        .and_then(Value::as_object)
        .and_then(|requests| {
            let limit = requests.get("maxRequestUsage").and_then(number)?;
            if limit <= 0.0 {
                return None;
            }
            let used = requests
                .get("numRequests")
                .and_then(number)
                .or_else(|| requests.get("numRequestsTotal").and_then(number))
                .unwrap_or_default()
                .max(0.0);
            Some((used, limit))
        });
    if let Some((used, limit)) = has_requests {
        for (id, label) in [("usage", "Total usage"), ("requests", "Requests")] {
            quotas.push(quota(
                id,
                label,
                used,
                limit,
                QuotaFormat::Count,
                resets_at,
                period_seconds,
            ));
        }
    } else {
        append_summary_total(summary, resets_at, period_seconds, &mut quotas);
    }

    let plan = summary
        .and_then(|value| value.pointer("/individualUsage/plan"))
        .and_then(Value::as_object);
    for (key, id, label) in [
        ("autoPercentUsed", "auto", "Auto usage"),
        ("apiPercentUsed", "api", "API usage"),
    ] {
        if let Some(used) = plan.and_then(|value| value.get(key)).and_then(number) {
            quotas.push(percent_quota(id, label, used, resets_at, period_seconds));
        }
    }

    let individual = summary.and_then(|value| value.get("individualUsage"));
    let team = summary.and_then(|value| value.get("teamUsage"));
    if !append_on_demand_bucket(
        individual.and_then(|value| value.get("onDemand")),
        "Extra Usage",
        resets_at,
        period_seconds,
        &mut quotas,
        &mut value_metrics,
    ) {
        append_on_demand_bucket(
            team.and_then(|value| value.get("onDemand")),
            "Team Spend",
            resets_at,
            period_seconds,
            &mut quotas,
            &mut value_metrics,
        );
    }

    if quotas.is_empty() && value_metrics.is_empty() {
        return Err(CursorError::RequestBasedUnavailable(
            unavailable_message.into(),
        ));
    }
    let membership = summary
        .and_then(|value| value.get("membershipType"))
        .and_then(Value::as_str);
    Ok(CursorMappedUsage {
        plan: plan_label(plan_name).or_else(|| plan_label(membership)),
        quotas,
        value_metrics,
    })
}

fn append_summary_total(
    summary: Option<&Value>,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
    quotas: &mut Vec<QuotaWindow>,
) {
    let individual = summary.and_then(|value| value.get("individualUsage"));
    let team = summary.and_then(|value| value.get("teamUsage"));
    let team_limit = summary
        .and_then(|value| value.get("limitType"))
        .and_then(Value::as_str)
        .is_some_and(|value| value.eq_ignore_ascii_case("team"));
    if team_limit {
        if let Some((used, limit)) = team
            .and_then(|value| value.get("pooled"))
            .and_then(dollar_meter)
        {
            quotas.push(quota(
                "usage",
                "Total usage",
                used / 100.0,
                limit / 100.0,
                QuotaFormat::Dollars,
                resets_at,
                period_seconds,
            ));
            return;
        }
    }
    if let Some(used) = individual
        .and_then(|value| value.pointer("/plan/totalPercentUsed"))
        .and_then(number)
    {
        quotas.push(percent_quota(
            "usage",
            "Total usage",
            used,
            resets_at,
            period_seconds,
        ));
        return;
    }
    for bucket in [
        individual.and_then(|value| value.get("overall")),
        team.and_then(|value| value.get("pooled")),
    ] {
        if let Some((used, limit)) = bucket.and_then(dollar_meter) {
            quotas.push(quota(
                "usage",
                "Total usage",
                used / 100.0,
                limit / 100.0,
                QuotaFormat::Dollars,
                resets_at,
                period_seconds,
            ));
            return;
        }
    }
}

fn append_on_demand_bucket(
    bucket: Option<&Value>,
    label: &str,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
    quotas: &mut Vec<QuotaWindow>,
    value_metrics: &mut Vec<ValueMetric>,
) -> bool {
    if bucket
        .and_then(|value| value.get("enabled"))
        .and_then(Value::as_bool)
        == Some(false)
    {
        return false;
    }
    if let Some((used, limit)) = bucket.and_then(dollar_meter) {
        quotas.push(quota(
            "onDemand",
            label,
            used / 100.0,
            limit / 100.0,
            QuotaFormat::Dollars,
            resets_at,
            period_seconds,
        ));
        return true;
    }
    if let Some(used) = bucket
        .and_then(|value| value.get("used"))
        .and_then(number)
        .filter(|value| *value > 0.0)
    {
        value_metrics.push(dollar_value("onDemand", label, used / 100.0));
        return true;
    }
    false
}

fn dollar_meter(bucket: &Value) -> Option<(f64, f64)> {
    if bucket.get("enabled").and_then(Value::as_bool) == Some(false) {
        return None;
    }
    let limit = bucket
        .get("limit")
        .and_then(number)
        .filter(|value| *value > 0.0)?;
    let reported = bucket.get("used").and_then(number);
    let remaining = bucket.get("remaining").and_then(number).unwrap_or(limit);
    let inferred = (limit - remaining).max(0.0);
    let used = reported.filter(|value| *value > 0.0).unwrap_or(inferred);
    Some((used.max(0.0), limit))
}

fn summary_billing_cycle(
    summary: Option<&Value>,
    request_usage: Option<&Value>,
) -> (Option<DateTime<Utc>>, u64) {
    let start = summary
        .and_then(|value| value.get("billingCycleStart"))
        .and_then(iso_timestamp);
    let end = summary
        .and_then(|value| value.get("billingCycleEnd"))
        .and_then(iso_timestamp);
    if let Some((start, end)) = start.zip(end).filter(|(start, end)| end > start) {
        return (
            Some(end),
            end.signed_duration_since(start).num_seconds().max(1) as u64,
        );
    }
    let request_start = request_usage
        .and_then(|value| value.get("startOfMonth"))
        .and_then(iso_timestamp);
    (
        request_start.map(|start| start + chrono::Duration::seconds(BILLING_PERIOD_SECONDS as i64)),
        BILLING_PERIOD_SECONDS,
    )
}

fn iso_timestamp(value: &Value) -> Option<DateTime<Utc>> {
    value
        .as_str()
        .map(str::trim)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.to_utc())
}

pub fn stripe_balance_cents(response: Option<&Value>) -> f64 {
    response
        .and_then(|value| value.get("customerBalance"))
        .and_then(number)
        .filter(|balance| *balance < 0.0)
        .map(f64::abs)
        .unwrap_or_default()
}

pub fn usage_history(
    rows: &[CursorCsvRow],
    now: DateTime<Utc>,
    pricing: &ModelPricing,
) -> UsageHistory {
    let mut accumulator = DailyUsageAccumulator::default();
    for row in rows {
        let date = row.date.with_timezone(&chrono::Local).date_naive();
        let tokens = row.tokens.total_tokens();
        match row.estimated_cost_usd {
            Some(cost) => {
                let family = if row.model.trim().is_empty() {
                    "Unattributed".to_owned()
                } else {
                    pricing.display_family(row.model.trim())
                };
                accumulator.add_variant(date, tokens, cost, &family, row.model.trim());
            }
            None if tokens > 0 => accumulator.add_unknown_model(date, &row.model),
            None => {}
        }
    }
    accumulator.build(now, "From your Cursor usage export")
}

fn quota(
    id: &str,
    label: &str,
    used: f64,
    limit: f64,
    format: QuotaFormat,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
) -> QuotaWindow {
    QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: if limit > 0.0 {
            (used / limit * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        },
        resets_at,
        period_seconds,
        format,
        used_value: Some(used),
        limit_value: Some(limit),
        unit: (format == QuotaFormat::Count).then(|| "requests".into()),
        estimated: false,
        source_note: None,
    }
}

fn percent_quota(
    id: &str,
    label: &str,
    used: f64,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
) -> QuotaWindow {
    QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: used.clamp(0.0, 100.0),
        resets_at,
        period_seconds,
        format: QuotaFormat::Percent,
        used_value: None,
        limit_value: None,
        unit: None,
        estimated: false,
        source_note: None,
    }
}

fn dollar_value(id: &str, label: &str, amount: f64) -> ValueMetric {
    ValueMetric {
        id: id.into(),
        label: label.into(),
        values: vec![MetricValue {
            currency: None,
            number: amount,
            kind: MetricValueKind::Dollars,
            label: None,
            estimated: false,
        }],
        expiries_at: Vec::new(),
    }
}

fn credits_remaining(credit_grants: Option<&Value>, stripe: f64) -> Option<f64> {
    let has_grants = credit_grants
        .and_then(|value| value.get("hasCreditGrants"))
        .and_then(Value::as_bool)
        == Some(true);
    let grant_total = if has_grants {
        credit_grants
            .and_then(|value| value.get("totalCents"))
            .and_then(number)
            .unwrap_or_default()
    } else {
        0.0
    };
    let valid_grants = has_grants && grant_total > 0.0;
    let grant_used = if valid_grants {
        credit_grants
            .and_then(|value| value.get("usedCents"))
            .and_then(number)
            .unwrap_or_default()
    } else {
        0.0
    };
    let total = if valid_grants { grant_total } else { 0.0 } + stripe;
    (total > 0.0).then(|| (total - grant_used).max(0.0))
}

fn billing_cycle(usage: &Value) -> (Option<DateTime<Utc>>, u64) {
    let start = usage.get("billingCycleStart").and_then(number);
    let end = usage.get("billingCycleEnd").and_then(number);
    let resets_at = end.and_then(timestamp_millis);
    let duration = start
        .zip(end)
        .filter(|(start, end)| end > start)
        .map(|(start, end)| ((end - start) / 1000.0) as u64)
        .unwrap_or(BILLING_PERIOD_SECONDS);
    (resets_at, duration)
}

fn timestamp_millis(value: f64) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(value as i64)
}

fn plan_label(plan: Option<&str>) -> Option<String> {
    let plan = plan?.trim();
    if plan.is_empty() {
        return None;
    }
    Some(
        plan.split_whitespace()
            .map(|word| {
                let mut chars = word.chars();
                chars
                    .next()
                    .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                    .unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
        .filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::TimeZone;
    use serde_json::json;

    use crate::pricing::{PricingCatalog, PricingSupplement, TokenBreakdown};

    use super::*;

    #[test]
    fn individual_limit_excludes_pooled_spend_and_combines_credits() {
        let usage = json!({
            "enabled": true,
            "billingCycleStart": 1_700_000_000_000_f64,
            "billingCycleEnd": 1_702_592_000_000_f64,
            "planUsage": {"limit": 40000, "remaining": 32000, "totalPercentUsed": 20,
                          "autoPercentUsed": 12, "apiPercentUsed": 4},
            "spendLimitUsage": {"individualLimit": 10000, "individualRemaining": 10000,
                                "individualUsed": 0, "pooledUsed": 2500,"totalSpend":2500}
        });
        let mapped = map_live_usage(
            &usage,
            Some("pro plan"),
            Some(&json!({"hasCreditGrants": true, "totalCents": 2000, "usedCents": 500})),
            1000.0,
        )
        .unwrap();
        assert_eq!(mapped.plan.as_deref(), Some("Pro Plan"));
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["usage", "auto", "api", "onDemand"]
        );
        assert_eq!(mapped.quotas.last().unwrap().used_value, Some(0.0));
        assert_eq!(mapped.value_metrics[0].values[0].number, 25.0);
    }

    #[test]
    fn merged_plans_keep_only_one_weekly_pool_and_a_separate_monthly_budget() {
        let usage = json!({"planUsage":{"totalPercentUsed":14,"autoPercentUsed":14},"billingCycleStart":"1700000000000","billingCycleEnd":"1700604800000"});
        let status = json!({"monthlyUsage":{"periodStart":"2026-02-01T00:00:00Z","resetsAt":"2026-03-01T00:00:00Z","usedCents":"540","limitCents":"750"}});
        let data = map_merged_usage(
            &usage,
            None,
            Some(&json!({"usdRemainingCents":"1800"})),
            Some(&status),
        )
        .unwrap();
        assert_eq!(data.quotas.len(), 2);
        assert_eq!(data.quotas[0].period_seconds, 604800);
        assert_eq!(data.quotas[1].period_seconds, 28 * 86400);
        assert_eq!(data.quotas[1].used_value, Some(5.4));
        assert_eq!(data.value_metrics[0].values[0].number, 18.0);
        let off = map_merged_usage(
            &usage,
            None,
            None,
            Some(&json!({"monthlyUsage":{"additionalUsageOff":true}})),
        )
        .unwrap();
        assert_eq!(off.quotas.len(), 1);
        assert!(off.value_metrics.is_empty());
    }

    #[test]
    fn team_model_pools_do_not_inherit_the_legacy_dollar_allowance() {
        let usage = json!({"planUsage":{"limit":2000,"autoPercentUsed":22,"apiPercentUsed":34}});
        let mapped = map_live_usage(&usage, Some("team"), None, 0.0).unwrap();
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|q| q.id.as_str())
                .collect::<Vec<_>>(),
            ["auto", "api"]
        );
    }

    #[test]
    fn team_total_is_dollars_and_unbounded_on_demand_is_a_value() {
        let usage = json!({
            "enabled": true,
            "planUsage": {"limit": 50000, "totalSpend": 12500},
            "spendLimitUsage": {"limitType": "team", "totalSpend": 4200}
        });
        let mapped = map_live_usage(&usage, Some("team"), None, 0.0).unwrap();
        assert_eq!(mapped.quotas[0].format, QuotaFormat::Dollars);
        assert_eq!(mapped.quotas[0].used_value, Some(125.0));
        assert_eq!(mapped.value_metrics[0].id, "onDemand");
        assert_eq!(mapped.value_metrics[0].values[0].number, 42.0);
        assert_eq!(mapped.value_metrics[0].label, "Team Spend");
    }

    #[test]
    fn request_fallback_maps_counts_and_month_reset() {
        let mapped = map_request_usage(
            &json!({"gpt-4":{"numRequests":120,"maxRequestUsage":500},"startOfMonth":"2026-07-01T00:00:00Z"}),
            Some("enterprise"),
            "unavailable",
        )
        .unwrap();
        assert_eq!(mapped.quotas[0].format, QuotaFormat::Count);
        assert_eq!(mapped.quotas[0].used_value, Some(120.0));
        assert_eq!(mapped.quotas[0].limit_value, Some(500.0));
    }

    #[test]
    fn summary_combines_enterprise_requests_percentages_and_user_on_demand() {
        let summary = json!({
            "billingCycleStart": "2026-07-01T00:00:00Z",
            "billingCycleEnd": "2026-08-01T00:00:00Z",
            "membershipType": "enterprise",
            "limitType": "team",
            "individualUsage": {
                "plan": {"totalPercentUsed": 6.25, "autoPercentUsed": 0, "apiPercentUsed": 6.25},
                "onDemand": {"enabled": true, "used": 0, "limit": 25000, "remaining": 25000}
            },
            "teamUsage": {
                "onDemand": {"enabled": true, "used": 75000, "limit": 600000, "remaining": 525000}
            }
        });
        let request = json!({
            "gpt-4": {"numRequests": 37, "numRequestsTotal": 37, "maxRequestUsage": 750},
            "startOfMonth": "2026-07-01T00:00:00Z"
        });

        let mapped =
            map_summary_usage(Some(&summary), Some(&request), None, "unavailable").unwrap();
        assert_eq!(mapped.plan.as_deref(), Some("Enterprise"));
        assert_eq!(
            mapped
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["usage", "requests", "auto", "api", "onDemand"]
        );
        assert_eq!(mapped.quotas[0].format, QuotaFormat::Count);
        assert_eq!(mapped.quotas[0].used_value, Some(37.0));
        assert_eq!(mapped.quotas[0].limit_value, Some(750.0));
        assert_eq!(mapped.quotas[4].used_value, Some(0.0));
        assert_eq!(mapped.quotas[4].limit_value, Some(250.0));
        assert_eq!(mapped.quotas[4].period_seconds, 31 * 24 * 60 * 60);
    }

    #[test]
    fn summary_uses_team_dollar_buckets_when_individual_values_are_unusable() {
        let summary = json!({
            "limitType": "team",
            "individualUsage": {"onDemand": {"enabled": false, "limit": 0}},
            "teamUsage": {
                "pooled": {"enabled": true, "used": 25000, "limit": 100000, "remaining": 75000},
                "onDemand": {"enabled": true, "used": 10000, "limit": 50000, "remaining": 40000}
            }
        });

        let mapped =
            map_summary_usage(Some(&summary), None, Some("enterprise"), "unavailable").unwrap();
        assert_eq!(mapped.quotas.len(), 2);
        assert_eq!(mapped.quotas[0].id, "usage");
        assert_eq!(mapped.quotas[0].format, QuotaFormat::Dollars);
        assert_eq!(mapped.quotas[0].used_value, Some(250.0));
        assert_eq!(mapped.quotas[0].limit_value, Some(1000.0));
        assert_eq!(mapped.quotas[1].id, "onDemand");
        assert_eq!(mapped.quotas[1].used_value, Some(100.0));
    }

    #[test]
    fn summary_requires_at_least_one_usable_metric() {
        let error = map_summary_usage(
            Some(&json!({"individualUsage":{"plan":{"limit":0}}})),
            Some(&json!({"gpt-4":{"maxRequestUsage":0}})),
            Some("enterprise"),
            "Enterprise usage unavailable",
        )
        .unwrap_err();
        assert!(matches!(
            error,
            CursorError::RequestBasedUnavailable(message)
                if message == "Enterprise usage unavailable"
        ));
    }

    #[test]
    fn fallback_predicates_cover_unknown_plan_and_team_shape() {
        let unusable = json!({"enabled":true,"planUsage":{}});
        assert!(request_fallback(&unusable, None, true).is_some());
        let team = json!({"enabled":true,"planUsage":{},"spendLimitUsage":{"pooledLimit":100}});
        assert!(request_fallback(&team, Some("business"), false).is_some());
        assert!(PlanUsageFacts::new(&unusable).should_try_generic_request_fallback());
    }

    #[test]
    fn csv_history_groups_cursor_variants_and_scopes_unknown_models() {
        let supplement = PricingSupplement::decode(
            br#"{
              "pricing":{"claude-opus-4-8":{"input_per_million":1,"output_per_million":2}},
              "alias_rules":[
                {"pattern":"^claude-opus-4-8-thinking-(?:max|high)$","canonical":"claude-opus-4-8"}
              ]
            }"#,
        )
        .unwrap();
        let pricing = ModelPricing::new(
            supplement,
            PricingCatalog {
                entries: HashMap::new(),
                retrieved_at: None,
            },
            PricingCatalog::default(),
        );
        let now = Utc.with_ymd_and_hms(2026, 7, 15, 12, 0, 0).unwrap();
        let rows = vec![
            CursorCsvRow {
                date: now,
                model: "claude-opus-4-8-thinking-max".into(),
                tokens: TokenBreakdown {
                    input: 300,
                    ..TokenBreakdown::default()
                },
                estimated_cost_usd: Some(3.004),
            },
            CursorCsvRow {
                date: now,
                model: "claude-opus-4-8-thinking-high".into(),
                tokens: TokenBreakdown {
                    input: 100,
                    ..TokenBreakdown::default()
                },
                estimated_cost_usd: Some(1.006),
            },
            CursorCsvRow {
                date: now,
                model: "unknown-cursor-model".into(),
                tokens: TokenBreakdown {
                    input: 50,
                    ..TokenBreakdown::default()
                },
                estimated_cost_usd: None,
            },
        ];

        let history = usage_history(&rows, now, &pricing);
        let today = history.today.unwrap();
        assert_eq!(
            today.tokens, 400,
            "unpriced tokens stay out of coherent totals"
        );
        assert_eq!(today.estimated_cost_usd, Some(4.01));
        assert_eq!(today.unknown_models, ["unknown-cursor-model"]);
        let models = today.model_breakdown.unwrap().models;
        assert_eq!(models[0].model, "claude-opus-4-8");
        assert_eq!(
            models[0]
                .variants
                .as_ref()
                .unwrap()
                .iter()
                .map(|variant| variant.model.as_str())
                .collect::<Vec<_>>(),
            [
                "claude-opus-4-8-thinking-max",
                "claude-opus-4-8-thinking-high"
            ]
        );
    }
}
