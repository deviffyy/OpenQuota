use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

use chrono::{TimeZone, Utc};
use tempfile::TempDir;

use super::{
    auth::GrokAuthStore, client::GrokClient, definition, local_usage::GrokLogUsageScanner,
    GrokProvider,
};
use crate::{
    models::{ProviderErrorKind, ProviderSnapshot, StatusTone, UsageHistory, UsagePeriod},
    pricing::PricingStore,
    providers::UsageProvider,
    storage::Storage,
};

const CREDITS: &str = include_str!("fixtures/credits.json");
// Keep the short-lived loopback servers deterministic on heavily loaded Windows runners.
static TEST_SERVER_LOCK: Mutex<()> = Mutex::new(());

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 6, 18, 12, 0, 0).unwrap()
}

fn valid_auth() -> &'static str {
    r#"{
      "https://auth.x.ai::client-id": {
        "key": "old-token",
        "refresh_token": "refresh-token",
        "expires_at": "2027-01-01T00:00:00.000Z",
        "custom_field": "keep"
      }
    }"#
}

fn build_provider(
    directory: &TempDir,
    client: GrokClient,
    auth_json: &str,
    log_path: PathBuf,
) -> (GrokProvider, Arc<Storage>) {
    let auth_path = directory.path().join("auth.json");
    fs::write(&auth_path, auth_json).unwrap();
    let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
    let pricing = Arc::new(
        PricingStore::new_without_refresh_for_test(directory.path().join("pricing")).unwrap(),
    );
    (
        GrokProvider::with_dependencies(
            storage.clone(),
            pricing,
            GrokAuthStore::for_path(auth_path),
            client,
            GrokLogUsageScanner::for_path(log_path),
            now(),
        ),
        storage,
    )
}

fn login_for(subject: &str, version: u32) -> String {
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    let claims =
        serde_json::json!({"sub": subject, "email": "team@example.invalid", "version":version});
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    valid_auth().replace("old-token", &format!("header.{payload}.test"))
}

