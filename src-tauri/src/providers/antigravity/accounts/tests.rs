use super::*;
use crate::{
    providers::ProviderRegistry,
    service::{ProviderService, RefreshReason},
    settings::{ProfileSource, SettingsService},
};
use std::fs;

fn response() -> Result<ProviderSnapshot, ProviderError> {
    super::super::snapshot(br#"{"status":"SUCCESS","command":{"name":"usage","data":{"groups":[{"buckets":[{"id":"gemini-5h","window":"5h","remaining_fraction":0.75}]}]}}}"#)
}

fn fixture(email: &str, layout: &str, value: &str) -> String {
    format!(
        "antigravity-oauth-token{layout}\n{}",
        serde_json::json!({
            "id_token_email":email,"token":{"access_token":value},"auth_method":"consumer"
        })
    )
}

fn account(db: &Storage, email: &str, layout: &str) -> Profile {
    let card = FolderProfile::resolve(db, FAMILY, session::identity(email).unwrap()).unwrap();
    let store = ApiKeyStore::in_memory();
    store.save(&fixture(email, layout, "test-value")).unwrap();
    Profile { card, store }
}

#[test]
fn separate_homes_hold_only_the_selected_login_and_preserve_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let db = Storage::open(&dir.path().join("test.db")).unwrap();
    for (email, layout) in [("a@example.invalid", ""), ("b@example.invalid", "-unified")] {
        let profile = account(&db, email, layout);
        let mut path = None;
        let reading = profile
            .read(|home| {
                path = Some(home.to_owned());
                assert_eq!(Session::read(home)?.email, email);
                let rotated = fixture(email, layout, "rotated");
                Session::saved(&rotated, &profile.card.identity)?.restore(home)?;
                response()
            })
            .unwrap();
        assert!(!path.unwrap().exists());
        assert_eq!(reading.snapshot.provider_id, profile.card.id);
        assert_eq!(reading.snapshot.quotas[0].used_percent, 25.0);
        assert_eq!(reading.account_label.as_deref(), Some(email));
        assert!(profile
            .store
            .load()
            .unwrap()
            .unwrap()
            .as_str()
            .contains("rotated"));
        assert!(profile.manual_refresh_only());
        assert!(profile
            .definition()
            .metrics
            .iter()
            .all(|m| !m.default_pinned));
    }
}

#[test]
fn a_new_login_or_removal_cannot_be_undone_by_an_old_response() {
    let dir = tempfile::tempdir().unwrap();
    let db = Storage::open(&dir.path().join("test.db")).unwrap();
    let email = "one@example.invalid";
    let profile = account(&db, email, "-unified");
    let wrong = fixture("other@example.invalid", "", "changed");
    assert!(profile
        .read(|home| {
            fs::write(
                home.join(".gemini/antigravity-cli/antigravity-oauth-token-unified"),
                wrong.split_once('\n').unwrap().1,
            )
            .unwrap();
            assert!(Profile::prepare(&db, home, Some(&profile.card.identity)).is_err());
            response()
        })
        .err()
        .unwrap()
        .discards_snapshot());
    assert!(!profile
        .store
        .load()
        .unwrap()
        .unwrap()
        .as_str()
        .contains("changed"));
    assert!(profile
        .read(|home| {
            profile.store.delete().unwrap();
            let rotated = fixture(email, "-unified", "late");
            Session::saved(&rotated, &profile.card.identity)?.restore(home)?;
            response()
        })
        .is_err());
    assert!(profile.store.load().unwrap().is_none());
    for invalid in [wrong.as_str(), "../../elsewhere\n{}", "bad"] {
        profile.store.save(invalid).unwrap();
        assert!(profile.read(|_| panic!("must not launch the CLI")).is_err());
    }
}

#[test]
fn only_one_default_identity_is_accepted_and_duplicate_usage_is_skipped() {
    let status = "Signed in as a@example.invalid (Google OAuth).";
    assert_eq!(
        signed_in_email("", status).as_deref(),
        Some("a@example.invalid")
    );
    assert!(signed_in_email(status, status).is_none());
    assert!(signed_in_email(
        "old log: Signed in as a@example.invalid (Google OAuth).",
        ""
    )
    .is_none());
    let dir = tempfile::tempdir().unwrap();
    let db = Storage::open(&dir.path().join("test.db")).unwrap();
    let linked = account(&db, "a@example.invalid", "");
    let mut def = super::super::definition();
    def.fallback_enabled = true;
    let mut list = ProviderRegistry::from_definitions(vec![def])
        .unwrap()
        .snapshot()
        .runtimes();
    list.push(Arc::new(linked));
    let registry = ProviderRegistry::new(list).unwrap();
    let view = registry.snapshot();
    let duplicate = read_default(
        &view,
        || Ok("A@example.invalid".into()),
        || panic!("duplicate quota request"),
    )
    .err()
    .unwrap();
    assert!(duplicate.covered);
    let email = std::cell::Cell::new("b@example.invalid");
    let login = || Ok(email.get().to_owned());
    assert!(read_default(&view, login, || {
        email.set("c@example.invalid");
        response()
    })
    .err()
    .unwrap()
    .discards_snapshot());
    let distinct = read_default(&view, login, response).unwrap();
    assert_eq!(distinct.account_label.as_deref(), Some("c@example.invalid"));
}

#[test]
fn linked_cards_survive_restart_without_using_the_cli_or_keyring_on_startup() {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
    let start = || {
        let mut def = crate::providers::opencode::definition();
        def.fallback_enabled = true;
        let mut list = ProviderRegistry::from_definitions(vec![def])
            .unwrap()
            .snapshot()
            .runtimes();
        list.push(Arc::new(super::super::AntigravityProvider));
        list.extend(saved(&db).unwrap());
        let registry = Arc::new(ProviderRegistry::new(list).unwrap());
        let (settings, _) = SettingsService::new_deferred(db.clone(), registry.clone()).unwrap();
        Arc::new(ProviderService::new_with_settings(
            registry,
            db.clone(),
            Arc::new(settings),
        ))
    };
    let service = start();
    let profile = Arc::new(account(&db, "work@example.invalid", ""));
    let id = &profile.card.id;
    let identity = &profile.card.identity;
    let reading = profile.read(|_| response()).unwrap();
    service
        .change_profile(
            id,
            identity,
            Some((profile.clone(), ProfileSource::Antigravity, reading)),
        )
        .unwrap();
    let records = format!("{:?}", db.load_provider_account_records(FAMILY).unwrap());
    assert!(!records.contains("work@example.invalid") && !records.contains("test-value"));
    let restored = start();
    let state = tauri::async_runtime::block_on(restored.refresh_enabled_with_progress(
        &[id.clone(), FAMILY.into()],
        RefreshReason::Scheduled,
        |_| {},
    ));
    assert!(state.providers[id].snapshot.is_some());
    assert!(state.providers[id].error.is_none());
    restored.change_profile(id, identity, None).unwrap();
    assert!(saved(&db).unwrap().is_empty());
}
