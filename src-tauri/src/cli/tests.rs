use super::*;
use crate::models::{MetricLayout, MetricSection, ProviderLayout};
use serde_json::json;

fn layout(id: &str) -> ProviderLayout {
    let metrics = ["session", "weekly", "credits", "hidden"]
        .into_iter()
        .map(|metric| MetricLayout {
            id: format!("{id}.{metric}"),
            enabled: metric != "weekly",
            section: MetricSection::AlwaysVisible,
            pinned: false,
        })
        .collect();
    ProviderLayout {
        id: id.into(),
        enabled: true,
        detected: true,
        expanded: true,
        metrics,
    }
}

fn reading(id: &str, now: DateTime<Utc>) -> ProviderSnapshot {
    serde_json::from_value(json!({
    "providerId":id,"plan":"personal@example.invalid","warnings":["secret"], "refreshedAt":now,
    "quotas":[
      {"id":"session","label":"secret-label","usedPercent":42.5,"periodSeconds":18000,"resetsAt":now+chrono::Duration::hours(2),"sourceNote":"secret path","unit":"secret"},
      {"id":"weekly","label":"secret","usedPercent":91,"periodSeconds":604800},
      {"id":"hidden","label":"secret","usedPercent":92,"periodSeconds":300}],
    "valueMetrics":[{"id":"credits","label":"secret","values":[{"kind":"count","number":12,"label":"secret"}],"expiriesAt":[]}],
    "usage":{"today":null,"yesterday":null,"last30Days":null,"daily":[],"unknownModels":["secret model"]}
 })).unwrap()
}

#[test]
fn arguments_are_explicit_and_reject_unsupported_flags() {
    assert_eq!(
        parse(&["usage", "--json", "Codex"]).unwrap(),
        Request {
            family: Some("codex".into()),
            json: true
        }
    );
    assert_eq!(
        parse(&["usage"]).unwrap(),
        Request {
            family: None,
            json: false
        }
    );
    for args in [
        &["usage", "--force"][..],
        &["usage", "invalid"],
        &["usage", "codex", "claude"],
        &["usage", "--json", "--json"],
    ] {
        assert!(parse(args).is_err());
    }
}

#[test]
fn exports_only_selected_known_metrics_and_anonymous_account_numbers() {
    let now = Utc::now();
    let id = "codex@a1234bcd";
    let account = account(
        &layout(id),
        &crate::providers::codex::definition(),
        2,
        Some(reading(id, now)),
        now,
    );
    let report = Report::new(vec![account]);
    let output = serde_json::to_string(&report).unwrap();
    for result in [output.as_str(), &report.text()] {
        for private in ["secret", "personal", "@", "a1234bcd", "weekly", "hidden"] {
            assert!(!result.contains(private));
        }
    }
    let value: serde_json::Value = serde_json::from_str(&output).unwrap();
    let first = &value["accounts"][0];
    assert_eq!(value["schemaVersion"], 1);
    assert_eq!(first["provider"], "codex");
    assert_eq!(first["account"], 2);
    assert_eq!(first["quotas"][0]["usedPercent"], 42.5);
    assert_eq!(first["values"][0]["number"], 12.0);
    assert_eq!(first["stale"], false);
    assert!(report.text().contains("57.5% left"));
}

#[test]
fn expires_windows_and_marks_old_or_mismatched_data_unavailable() {
    let now = Utc::now();
    let provider = crate::providers::codex::definition();
    let layout = layout("codex");
    let old = account(
        &layout,
        &provider,
        1,
        Some(reading("codex", now - chrono::Duration::hours(3))),
        now,
    );
    assert!(old.stale && old.quotas.is_empty());
    assert!(old.refreshed_at.is_some());
    let mismatch = account(
        &layout,
        &provider,
        1,
        Some(reading("codex@badc0ded", now)),
        now,
    );
    assert!(
        mismatch.refreshed_at.is_none() && mismatch.quotas.is_empty() && mismatch.values.is_empty()
    );
}