#[test]
fn linked_profile_requires_one_identifiable_login_and_never_writes_tokens() {
    let server = TestServer::new(1, |request| {
        assert!(request.starts_with("GET /credits "));
        (401, "{}".into())
    });
    let directory = tempfile::tempdir().unwrap();
    let (mut provider, _) = build_provider(
        &directory,
        server.client(),
        valid_auth(),
        directory.path().join("usage.jsonl"),
    );
    assert!(provider.bind().is_err());
    let path = directory.path().join("auth.json");
    fs::write(
        &path,
        login_for("work", 1).replace("auth.x.ai", "other.invalid"),
    )
    .unwrap();
    assert!(provider.bind().is_err());
    fs::write(&path, r#"{"a":{"key":"abc"},"b":{"key":"def"}}"#).unwrap();
    assert!(provider.bind().is_err());
    let login = login_for("work", 1).replace("2027-01-01T00:00", "2026-06-18T12:01");
    fs::write(&path, &login).unwrap();
    provider.bind().unwrap();
    let err = provider.refresh().unwrap_err();
    assert!(err.discards_snapshot());
    assert_eq!(fs::read_to_string(&path).unwrap(), login);
    fs::write(&path, login.replace("12:01", "11:59")).unwrap();
    assert!(provider.refresh().unwrap_err().discards_snapshot());
    fs::write(&path, login_for("personal", 1)).unwrap();
    assert!(provider.refresh().unwrap_err().discards_snapshot());
    server.finish();
}

#[test]
fn local_grok_profile_survives_restart_and_does_not_share_history_with_the_automatic_login() {
    use crate::{
        providers::ProviderRegistry,
        service::ProviderService,
        settings::{ProfileSource, SettingsService},
    };
    let server = TestServer::new(9, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            (200, "{}".into())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("other");
    fs::create_dir_all(home.join("logs")).unwrap();
    let file = home.join("auth.json");
    fs::write(&file, login_for("work", 1)).unwrap();
    fs::write(
        home.join("logs/unified.jsonl"),
        include_str!("fixtures/usage.jsonl"),
    )
    .unwrap();
    let (auto, db) = build_provider(
        &dir,
        server.client(),
        &login_for("work", 2),
        dir.path().join("empty.jsonl"),
    );
    let pricing = auto.pricing.clone();
    let make = || {
        let mut provider =
            GrokProvider::at_root(db.clone(), pricing.clone(), server.client(), &home);
        provider.now = Arc::new(now);
        provider.bind().unwrap();
        Arc::new(provider)
    };
    let mut fallback = crate::providers::opencode::definition();
    fallback.fallback_enabled = true;
    let mut runtimes = ProviderRegistry::from_definitions(vec![fallback])
        .unwrap()
        .snapshot()
        .runtimes();
    runtimes.push(Arc::new(auto));
    let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
    let (settings, _) = SettingsService::new_deferred(db.clone(), registry.clone()).unwrap();
    let settings = Arc::new(settings);
    settings
        .reconcile_provider_credential_state("grok", true, true)
        .unwrap();
    let service = Arc::new(ProviderService::new_with_settings(
        registry.clone(),
        db.clone(),
        settings.clone(),
    ));

    let linked = make();
    let id = linked.provider_id();
    let identity = linked.account_identity().unwrap();
    let initial = linked.refresh_for_service().unwrap();
    assert_eq!(
        initial.account_label.as_deref(),
        Some("team@example.invalid")
    );
    assert_eq!(
        initial.snapshot.usage.today.as_ref().unwrap().tokens,
        2_000_000
    );
    assert!(linked
        .definition()
        .metrics
        .iter()
        .all(|metric| metric.id.starts_with(id)));
    service
        .change_profile(
            id,
            identity,
            Some((
                linked.clone(),
                ProfileSource::Folder(home.to_str().unwrap()),
                initial,
            )),
        )
        .unwrap();
    assert!(settings.enabled_provider_ids().contains(&id.to_owned()));
    let catalog = registry.catalog();
    assert!(catalog.local_profile_ids.iter().any(|value| value == id));
    assert!(!catalog.profile_provider_ids.iter().any(|value| value == id));
    let restored = super::profiles::saved(&db, &pricing)
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(restored.account_identity(), Some(identity));
    let records = format!("{:?}", db.load_provider_account_records("grok").unwrap());
    assert!(!records.contains("header.") && !records.contains("team@example.invalid"));
    let refresh = || tauri::async_runtime::block_on(service.refresh("grok", true));
    assert!(refresh().covered);
    assert!(service.state().providers["grok"].snapshot.is_none());
    fs::write(dir.path().join("auth.json"), login_for("personal", 3)).unwrap();
    assert!(!refresh().covered);
    let state = service.state();
    assert!(state.providers["grok"]
        .snapshot
        .as_ref()
        .unwrap()
        .usage
        .today
        .is_none());
    assert!(state.providers[id]
        .snapshot
        .as_ref()
        .unwrap()
        .usage
        .today
        .is_some());
    assert!(!state.shared_usage.contains_key("grok"));
    fs::write(&file, login_for("work", 4)).unwrap();
    assert_eq!(linked.refresh().unwrap().provider_id, id);
    fs::write(&file, login_for("personal", 5)).unwrap();
    assert!(linked.refresh().unwrap_err().discards_snapshot());
    fs::write(&file, login_for("work", 6)).unwrap();
    let moved = dir.path().join("moved");
    fs::create_dir(&moved).unwrap();
    fs::write(moved.join("auth.json"), login_for("work", 7)).unwrap();
    let mut replacement =
        GrokProvider::at_root(db.clone(), pricing.clone(), server.client(), &moved);
    replacement.now = Arc::new(now);
    replacement.bind().unwrap();
    assert_eq!(replacement.provider_id(), id);
    let reading = replacement.refresh_for_service().unwrap();
    assert!(reading.snapshot.usage.today.is_none());
    service
        .change_profile(
            id,
            identity,
            Some((
                Arc::new(replacement),
                ProfileSource::Folder(moved.to_str().unwrap()),
                reading,
            )),
        )
        .unwrap();
    assert_eq!(
        db.load_provider_account_records("grok")
            .unwrap()
            .iter()
            .find(|(_, saved_id, _)| saved_id == id)
            .map(
                |(_, _, data)| serde_json::from_str::<serde_json::Value>(data).unwrap()
                    ["profileHome"]
                    .clone()
            ),
        Some(serde_json::json!(moved))
    );
    service.change_profile(id, identity, None).unwrap();
    assert!(super::profiles::saved(&db, &pricing).unwrap().is_empty());
    // Only the second read of the same linked profile reuses its plan.
    let requests = server.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /credits "))
            .count(),
        5
    );
    assert_eq!(
        requests
            .iter()
            .filter(|r| r.starts_with("GET /settings "))
            .count(),
        4
    );
    assert_eq!(fs::read_to_string(file).unwrap(), login_for("work", 6));
    assert_eq!(
        fs::read_to_string(moved.join("auth.json")).unwrap(),
        login_for("work", 7)
    );
    assert_eq!(make().provider_id(), id);
    server.finish();
}

#[test]
fn definition_matches_the_complete_default_layout() {
    let definition = definition();
    assert_eq!(definition.id, "grok");
    assert_eq!(
        definition.local_usage_source_note.as_deref(),
        Some("From your Grok logs (estimated)")
    );
    assert_eq!(
        definition
            .metrics
            .iter()
            .map(|metric| metric.id.as_str())
            .collect::<Vec<_>>(),
        [
            "grok.weekly",
            "grok.payAsYouGo",
            "grok.trend",
            "grok.today",
            "grok.yesterday",
            "grok.last30",
        ]
    );
    let weekly = &definition.metrics[0];
    assert_eq!(
        weekly.default_section,
        crate::models::MetricSection::AlwaysVisible
    );
    assert!(!weekly.default_pinned);
    let extra = &definition.metrics[1];
    assert_eq!(
        extra.default_section,
        crate::models::MetricSection::OnDemand
    );
    assert!(!extra.default_pinned);
}

#[test]
fn configured_home_moves_login_history_and_cache_together() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let default = home.join(".grok");
    let custom = home.join("İş hesabı");
    for root in [&default, &custom] {
        fs::create_dir_all(root.join("logs")).unwrap();
    }
    fs::write(default.join("auth.json"), valid_auth()).unwrap();
    fs::write(default.join("logs/unified.jsonl"), "").unwrap();
    fs::write(
        custom.join("auth.json"),
        valid_auth().replace("old-token", "work-token"),
    )
    .unwrap();
    fs::write(
        custom.join("logs/unified.jsonl"),
        include_str!("fixtures/usage.jsonl"),
    )
    .unwrap();

    let storage = Arc::new(Storage::open(&home.join("cache.db")).unwrap());
    let pricing =
        Arc::new(PricingStore::new_without_refresh_for_test(home.join("pricing")).unwrap());
    let server = TestServer::new(6, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            (200, "{}".into())
        }
    });
    for (configured, expected) in [
        (None, None),
        (custom.to_str(), Some(2_000_000)),
        (Some("  "), None),
    ] {
        let (root, scope) = GrokProvider::resolve_root(home, configured);
        let mut provider =
            GrokProvider::at_root(storage.clone(), pricing.clone(), server.client(), &root);
        provider.cache_scope = scope;
        provider.now = Arc::new(now);
        let result = provider.refresh_for_service().unwrap();
        assert_eq!(
            result.snapshot.usage.today.map(|period| period.tokens),
            expected
        );
        assert_eq!(result.cache_identity.is_some(), expected.is_some());
    }
    let auth: Vec<_> = server
        .requests()
        .iter()
        .filter(|request| request.starts_with("GET /credits "))
        .map(|request| header(request, "authorization").unwrap())
        .collect();
    assert_eq!(
        auth,
        ["Bearer old-token", "Bearer work-token", "Bearer old-token"]
    );
    server.finish();
}

