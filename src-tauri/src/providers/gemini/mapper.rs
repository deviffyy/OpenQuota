use chrono::DateTime;
use serde_json::Value;

use crate::models::{QuotaFormat, QuotaWindow};

pub fn project_id(body: &Value) -> Option<String> {
    let project = body.get("cloudaicompanionProject")?;
    if let Some(text) = project.as_str() {
        return (!text.trim().is_empty()).then(|| text.trim().to_owned());
    }
    project
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub fn map_plan(body: &Value) -> Option<String> {
    let tier = body.get("currentTier")?;
    let name = tier
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let id = tier
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    match (name, id) {
        (Some(name), _) => Some(name.to_owned()),
        (None, Some("free-tier")) => Some("Free".to_owned()),
        (None, Some(id)) => Some(id.replace('-', " ")),
        (None, None) => None,
    }
}

fn quota_kind(model_id: &str) -> (&'static str, &'static str) {
    let lower = model_id.to_ascii_lowercase();
    if lower.contains("flash-lite") || lower.contains("flash_lite") || lower.contains("flashlite") {
        ("geminiFlashLite", "Flash Lite")
    } else if lower.contains("flash") {
        ("geminiFlash", "Gemini Flash")
    } else {
        ("geminiPro", "Gemini Pro")
    }
}

pub fn map_quotas(body: &Value) -> Vec<QuotaWindow> {
    let Some(buckets) = body.get("buckets").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut windows: Vec<QuotaWindow> = Vec::new();
    for bucket in buckets {
        let Some(model_id) = bucket.get("modelId").and_then(Value::as_str) else {
            continue;
        };
        let Some(remaining) = bucket.get("remainingFraction").and_then(Value::as_f64) else {
            continue;
        };
        if !(0.0..=1.0).contains(&remaining) {
            continue;
        }
        let (id, label) = quota_kind(model_id);
        let used_percent = ((1.0 - remaining) * 100.0).round();
        let resets_at = bucket
            .get("resetTime")
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|date| date.with_timezone(&chrono::Utc));
        if let Some(existing) = windows.iter_mut().find(|window| window.id == id) {
            if used_percent > existing.used_percent {
                existing.used_percent = used_percent;
            }
            if let (Some(existing_reset), Some(candidate)) = (existing.resets_at, resets_at) {
                if candidate < existing_reset {
                    existing.resets_at = Some(candidate);
                }
            } else if existing.resets_at.is_none() {
                existing.resets_at = resets_at;
            }
            continue;
        }
        windows.push(QuotaWindow {
            id: id.into(),
            label: label.into(),
            used_percent,
            resets_at,
            period_seconds: 86_400,
            format: QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        });
    }
    windows
}

#[cfg(test)]
mod tests {
    use super::{map_plan, map_quotas, project_id};
    use serde_json::json;

    #[test]
    fn combines_models_into_pro_flash_and_lite_windows() {
        let body = json!({"buckets":[
            {"modelId":"gemini-2.5-pro","remainingFraction":0.5,"resetTime":"2027-01-02T00:00:00Z"},
            {"modelId":"gemini-2.5-pro-preview","remainingFraction":0.25,"resetTime":"2027-01-01T00:00:00Z"},
            {"modelId":"gemini-2.5-flash","remainingFraction":1.0},
            {"modelId":"gemini-2.5-flash-lite","remainingFraction":0.9}
        ]});
        let windows = map_quotas(&body);
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[0].id, "geminiPro");
        assert_eq!(windows[0].used_percent, 75.0);
        assert_eq!(
            windows[0].resets_at.unwrap().to_rfc3339(),
            "2027-01-01T00:00:00+00:00"
        );
        assert_eq!(windows[1].id, "geminiFlash");
        assert_eq!(windows[2].id, "geminiFlashLite");
    }

    #[test]
    fn reads_project_id_and_plan_safely() {
        let body =
            json!({"cloudaicompanionProject":{"id":"proj-2"},"currentTier":{"id":"free-tier"}});
        assert_eq!(project_id(&body).as_deref(), Some("proj-2"));
        assert_eq!(map_plan(&body).as_deref(), Some("Free"));
    }
}