#[test]
fn opens_an_existing_database_read_only_without_creating_or_mutating_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    assert!(Storage::open_read_only(&path).is_err());
    assert!(!path.exists());
    let storage = Storage::open(&path).unwrap();
    storage.save_settings(&Default::default()).unwrap();
    drop(storage);
    let before = std::fs::read(&path).unwrap();
    let reader = Storage::open_read_only(&path).unwrap();
    assert!(reader.load_settings().unwrap().is_some());
    assert!(reader.save_settings(&Default::default()).is_err());
    drop(reader);
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn saved_api_key_readings_use_only_the_matching_profile_binding() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let storage = Storage::open(&path).unwrap();
    let now = Utc::now();
    for family in ["kimi", "minimax", "zai", "openrouter"] {
        let id = format!("{family}@12345678");
        storage
            .save_settings(&crate::models::AppSettings {
                providers: vec![layout(&id)],
                ..Default::default()
            })
            .unwrap();
        storage
            .save_provider_account_record(family, "current", &id, r#"{"savedKey":true}"#)
            .unwrap();
        let request = parse(&["usage", family, "--json"]).unwrap();
        for identity in ["old", "current"] {
            storage
                .save_snapshot_for_identity(&reading(&id, now), Some(identity))
                .unwrap();
            let report = read(&path, &request, now).unwrap();
            assert_eq!(report.accounts.len(), 1);
            assert_eq!(
                report.accounts[0].refreshed_at.is_some(),
                identity == "current"
            );
        }
    }
}

#[test]
fn saved_accounts_obey_bindings_enabled_order_and_provider_filters() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let now = Utc::now();
    let request = parse(&["usage", "codex", "--json"]).unwrap();
    assert!(read(&path, &request, now).unwrap().accounts.is_empty());
    assert!(!path.exists());
    let storage = Storage::open(&path).unwrap();
    let a = "codex@11111111";
    let b = "codex@22222222";
    let mut disabled = layout("codex@33333333");
    disabled.enabled = false;
    let settings = crate::models::AppSettings {
        providers: vec![layout("openrouter"), layout(b), disabled, layout(a)],
        provider_names: [(a.to_owned(), "secret private account".to_owned())].into(),
        combined_accounts: vec!["codex".into()],
        ..Default::default()
    };
    storage.save_settings(&settings).unwrap();
    let login = r#"{"codexLogin":"login-0123456789abcdef"}"#;
    for (id, key) in [(a, "secret-one"), (b, "secret-two")] {
        storage
            .save_provider_account_record("codex", key, id, login)
            .unwrap();
        storage
            .save_snapshot_for_identity(&reading(id, now), Some(key))
            .unwrap();
    }
    storage
        .save_snapshot_for_identity(&reading(a, now), Some("previous"))
        .unwrap();
    drop(storage);
    let before = std::fs::read(&path).unwrap();
    let report = read(&path, &request, now).unwrap();
    assert_eq!(report.accounts.len(), 2);
    assert_eq!(report.accounts[0].account, 1);
    assert_eq!(report.accounts[0].quotas.len(), 1);
    assert_eq!(report.accounts[1].account, 2);
    assert!(report.accounts[1].refreshed_at.is_none());
    assert!(!serde_json::to_string(&report).unwrap().contains("secret"));
    assert_eq!(std::fs::read(path).unwrap(), before);
}

#[test]
fn one_report_never_mixes_bindings_and_measurements_from_different_commits() {
    use crate::providers::CacheIdentity;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("read.db");
    let writer = Storage::open(&path).unwrap();
    let id = "opencode@11111111";
    let now = Utc::now();
    writer.save_settings(&Default::default()).unwrap();
    writer
        .save_snapshot_for_identity(&reading(id, now), Some("original"))
        .unwrap();
    let reader = Storage::open_read_only(&path).unwrap();
    assert!(reader.load_settings().unwrap().is_some());
    writer
        .save_snapshot_for_identity(&reading(id, now), Some("replacement"))
        .unwrap();
    assert!(reader
        .load_snapshot_for_identity(id, CacheIdentity::Resolved("original"))
        .unwrap()
        .is_some());
    assert!(reader
        .load_snapshot_for_identity(id, CacheIdentity::Resolved("replacement"))
        .unwrap()
        .is_none());
    let next = Storage::open_read_only(&path).unwrap();
    assert!(next
        .load_snapshot_for_identity(id, CacheIdentity::Resolved("replacement"))
        .unwrap()
        .is_some());
}

#[test]
fn unreadable_database_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.db");
    std::fs::write(&path, "not a database").unwrap();
    assert!(read(&path, &parse(&["usage"]).unwrap(), Utc::now()).is_err());
}