#[test]
fn weekly_status_plan_and_local_history_form_one_snapshot() {
    let server = TestServer::new(2, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else if request.starts_with("GET /settings ") {
            (
                200,
                r#"{"subscription_tier_display":"SuperGrok Heavy"}"#.into(),
            )
        } else {
            (404, "{}".into())
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let log_path = directory.path().join("unified.jsonl");
    fs::write(&log_path, include_str!("fixtures/usage.jsonl")).unwrap();
    let (provider, _) = build_provider(&directory, server.client(), valid_auth(), log_path);

    let snapshot = provider.refresh().unwrap();

    assert_eq!(snapshot.plan.as_deref(), Some("SuperGrok Heavy"));
    assert_eq!(snapshot.quotas[0].id, "weekly");
    assert_eq!(snapshot.quotas[0].used_percent, 99.0);
    assert_eq!(snapshot.status_metrics[0].text, "Disabled");
    assert_eq!(snapshot.status_metrics[0].tone, StatusTone::Neutral);
    assert_eq!(snapshot.usage.today.unwrap().tokens, 2_000_000);
    assert!(snapshot.warnings.is_empty());
    server.finish();
}

#[test]
fn changing_login_while_fetching_usage_discards_the_old_result() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("auth.json");
    let server = TestServer::new(2, move |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            fs::write(&path, valid_auth().replace("old-token", "other-user")).unwrap();
            (200, "{}".into())
        }
    });
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        valid_auth(),
        directory.path().join("missing.jsonl"),
    );
    let error = provider.refresh().unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::Authentication);
    assert!(error.discards_snapshot());
    server.finish();
}

