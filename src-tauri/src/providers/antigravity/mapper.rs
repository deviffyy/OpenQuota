use chrono::DateTime;
use serde_json::Value;

use crate::models::{QuotaFormat, QuotaWindow};

pub(super) fn quotas(bytes: &[u8]) -> Option<Vec<QuotaWindow>> {
    let result: Value = serde_json::from_slice(bytes).ok()?;
    if result["status"] != "SUCCESS" || result["command"]["name"] != "usage" {
        return None;
    }
    let groups = result.pointer("/command/data/groups")?.as_array()?;
    let mut windows = Vec::new();
    for group in groups {
        for bucket in group.get("buckets")?.as_array()? {
            let (id, label, window) = match bucket["id"].as_str()? {
                "gemini-5h" => ("geminiPro", "Session", "5h"),
                "gemini-weekly" => ("geminiWeekly", "Weekly", "weekly"),
                "gemini-argon-wtu-weekly" => ("argonWeekly", "Argon Weekly", "weekly"),
                "3p-5h" => ("claude", "Claude", "5h"),
                "3p-weekly" => ("claudeWeekly", "Claude Weekly", "weekly"),
                _ => continue,
            };
            if bucket["disabled"] == true {
                continue;
            }
            let remaining = bucket["remaining_fraction"].as_f64()?;
            if !(0.0..=1.0).contains(&remaining)
                || bucket["window"] != window
                || windows.iter().any(|q: &QuotaWindow| q.id == id)
            {
                return None;
            }
            let resets_at = match bucket["reset_time"].as_str() {
                Some(text) => Some(DateTime::parse_from_rfc3339(text).ok()?.to_utc())
                    .filter(|date| date.timestamp() > 0),
                None => None,
            };
            windows.push(QuotaWindow {
                id: id.into(),
                label: label.into(),
                used_percent: ((1.0 - remaining) * 100.0).round(),
                resets_at,
                period_seconds: if window == "5h" { 5 * 3600 } else { 7 * 86400 },
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            });
        }
    }
    (!windows.is_empty()).then_some(windows)
}

#[cfg(test)]
mod tests {
    use super::quotas;
    use serde_json::json;

    #[test]
    fn maps_separate_cli_windows_and_rejects_empty_or_invalid_results() {
        let mut report = json!({"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"buckets":[
            {"id":"gemini-5h","window":"5h","remaining_fraction":1,"reset_time":"1970-01-01T00:00:00Z"},
            {"id":"gemini-weekly","window":"weekly","remaining_fraction":0.25,"reset_time":"2027-01-01T00:00:00Z"},
            {"id":"3p-5h","disabled":true}, {"id":"future"}
        ]}]}}});
        let read = |input: &serde_json::Value| quotas(&serde_json::to_vec(input).unwrap());
        let windows = read(&report).unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].id, "geminiPro");
        assert!(windows[0].resets_at.is_none());
        assert_eq!(windows[1].used_percent, 75.0);
        assert!(windows[1].resets_at.is_some());
        report["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] = json!(2);
        assert!(read(&report).is_none());
        report["command"]["data"]["groups"] = json!([]);
        assert!(read(&report).is_none());
    }
}
