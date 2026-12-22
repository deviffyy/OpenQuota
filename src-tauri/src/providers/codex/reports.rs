//! Usage reports for a verified member of a single workspace.
use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Days, NaiveDate, Utc};
use serde::Serialize;
use serde_json::Value;

use super::CodexError::{self, InvalidResponse, ReportUnavailable};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Profile,
    Models,
    Personal,
    Team,
    Enterprise,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Breakdown {
    group: &'static str,
    start: NaiveDate,
    end: NaiveDate,
    days: BTreeMap<NaiveDate, Day>,
}

#[derive(Clone, Debug, Default, Serialize)]
struct Day {
    total: f64,
    // Workspace counts include activity with no per-model breakdown.
    #[serde(rename = "textTokens", skip_serializing_if = "Option::is_none")]
    text_tokens: Option<u64>,
    values: BTreeMap<String, f64>,
    tokens: BTreeMap<String, u64>,
}

impl Route {
    pub(super) fn credits(plan: Option<&str>) -> Result<Self, CodexError> {
        // Only the plan from a live quota reading can select a billing scope.
        match plan.ok_or(ReportUnavailable)?.to_ascii_lowercase().as_str() {
            "free" | "go" | "plus" | "pro 5x" | "pro 20x" | "promax" => Ok(Self::Personal),
            "team"
            | "self serve business prolite"
            | "self serve business usage based"
            | "sci"
            | "sci plus" => Ok(Self::Team),
            "business"
            | "ent26"
            | "hc consumption"
            | "law"
            | "finserv"
            | "enterprise cbp automation"
            | "enterprise cbp usage based"
            | "enterprise"
            | "edu"
            | "edu plus"
            | "edu pro" => Ok(Self::Enterprise),
            _ => Err(ReportUnavailable),
        }
    }

    pub(super) fn path(self, end: NaiveDate) -> String {
        let range = format!("start_date={}&end_date={end}", end - Days::new(29));
        match self {
            Self::Profile => "profiles/me".into(),
            Self::Models => format!(
                "analytics/daily-workspace-usage-counts?{range}&group_by=day&workspace_user=true"
            ),
            Self::Personal => "usage/credit-usage-events".into(),
            Self::Team => {
                format!("usage/daily-workspace-user-token-usage-breakdown?{range}&group_by=day")
            }
            Self::Enterprise => {
                format!("usage/daily-workspace-user-credit-usage?{range}&breakdown=model")
            }
        }
    }

    pub(super) fn parse(self, body: &Value, end: NaiveDate) -> Result<Breakdown, CodexError> {
        if (!body["group_by"].is_null() && body["group_by"] != "day")
            || (self == Self::Enterprise
                && (body["unit"] != "credits" || body["breakdown"] != "model"))
        {
            return Err(ReportUnavailable);
        }
        let start = end - Days::new(29);
        let mut days = BTreeMap::<NaiveDate, Day>::new();
        let mut events = HashMap::new();
        for row in body["data"].as_array().ok_or(InvalidResponse)? {
            let raw = row["date"].as_str().ok_or(InvalidResponse)?;
            let date = raw
                .parse::<NaiveDate>()
                .or_else(|_| {
                    DateTime::parse_from_rfc3339(raw).map(|d| d.with_timezone(&Utc).date_naive())
                })
                .map_err(|_| InvalidResponse)?;
            if !(start..=end).contains(&date) {
                continue;
            }
            if self == Self::Personal {
                let surface = label(&row["product_surface"])?;
                let amount = row["credit_amount"].as_f64().ok_or(InvalidResponse)?;
                if let Some(id) = row["usage_id"].as_str().filter(|id| !id.is_empty()) {
                    let event = (date, surface, amount);
                    if let Some(previous) = events.insert(id, event) {
                        if previous != event {
                            return Err(InvalidResponse);
                        }
                        continue;
                    }
                }
                let day = days.entry(date).or_default();
                day.total = add(day.total, amount)?;
                day.record(surface, amount)?;
                continue;
            }
            let mut day = Day::default();
            match self {
                Self::Models => {
                    day.total = row["totals"]["turns"].as_u64().ok_or(InvalidResponse)? as f64;
                    let tokens = &row["totals"]["text_total_tokens"];
                    if !tokens.is_null() {
                        day.text_tokens = Some(tokens.as_u64().ok_or(InvalidResponse)?);
                    }
                    day.models(row, false)?;
                    if day.values.values().sum::<f64>() > day.total {
                        return Err(InvalidResponse);
                    }
                }
                Self::Team => {
                    // The surface total and per-model charges overlap. Never add the two.
                    for amount in row["premium_usage_values"]["credit_usage_credits"]
                        .as_object()
                        .ok_or(ReportUnavailable)?
                        .values()
                    {
                        day.total = add(day.total, amount.as_f64().ok_or(InvalidResponse)?)?;
                    }
                    day.models(row, true)?;
                }
                Self::Enterprise => {
                    for (model, amount) in row["values"].as_object().ok_or(ReportUnavailable)? {
                        let amount = amount.as_f64().ok_or(InvalidResponse)?;
                        day.total = add(day.total, amount)?;
                        day.record(model, amount)?;
                    }
                }
                _ => return Err(ReportUnavailable),
            }
            if days.insert(date, day).is_some() {
                return Err(InvalidResponse);
            }
        }
        let group = if self == Self::Personal {
            "product"
        } else {
            "model"
        };
        Ok(Breakdown {
            group,
            start,
            end,
            days,
        })
    }
}