#[test]
fn sign_out_during_proactive_refresh_does_not_restore_the_account() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("auth.json");
    let server = TestServer::new(1, move |request| {
        assert!(request.starts_with("POST /token "));
        fs::remove_file(&path).unwrap();
        (
            200,
            r#"{"access_token":"rotated","expires_in":3600}"#.into(),
        )
    });
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        &valid_auth().replace("2027-01-01T00:00", "2026-06-18T12:01"),
        directory.path().join("missing.jsonl"),
    );
    let error = provider.refresh().unwrap_err();
    assert!(!directory.path().join("auth.json").exists());
    assert!(error.discards_snapshot());
    server.finish();
}

#[test]
fn billing_auth_failure_refreshes_once_persists_and_retries() {
    let mut credits_calls = 0;
    let server = TestServer::new(4, move |request| {
        if request.starts_with("GET /credits ") {
            credits_calls += 1;
            if credits_calls == 1 {
                (401, "{}".into())
            } else {
                (200, CREDITS.into())
            }
        } else if request.starts_with("POST /token ") {
            (
                200,
                r#"{
                  "access_token":"new-token",
                  "refresh_token":"new-refresh",
                  "id_token":"new-id",
                  "expires_in":3600
                }"#
                .into(),
            )
        } else if request.starts_with("GET /settings ") {
            (200, r#"{"subscription_tier_display":"Heavy"}"#.into())
        } else {
            (404, "{}".into())
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let auth_path = directory.path().join("auth.json");
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        valid_auth(),
        directory.path().join("missing-log.jsonl"),
    );

    let snapshot = provider.refresh().unwrap();

    assert_eq!(snapshot.quotas[0].used_percent, 99.0);
    let requests = server.requests();
    let credit_auth = requests
        .iter()
        .filter(|request| request.starts_with("GET /credits "))
        .map(|request| header(request, "authorization").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        credit_auth,
        ["Bearer old-token".to_owned(), "Bearer new-token".to_owned()]
    );
    let refresh_request = requests
        .iter()
        .find(|request| request.starts_with("POST /token "))
        .unwrap();
    assert!(refresh_request.contains("client_id=client-id"));
    assert!(refresh_request.contains("refresh_token=refresh-token"));
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(auth_path).unwrap()).unwrap();
    let entry = &saved["https://auth.x.ai::client-id"];
    assert_eq!(entry["key"], "new-token");
    assert_eq!(entry["refresh_token"], "new-refresh");
    assert_eq!(entry["id_token"], "new-id");
    assert_eq!(entry["expires_at"], "2026-06-18T13:00:00.000Z");
    assert_eq!(entry["custom_field"], "keep");
    server.finish();
}

#[test]
fn expired_first_account_does_not_hide_a_usable_second_account() {
    let server = TestServer::new(2, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else if request.starts_with("GET /settings ") {
            (200, "{}".into())
        } else {
            (404, "{}".into())
        }
    });
    let auth = r#"{
      "account-a": {
        "key": "expired",
        "expires_at": "2026-01-01T00:00:00.000Z"
      },
      "account-b": {
        "key": "working",
        "expires_at": "2027-01-01T00:00:00.000Z"
      }
    }"#;
    let directory = tempfile::tempdir().unwrap();
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        auth,
        directory.path().join("missing-log.jsonl"),
    );

    let snapshot = provider.refresh().unwrap();

    assert_eq!(snapshot.provider_id, "grok");
    let request = server
        .requests()
        .into_iter()
        .find(|request| request.starts_with("GET /credits "))
        .unwrap();
    assert_eq!(
        header(&request, "authorization").as_deref(),
        Some("Bearer working")
    );
    server.finish();
}

