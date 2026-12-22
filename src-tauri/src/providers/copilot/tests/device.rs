use super::super::{
    accounts::Profile,
    login::{client_id, Grant},
    session::Session,
};
use super::{paid_body, route, routed_provider, TestServer};
use crate::{
    models::ProviderErrorKind,
    providers::{api_key::ApiKeyStore, UsageProvider},
};
use serde_json::{json, Value};

fn issued(access: &str, refresh: &str, seconds: u64) -> Value {
    json!({
        "access_token": access, "refresh_token": refresh,
        "expires_in": seconds, "refresh_token_expires_in": 15_552_000
    })
}

fn session(data: Value) -> Session {
    let grant = serde_json::from_value::<Grant>(data).unwrap();
    Session::from_grant(grant, client_id().unwrap_or("test")).unwrap()
}

fn card(
    store: &ApiKeyStore,
    grant: Value,
    user: u64,
    quota: u16,
    requests: usize,
) -> (Profile, TestServer) {
    let (provider, server) = routed_provider(
        Some("unrelated-editor"),
        vec![
            route("/login/oauth/access_token", 200, grant),
            route("/copilot_internal/user", quota, paid_body()),
            route("/user", 200, json!({"id":user,"login":"work"})),
        ],
        requests,
    );
    (
        Profile {
            id: "copilot@1234aaaa".into(),
            identity: "github:42".into(),
            login: "work".into(),
            provider,
            session: Some(store.clone()),
        },
        server,
    )
}

#[test]
fn renewed_pair_survives_quota_failure_and_is_reused_after_restart() {
    if client_id().is_none() {
        return;
    }
    let store = ApiKeyStore::in_memory();
    store
        .save(&session(issued("old", "old-refresh", 20)).encode().unwrap())
        .unwrap();
    let (profile, server) = card(&store, issued("fresh", "next-refresh", 28800), 42, 503, 3);
    assert_eq!(
        profile.refresh().unwrap_err().kind(),
        ProviderErrorKind::Network
    );
    assert_eq!(
        server.finish().lock().unwrap().as_slice(),
        [
            "/login/oauth/access_token",
            "/user",
            "/copilot_internal/user"
        ]
    );
    let saved = store.load().unwrap().unwrap();
    let doc: Value = serde_json::from_str(saved.as_str()).unwrap();
    assert_eq!(doc["access"], "fresh");
    assert_eq!(doc["refresh"], "next-refresh");
    let (restored, server) = card(&store, Value::Null, 42, 200, 2);
    let reading = restored.refresh_for_service().unwrap();
    assert_eq!(reading.cache_identity.as_deref(), Some("github:42"));
    assert_eq!(
        server.finish().lock().unwrap().as_slice(),
        ["/user", "/copilot_internal/user"]
    );
}

#[test]
fn github_denial_or_wrong_user_never_replaces_the_session_or_reads_quota() {
    if client_id().is_none() {
        return;
    }
    for (reply, requests) in [
        (
            json!({"error":"bad_refresh_token","error_description":"sensitive"}),
            1,
        ),
        (issued("wrong", "wrong-refresh", 28800), 2),
    ] {
        let store = ApiKeyStore::in_memory();
        let original = session(issued("before", "sensitive", 30)).encode().unwrap();
        store.save(&original).unwrap();
        let (profile, server) = card(&store, reply, 71, 200, requests);
        let error = profile.refresh().unwrap_err();
        assert_eq!(error.kind(), ProviderErrorKind::Authentication);
        assert!(error.discards_snapshot());
        assert!(!error.to_string().contains("sensitive"));
        assert_eq!(store.load().unwrap().unwrap().as_str(), original.as_str());
        assert_eq!(server.finish().lock().unwrap().len(), requests);
    }
}

#[test]
fn pending_rotation_cannot_restore_a_removed_or_reconnected_login() {
    let store = ApiKeyStore::in_memory();
    let next = session(issued("fresh", "new-refresh", 3600));
    store.save("previous").unwrap();
    store.delete().unwrap();
    assert!(next.save_rotation(&store, "previous").is_err());
    assert!(store.load().unwrap().is_none());
    store.save("replacement").unwrap();
    assert!(next.save_rotation(&store, "previous").is_err());
    assert_eq!(store.load().unwrap().unwrap().as_str(), "replacement");
}

#[test]
fn standalone_tokens_still_work_and_an_expired_refresh_token_requires_sign_in() {
    for value in [
        "previous-build".to_string(),
        session(json!({"access_token":"fixed"}))
            .encode()
            .unwrap()
            .to_string(),
    ] {
        let store = ApiKeyStore::in_memory();
        store.save(&value).unwrap();
        let (profile, server) = card(&store, Value::Null, 42, 200, 2);
        assert!(profile.refresh().is_ok());
        assert_eq!(
            server.finish().lock().unwrap().as_slice(),
            ["/user", "/copilot_internal/user"]
        );
    }
    let mut grant = issued("old", "expired", 1);
    grant["refresh_token_expires_in"] = json!(0);
    let store = ApiKeyStore::in_memory();
    store.save(&session(grant).encode().unwrap()).unwrap();
    let (profile, server) = card(&store, Value::Null, 42, 200, 0);
    assert_eq!(
        profile.refresh().unwrap_err().kind(),
        ProviderErrorKind::Authentication
    );
    assert!(server.finish().lock().unwrap().is_empty());
}
