use super::super::{
    accounts::Profile,
    organization::{filter_billing, Organization},
};
use super::{
    business_body, org_summary, route, routed_provider, usage_sequence_server, CopilotClient,
    TestServer,
};
use crate::{
    models::{ProviderErrorKind, ProviderViewState},
    providers::{ProviderRegistry, UsageProvider},
    service::ProviderService,
    settings::{ProfileSource, SettingsService},
    storage::Storage,
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc, time::Duration};

fn client(server: &TestServer) -> CopilotClient {
    CopilotClient::for_test(
        &server.base_url,
        &server.base_url,
        &server.base_url,
        Duration::from_secs(2),
    )
}

fn org(id: u64) -> Value {
    json!({"login":"Example","id":id})
}

fn report() -> Value {
    let mut body = org_summary(200.0, 1.5);
    body["organization"] = json!("EXAMPLE");
    body["usageItems"][0]["unitType"] = json!("credits");
    body
}

fn runtimes() -> Vec<Arc<dyn UsageProvider>> {
    let mut fallback = crate::providers::opencode::definition();
    fallback.fallback_enabled = true;
    ProviderRegistry::from_definitions(vec![fallback])
        .unwrap()
        .snapshot()
        .runtimes()
}

#[test]
fn organization_has_its_own_identity_monthly_report_and_token_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
    let server = usage_sequence_server(vec![(200, org(42)), (200, report()), (200, org(90))]);
    let (mut card, reading) =
        Organization::connect_with_client(&db, " Example ", "example-token", None, client(&server))
            .unwrap();
    card.use_test_store();
    let card = Arc::new(card);
    assert_eq!(card.identity, "github-org:42");
    assert_eq!(reading.account_label.as_deref(), Some("example"));
    assert!(reading.snapshot.quotas.is_empty());
    assert_eq!(reading.snapshot.value_metrics[0].values[0].number, 200.0);
    assert_eq!(reading.snapshot.value_metrics[1].values[0].number, 1.5);
    let mut providers = runtimes();
    // No request to /user or a second billing endpoint for the automatic seat.
    let (automatic, seat) = routed_provider(
        Some("personal"),
        vec![
            route("/copilot_internal/user", 200, business_body()),
            route("/user/orgs", 200, json!([{"login":"EXAMPLE"}])),
        ],
        2,
    );
    let automatic = Arc::new(automatic);
    providers.push(automatic.clone());
    let registry = Arc::new(ProviderRegistry::new(providers).unwrap());
    let (settings, _) = SettingsService::new_deferred(db.clone(), registry.clone()).unwrap();
    let service =
        ProviderService::new_with_settings(registry.clone(), db.clone(), Arc::new(settings));
    card.save_token("example-token", || {
        service.change_profile(
            &card.id,
            &card.identity,
            Some((
                card.clone(),
                ProfileSource::GitHubOrganization(&card.login),
                reading,
            )),
        )
    })
    .unwrap();
    let records = db.load_provider_account_records("copilot").unwrap();
    assert!(!format!("{records:?}").contains("example-token"));
    let saved = Profile::saved(&db).unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].billing_organization().as_deref(), Some("example"));
    assert!(saved[0].is_key_profile());
    assert_eq!(saved[0].definition().metrics.len(), 2);
    let link = saved[0].definition().links.pop().unwrap();
    assert_eq!(link.url, "https://github.com/organizations");
    assert_eq!(
        saved[0].link_url(&link).unwrap(),
        "https://github.com/organizations/example/settings/billing"
    );
    assert!(automatic
        .refresh_for_catalog(&registry.snapshot())
        .unwrap()
        .snapshot
        .value_metrics
        .is_empty());
    seat.finish();
    card.save_token("rejected-update", || Err("save failed".into()))
        .unwrap_err();
    assert_eq!(
        card.refresh().unwrap_err().kind(),
        ProviderErrorKind::Authentication
    );
    let requests = server.finish();
    let requests = requests.lock().unwrap();
    assert!(requests[0].starts_with("GET /orgs/example "));
    assert!(requests[1]
        .starts_with("GET /organizations/example/settings/billing/ai_credit/usage?year="));
    assert!(requests[1].lines().next().unwrap().contains("&month="));
    for request in requests.iter() {
        assert!(!request.lines().next().unwrap().contains("example-token"));
        assert!(request
            .to_lowercase()
            .contains("authorization: bearer example-token"));
    }
    for (replace, id) in [(None, 42), (Some(card.id.as_str()), 90)] {
        let server = usage_sequence_server(vec![(200, org(id))]);
        assert!(Organization::connect_with_client(
            &db,
            "example",
            "replacement",
            replace,
            client(&server)
        )
        .is_err());
        server.finish();
    }
    let server = usage_sequence_server(vec![
        (200, org(42)),
        (200, json!({"organization":"example","usageItems":[]})),
    ]);
    let (next, empty) = Organization::connect_with_client(
        &db,
        "example",
        "replacement",
        Some(&card.id),
        client(&server),
    )
    .unwrap();
    assert_eq!(next.id, card.id);
    assert_eq!(empty.snapshot.value_metrics[0].values[0].number, 0.0);
    service
        .change_profile(
            &card.id,
            &card.identity,
            Some((
                Arc::new(next),
                ProfileSource::GitHubOrganization("example"),
                empty,
            )),
        )
        .unwrap();
    server.finish();
    service
        .change_profile(&card.id, &card.identity, None)
        .unwrap();
    assert!(Profile::saved(&db).unwrap().is_empty());
}