#[test]
fn monthly_accounts_keep_extra_usage_without_a_fake_weekly_meter() {
    let monthly = CREDITS.replace("USAGE_PERIOD_TYPE_WEEKLY", "USAGE_PERIOD_TYPE_MONTHLY");
    let server = TestServer::new(2, move |request| {
        if request.starts_with("GET /credits ") {
            (200, monthly.clone())
        } else if request.starts_with("GET /settings ") {
            (200, "{}".into())
        } else {
            (404, "{}".into())
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        valid_auth(),
        directory.path().join("missing-log.jsonl"),
    );

    let snapshot = provider.refresh().unwrap();

    assert!(snapshot.quotas.is_empty());
    assert_eq!(snapshot.status_metrics[0].text, "Disabled");
    server.finish();
}

#[test]
fn settings_is_optional_but_billing_failure_or_schema_drift_is_not() {
    let optional = TestServer::new(2, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            (503, "{}".into())
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let (provider, _) = build_provider(
        &directory,
        optional.client(),
        valid_auth(),
        directory.path().join("missing-log.jsonl"),
    );
    assert_eq!(provider.refresh().unwrap().plan, None);
    optional.finish();

    for (status, body, expected_kind) in [
        (503, "{}", ProviderErrorKind::Network),
        (200, r#"{"config":{}}"#, ProviderErrorKind::InvalidResponse),
        (429, "{}", ProviderErrorKind::RateLimited),
    ] {
        let server = TestServer::new(1, move |_| (status, body.into()));
        let directory = tempfile::tempdir().unwrap();
        let (provider, _) = build_provider(
            &directory,
            server.client(),
            valid_auth(),
            directory.path().join("missing-log.jsonl"),
        );
        let error = UsageProvider::refresh(&provider).unwrap_err();
        assert_eq!(error.kind(), expected_kind);
        server.finish();
    }
}

#[test]
fn device_sign_in_verifies_the_selected_account_without_touching_the_cli() {
    let claims: serde_json::Value = serde_json::from_str(&login_for("work", 2)).unwrap();
    let access = claims["https://auth.x.ai::client-id"]["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut pending = true;
    let server = TestServer::new(5, move |request| {
        if request.starts_with("POST /oauth2/device/code ") {
            assert!(request.contains("scope=openid+email+offline_access+grok-cli%3Aaccess"));
            assert!(request.contains(super::auth::DEFAULT_CLIENT_ID));
            return (200, r#"{"device_code":"temporary","user_code":"TEST-CODE","verification_uri":"https://accounts.x.ai/oauth2/device","verification_uri_complete":"https://accounts.x.ai/oauth2/device?user_code=TEST-CODE","interval":1,"expires_in":60}"#.into());
        }
        if request.starts_with("POST /oauth2/token ") {
            assert!(request.contains("device_code=temporary"));
            assert!(request.contains(super::auth::DEFAULT_CLIENT_ID));
            if std::mem::take(&mut pending) {
                return (400, r#"{"error":"authorization_pending"}"#.into());
            }
            return (200, serde_json::json!({"access_token":access, "refresh_token":"rotate","id_token":"private","expires_in":3600}).to_string());
        }
        assert!(header(request, "authorization").unwrap().contains(&access));
        if request.starts_with("GET /credits ") {
            return (200, CREDITS.into());
        }
        (200, "{}".into())
    });
    let session =
        tauri::async_runtime::block_on(super::device::authorize(&server.base, |url, code| {
            code == "TEST-CODE" && url == "https://accounts.x.ai/oauth2/device?user_code=TEST-CODE"
        }))
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let personal = login_for("personal", 1);
    let (mut provider, _) =
        build_provider(&root, server.client(), &personal, root.path().join("log"));
    provider.auth = GrokAuthStore::Pending(session);
    let (linked, reading, saved) = provider.browser_login(None).unwrap();
    assert_eq!(linked.account_identity(), reading.cache_identity.as_deref());
    assert_eq!(reading.snapshot.quotas[0].used_percent, 99.0);
    assert_eq!(
        reading.account_label.as_deref(),
        Some("team@example.invalid")
    );
    assert!(reading.snapshot.usage.today.is_none());
    assert!(saved.contains("rotate") && !saved.contains("private"));
    assert!(!saved.contains("temporary") && !saved.contains("TEST-CODE"));
    assert_eq!(
        fs::read_to_string(root.path().join("auth.json")).unwrap(),
        personal
    );
    server.finish();
}

#[test]
fn a_device_grant_cannot_replace_a_different_user_or_skip_quota_verification() {
    let server = TestServer::new(1, |_| (401, "{}".into()));
    let root = tempfile::tempdir().unwrap();
    let (mut provider, _) = build_provider(
        &root,
        server.client(),
        valid_auth(),
        root.path().join("log"),
    );
    provider.auth = GrokAuthStore::Pending(login_for("different", 2).into());
    let error = provider.browser_login(Some("previous")).err().unwrap();
    assert!(error.contains("same Grok account"));
    let (mut other, _) = build_provider(
        &root,
        server.client(),
        valid_auth(),
        root.path().join("log"),
    );
    other.auth = GrokAuthStore::Pending(login_for("work", 1).into());
    let error = other.browser_login(None).err().unwrap();
    assert!(error.contains("Grok rejected this sign-in"));
    assert!(!error.contains("folder"));
    assert_eq!(server.requests().len(), 1);
    server.finish();
}

#[test]
fn local_scan_failure_keeps_cached_history_and_live_limits() {
    let server = TestServer::new(2, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            (200, "{}".into())
        }
    });
    let directory = tempfile::tempdir().unwrap();
    let bad_log_path = directory.path().join("unified.jsonl");
    fs::create_dir(&bad_log_path).unwrap();
    let (provider, storage) =
        build_provider(&directory, server.client(), valid_auth(), bad_log_path);
    let cached_usage = UsageHistory {
        today: Some(UsagePeriod {
            tokens: 42,
            estimated_cost_usd: Some(0.5),
            cost_estimated: true,
            estimate_complete: true,
            model_breakdown: None,
            unknown_models: Vec::new(),
        }),
        ..UsageHistory::default()
    };
    storage
        .save_snapshot(&ProviderSnapshot {
            provider_id: "grok".into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: cached_usage.clone(),
            warnings: Vec::new(),
            refreshed_at: now(),
        })
        .unwrap();

    let snapshot = provider.refresh().unwrap();

    assert_eq!(snapshot.usage, cached_usage);
    assert_eq!(snapshot.quotas[0].used_percent, 99.0);
    assert_eq!(snapshot.warnings.len(), 1);
    assert!(snapshot.warnings[0].contains("Grok"));
    server.finish();
}

#[test]
fn credential_probe_and_missing_login_are_typed() {
    let server = TestServer::new(0, |_| (500, "{}".into()));
    let directory = tempfile::tempdir().unwrap();
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        valid_auth(),
        directory.path().join("missing-log.jsonl"),
    );
    assert!(provider.has_local_credentials());
    server.finish();

    let server = TestServer::new(0, |_| (500, "{}".into()));
    let directory = tempfile::tempdir().unwrap();
    let (provider, _) = build_provider(
        &directory,
        server.client(),
        r#"{"account":{"refresh_token":"refresh-only"}}"#,
        directory.path().join("missing-log.jsonl"),
    );
    assert!(!provider.has_local_credentials());
    let error = UsageProvider::refresh(&provider).unwrap_err();
    assert_eq!(error.kind(), ProviderErrorKind::Authentication);
    server.finish();
}

struct TestServer {
    base: String,
    requests: Arc<Mutex<Vec<String>>>,
    handle: thread::JoinHandle<usize>,
    expected: usize,
    _guard: MutexGuard<'static, ()>,
}

impl TestServer {
    fn new(
        expected: usize,
        mut handler: impl FnMut(&str) -> (u16, String) + Send + 'static,
    ) -> Self {
        let guard = TEST_SERVER_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let captured = requests.clone();
        let handle = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut handled = 0;
            while handled < expected && Instant::now() < deadline {
                let (mut stream, _) = match listener.accept() {
                    Ok(connection) => connection,
                    Err(_) => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                // Windows can carry the listener's nonblocking mode into the
                // accepted socket. Wait for the whole request, including the form.
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let request = read_request(&mut stream);
                let has_complete_request_line = request
                    .lines()
                    .next()
                    .is_some_and(|line| line.split_whitespace().count() >= 3);
                if !has_complete_request_line {
                    continue;
                }
                captured.lock().unwrap().push(request.clone());
                let (status, body) = handler(&request);
                let response = format!(
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(response.as_bytes()).unwrap();
                handled += 1;
            }
            handled
        });
        Self {
            base: format!("http://{address}"),
            requests,
            handle,
            expected,
            _guard: guard,
        }
    }

    fn client(&self) -> GrokClient {
        GrokClient::for_test(
            &format!("{}/credits", self.base),
            &format!("{}/settings", self.base),
            &format!("{}/token", self.base),
            Duration::from_secs(15),
        )
    }

    fn requests(&self) -> Vec<String> {
        self.requests.lock().unwrap().clone()
    }

    fn finish(self) {
        assert_eq!(self.handle.join().unwrap(), self.expected);
    }
}

fn read_request(stream: &mut impl Read) -> String {
    let mut request = Vec::new();
    loop {
        let mut chunk = [0_u8; 2048];
        let Ok(count) = stream.read(&mut chunk) else {
            break;
        };
        if count == 0 {
            break;
        }
        request.extend_from_slice(&chunk[..count]);
        let text = String::from_utf8_lossy(&request);
        let Some(header_end) = text.find("\r\n\r\n") else {
            continue;
        };
        let content_length = text[..header_end]
            .lines()
            .find_map(|line| {
                line.to_ascii_lowercase()
                    .strip_prefix("content-length: ")
                    .and_then(|value| value.parse::<usize>().ok())
            })
            .unwrap_or(0);
        if request.len() >= header_end + 4 + content_length {
            break;
        }
    }
    String::from_utf8_lossy(&request).into_owned()
}

fn header(request: &str, expected_name: &str) -> Option<String> {
    request.lines().skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.eq_ignore_ascii_case(expected_name)
            .then(|| value.trim().to_owned())
    })
}

#[test]
fn browser_sign_in_binds_one_login_without_copying_private_fields_or_history() {
    let server = TestServer::new(2, |request| {
        if request.starts_with("GET /credits ") {
            (200, CREDITS.into())
        } else {
            (200, "{}".into())
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("unified.jsonl");
    fs::write(&log, include_str!("fixtures/usage.jsonl")).unwrap();
    let login = login_for("work", 1).replace(
        "\"custom_field\"",
        "\"id_token\":\"never-store\",\"custom_field\"",
    );
    let (provider, db) = build_provider(&dir, server.client(), &login, log.clone());
    let pricing = provider.pricing.clone();
    let (linked, reading, secret) = provider.browser_login(None).unwrap();
    assert!(linked.is_browser_profile() && linked.is_local_profile());
    assert_eq!(reading.snapshot.quotas[0].used_percent, 99.0);
    assert!(reading.snapshot.usage.today.is_none());
    assert!(!secret.contains("never-store") && !secret.contains("custom_field"));
    let mut replacement =
        GrokProvider::at_root(db.clone(), pricing.clone(), server.client(), dir.path());
    replacement.now = Arc::new(now);
    fs::write(dir.path().join("auth.json"), login_for("other", 1)).unwrap();
    assert!(replacement
        .browser_login(linked.account_identity())
        .err()
        .unwrap()
        .contains("same Grok account"));
    let id = &reading.snapshot.provider_id;
    let identity = linked.account_identity().unwrap();
    db.save_provider_account_record("grok", identity, id, r#"{"cliLogin":true}"#)
        .unwrap();
    let all = super::profiles::saved(&db, &pricing).unwrap();
    assert_eq!(all.len(), 1);
    assert!(all[0].is_browser_profile());
    assert_eq!(all[0].account_identity(), Some(identity));
    server.finish();
}

#[test]
fn browser_rotation_cannot_revive_sign_out_or_cross_account_boundaries() {
    use crate::providers::api_key::ApiKeyStore;
    for scenario in ["normal", "remove", "change"] {
        let store = ApiKeyStore::in_memory();
        store.save(&login_for("work", 1)).unwrap();
        let vault = store.clone();
        let mut count = 0;
        let server = TestServer::new(if scenario == "normal" { 4 } else { 2 }, move |request| {
            if request.starts_with("GET /credits ") {
                count += 1;
                return if count == 1 {
                    (401, "{}".into())
                } else {
                    (200, CREDITS.into())
                };
            }
            if request.starts_with("POST /token ") {
                if scenario == "remove" {
                    vault.delete().unwrap();
                }
                let subject = if scenario == "change" {
                    "another"
                } else {
                    "work"
                };
                let data: serde_json::Value = serde_json::from_str(&login_for(subject, 2)).unwrap();
                return (200,serde_json::json!({"access_token":data["https://auth.x.ai::client-id"]["key"],"refresh_token":"rotated","id_token":"private","expires_in":3600}).to_string());
            }
            (200, "{}".into())
        });
        let dir = tempfile::tempdir().unwrap();
        let (mut provider, _) = build_provider(
            &dir,
            server.client(),
            &login_for("local", 1),
            dir.path().join("unified.jsonl"),
        );
        provider.auth = GrokAuthStore::Keyring(store.clone());
        provider.log_usage = None;
        provider.bind().unwrap();
        let result = provider.refresh_for_service();
        if scenario == "normal" {
            assert!(result.is_ok());
            let value = store.load().unwrap().unwrap();
            assert!(value.as_str().contains("rotated") && !value.as_str().contains("private"));
        } else {
            assert!(result.err().unwrap().discards_snapshot());
            if scenario == "remove" {
                assert!(store.load().unwrap().is_none())
            } else {
                assert_eq!(
                    store.load().unwrap().unwrap().as_str(),
                    login_for("work", 1).trim()
                );
            }
        }
        assert_eq!(
            fs::read_to_string(dir.path().join("auth.json")).unwrap(),
            login_for("local", 1)
        );
        server.finish();
    }
}