fn add(left: f64, right: f64) -> Result<f64, CodexError> {
    let result = left + right;
    result.is_finite().then_some(result).ok_or(InvalidResponse)
}

fn label(value: &Value) -> Result<&str, CodexError> {
    value
        .as_str()
        .filter(|name| !name.trim().is_empty())
        .ok_or(InvalidResponse)
}

impl Day {
    fn record(&mut self, name: &str, amount: f64) -> Result<(), CodexError> {
        if name.trim().is_empty() || name.len() > 128 || name.contains(char::is_control) {
            return Err(InvalidResponse);
        }
        let sum = self.values.entry(name.to_owned()).or_default();
        *sum = add(*sum, amount)?;
        Ok(())
    }

    fn models(&mut self, row: &Value, credits: bool) -> Result<(), CodexError> {
        if row["models"].is_null() {
            return Ok(());
        }
        for model in row["models"].as_array().ok_or(InvalidResponse)? {
            let name = label(&model["model"])?;
            if credits {
                if !model["on_demand_credits"].is_null() {
                    self.record(
                        name,
                        model["on_demand_credits"].as_f64().ok_or(InvalidResponse)?,
                    )?;
                }
                continue;
            }
            let first = !self.values.contains_key(name);
            self.record(name, model["turns"].as_u64().ok_or(InvalidResponse)? as f64)?;
            // A partial token count across speeds would understate a model's usage.
            match model["text_total_tokens"].as_u64() {
                Some(count) if first || self.tokens.contains_key(name) => {
                    let total = self.tokens.entry(name.to_owned()).or_default();
                    *total = total.checked_add(count).ok_or(InvalidResponse)?;
                }
                _ => {
                    self.tokens.remove(name);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(route: Route, body: Value) -> Result<Value, CodexError> {
        let report = route.parse(&body, "2026-07-30".parse().unwrap())?;
        Ok(serde_json::to_value(report).unwrap())
    }

    #[test]
    fn credit_sources_follow_the_live_plan_without_guessing() {
        for (plan, route) in [
            ("Plus", Route::Personal),
            ("Pro 20x", Route::Personal),
            ("Team", Route::Team),
            ("Self Serve Business Prolite", Route::Team),
            ("Business", Route::Enterprise),
            ("Edu Plus", Route::Enterprise),
        ] {
            assert_eq!(Route::credits(Some(plan)).unwrap(), route);
        }
        assert!(Route::credits(None).is_err());
        assert!(Route::credits(Some("future")).is_err());
    }

    #[test]
    fn duplicate_model_speeds_combine_without_inventing_tokens_or_exposing_users() {
        let data = read(
            Route::Models,
            json!({"data":[
                {"date":"2026-06-30","totals":{"turns":55}},
                {"date":"2026-07-01","totals":{"turns":7},"models":[
                    {"model":"first","turns":2,"text_total_tokens":7,"users":1},
                    {"model":"first","turns":1,"text_total_tokens":10,"speed":"fast"},
                    {"model":"second","turns":2,"credits":873}
                ],"clients":[{"client_id":"private"}]},
                {"date":"2026-07-30","totals":{"turns":0}},
                {"date":"2026-07-31","totals":{"turns":2}}
            ]}),
        )
        .unwrap();
        assert_eq!(
            data["days"],
            json!({
                "2026-07-01":{"total":7.0,"values":{"first":3.0,"second":2.0},"tokens":{"first":17}},
                "2026-07-30":{"total":0.0,"values":{},"tokens":{}}
            })
        );
    }

    #[test]
    fn workspace_tokens_use_day_totals_and_preserve_unreported_days() {
        let report = read(
            Route::Models,
            json!({"data":[
                {"date":"2026-07-01", "totals":{"turns":4,"text_total_tokens":1024},
                 "models":[{"model":"one","turns":2,"text_total_tokens":100}]},
                {"date":"2026-07-02", "totals":{"turns":0,"text_total_tokens":0}},
                {"date":"2026-07-03", "totals":{"turns":2,"text_total_tokens":null}},
            ]}),
        )
        .unwrap();
        let days = &report["days"];
        assert_eq!(days["2026-07-01"]["textTokens"], 1024);
        assert_eq!(days["2026-07-01"]["total"], 4.0);
        assert_eq!(days["2026-07-02"]["textTokens"], 0);
        assert!(days["2026-07-03"].get("textTokens").is_none());
        for bad in [json!(-1), json!(1.5), json!("12")] {
            assert!(read(
                Route::Models,
                json!({"data":[{"date":"2026-07-01",
                    "totals":{"turns":4,"text_total_tokens":bad}
                }]})
            )
            .is_err());
        }
    }

    #[test]
    fn personal_events_keep_adjustments_and_only_count_each_id_once() {
        let data = read(Route::Personal, json!({"data":[
            {"date":"2026-05-12","product_surface":"web","credit_amount":85},
            {"date":"2026-07-10T23:59:59Z","product_surface":"cli","credit_amount":2.5,"usage_id":"private"},
            {"date":"2026-07-10","product_surface":"cli","credit_amount":2.5,"usage_id":"private"},
            {"date":"2026-07-10","product_surface":"cli","credit_amount":-0.25}
        ]})).unwrap();
        assert_eq!(
            data["days"],
            json!({"2026-07-10":{"total":2.25,"values":{"cli":2.25},"tokens":{}}})
        );
        assert!(!data.to_string().contains("private"));
    }

    #[test]
    fn paid_credits_stay_separate_from_plan_usage_and_balance() {
        let team = read(Route::Team, json!({"data":[{
            "date":"2026-07-10","premium_usage_values":{"credit_usage_credits":{"cli":2.5,"web":1},"total_usage_credits":{"cli":654}},
            "models":[{"model":"fast","on_demand_credits":2.5,"credits":799}]
        }]})).unwrap();
        assert_eq!(team["days"]["2026-07-10"]["total"], 3.5);
        assert_eq!(team["days"]["2026-07-10"]["values"], json!({"fast":2.5}));
        let workspace = read(
            Route::Enterprise,
            json!({"unit":"credits","breakdown":"model","data":[
            {"date":"2026-07-14","values":{"first":0.75,"second":0.125}}
        ],"series":[{"total":56}]}),
        )
        .unwrap();
        assert_eq!(workspace["days"]["2026-07-14"]["total"], 0.875);
    }

    #[test]
    fn malformed_or_incompatible_data_is_not_a_zero_reading() {
        for (route, body) in [
            (
                Route::Enterprise,
                json!({"unit":"usd","breakdown":"model","data":[]}),
            ),
            (
                Route::Enterprise,
                json!({"unit":"credits","breakdown":"product","data":[]}),
            ),
            (
                Route::Team,
                json!({"data":[{"date":"2026-07-14","models":[]}]}),
            ),
            (
                Route::Models,
                json!({"data":[{"date":"2026-07-14","totals":{"turns":0},"models":[{"model":"m","turns":2}]}]}),
            ),
            (Route::Models, json!({"group_by":"week","data":[]})),
            (
                Route::Models,
                json!({"data":[{"date":"2026-07-14","totals":{"turns":1}},{"date":"2026-07-14","totals":{"turns":1}}]}),
            ),
            (
                Route::Personal,
                json!({"data":[{"date":"2026-07-10","product_surface":"cli","credit_amount":1,"usage_id":"x"},{"date":"2026-07-10","product_surface":"cli","credit_amount":2,"usage_id":"x"}]}),
            ),
            (
                Route::Personal,
                json!({"data":[{"date":"2026-02-30","credit_amount":0}]}),
            ),
        ] {
            assert!(read(route, body).is_err());
        }
    }
}