#[test]
fn invalid_inputs_permissions_and_mismatched_reports_fail_without_echoing_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let db = Storage::open(&dir.path().join("test.db")).unwrap();
    let server = usage_sequence_server(vec![]);
    for (login, token) in [
        ("../other", "test-key"),
        ("github_pat_bad", "test-key"),
        ("example", "bad\ntoken"),
        ("example", ""),
        ("example", "example"),
    ] {
        assert!(
            Organization::connect_with_client(&db, login, token, None, client(&server)).is_err()
        );
    }
    server.finish();
    for status in [401, 403, 404, 429, 500, 200] {
        let server = usage_sequence_server(vec![
            (200, org(1)),
            (
                status,
                json!({"organization":"other","usageItems":[],"message":"private-token"}),
            ),
        ]);
        let error = Organization::connect_with_client(
            &db,
            "example",
            "private-token",
            None,
            client(&server),
        )
        .err()
        .unwrap();
        assert!(!error.contains("private-token"));
        server.finish();
    }
    assert!(db
        .load_provider_account_records("copilot")
        .unwrap()
        .is_empty());
}

#[test]
fn seats_share_one_billing_reading_and_keep_personal_metrics() {
    let mut providers = runtimes();
    let mut states = BTreeMap::new();
    for (index, id) in ["copilot@00000001", "copilot@00000002"]
        .into_iter()
        .enumerate()
    {
        let (provider, server) = routed_provider(
            Some("seat"),
            vec![
                route("/copilot_internal/user", 200, business_body()),
                route(
                    "/user/orgs",
                    200,
                    json!([{"login": if index == 0 { "Example" } else { "example" }}]),
                ),
                route(
                    "/settings/billing/usage/summary",
                    200,
                    org_summary(5.0, 1.0),
                ),
            ],
            3,
        );
        let identity = format!("github:{}", index + 1);
        let mut snapshot = provider.read_usage("seat", id, &identity, None).unwrap();
        server.finish();
        assert_eq!(snapshot.value_metrics.len(), 2);
        let mut individual = snapshot.value_metrics[0].clone();
        individual.id = "extra".into();
        snapshot.value_metrics.push(individual);
        states.insert(
            id.to_owned(),
            ProviderViewState {
                snapshot: Some(snapshot),
                ..Default::default()
            },
        );
        providers.push(Arc::new(Profile {
            id: id.into(),
            identity,
            login: format!("seat{index}"),
            session: None,
            provider,
        }));
    }
    let registry = ProviderRegistry::new(providers).unwrap();
    for first in [true, false] {
        let mut copy = states.clone();
        filter_billing(&registry.snapshot(), &mut copy, |id| {
            first || id.ends_with('2')
        });
        let lengths = copy
            .values()
            .map(|s| s.snapshot.as_ref().unwrap().value_metrics.len())
            .collect::<Vec<_>>();
        assert_eq!(lengths, if first { [3, 1] } else { [1, 3] });
    }

    // A seat can finish its earlier request after a dedicated card is added.
    let mut providers = registry.snapshot().runtimes();
    let organization = Organization::saved("copilot@00000003", "github-org:42", "example")
        .unwrap()
        .unwrap();
    providers.push(Arc::new(organization));
    let registry = ProviderRegistry::new(providers).unwrap();
    filter_billing(&registry.snapshot(), &mut states, |id| !id.ends_with('3'));
    for state in states.values() {
        let metrics = &state.snapshot.as_ref().unwrap().value_metrics;
        assert_eq!(metrics.len(), 1);
        assert_eq!(metrics[0].id, "extra");
    }
}
