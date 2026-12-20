use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use chrono::Utc;
use serde_json::Value;

use super::{client::OpenCodeClient, login::Session, OpenCodeError, OpenCodePaths, RateLimits};
use crate::{
    models::{MetricSource, ProviderDefinition, ProviderErrorKind, ProviderLink, ProviderSnapshot},
    providers::{
        api_key::ApiKeyStore, is_account_provider_id, provider_family, CacheIdentity,
        ProviderError, ProviderRefresh, UsageProvider,
    },
    settings::allocate_account_provider_id,
    storage::{Storage, StorageError},
};

const FAMILY: &str = "opencode";
const CONSOLE: &str = super::login::SERVER;
// Serialize only the keyring commit. An old refresh must never restore a
// removed session or overwrite a newer sign-in to the same workspace.
static KEYRING_WRITE: Mutex<()> = Mutex::new(());

pub(crate) struct Workspace {
    pub id: String,
    pub identity: String,
    store: ApiKeyStore,
    console: bool,
    limits: RateLimits,
    plan: Mutex<Option<(Instant, Option<String>)>>,
}

fn connected(payload: &str) -> bool {
    serde_json::from_str::<Value>(payload).is_ok_and(|data| data["savedKey"] == true)
}

pub(crate) fn saved(storage: &Storage) -> Result<Vec<Arc<dyn UsageProvider>>, StorageError> {
    Ok(storage
        .load_provider_account_records(FAMILY)?
        .into_iter()
        .filter(|(_, id, data)| {
            provider_family(id) == FAMILY && is_account_provider_id(id) && connected(data)
        })
        .map(|(identity, id, data)| {
            let mut workspace = Workspace::new(id, identity);
            workspace.console =
                serde_json::from_str::<Value>(&data).is_ok_and(|d| d["console"] == true);
            Arc::new(workspace) as Arc<dyn UsageProvider>
        })
        .collect())
}

// Go keys are scoped to one workspace. The quota endpoint does not identify
// the workspace, so only a repeated key can be recognized reliably.
pub(super) fn fingerprint(key: &str) -> String {
    crate::providers::api_key::fingerprint(FAMILY, key)
}

impl Workspace {
    fn new(id: String, identity: String) -> Self {
        let store = ApiKeyStore::new_with_sources(&id, &[], &[]);
        Self {
            id,
            identity,
            store,
            console: false,
            limits: RateLimits::default(),
            plan: Mutex::default(),
        }
    }

    pub fn prepare(storage: &Storage, key: &str, replace: Option<&str>) -> Result<Self, String> {
        if key.is_empty() || key.len() > 4096 || key.chars().any(char::is_whitespace) {
            return Err("Enter a valid OpenCode Go key.".into());
        }
        let automatic = std::env::var("OPENCODE_GO_API_KEY")
            .ok()
            .map(zeroize::Zeroizing::new)
            .filter(|value| !value.trim().is_empty())
            .or_else(|| OpenCodePaths::new().go_api_key().ok().flatten());
        if automatic.is_some_and(|value| value.trim() == key) {
            return Err("This key is already tracked by OpenCode.".into());
        }
        let workspace = Self::select(storage, key, replace)?;
        if replace.is_some()
            && workspace
                .store
                .load()
                .map_err(|_| "Could not read the system keyring.")?
                .is_some_and(|saved| saved.as_str() == key)
        {
            return Err("This workspace already uses that key.".into());
        }
        Ok(workspace)
    }

    fn select(storage: &Storage, key: &str, replace: Option<&str>) -> Result<Self, String> {
        Self::select_identity(storage, fingerprint(key), replace, Some(key))
    }

    pub fn for_session(
        storage: &Storage,
        session: &Session,
        replace: Option<&str>,
    ) -> Result<Self, String> {
        Self::select_identity(storage, session.identity(), replace, None)
    }

    fn select_identity(
        storage: &Storage,
        identity: String,
        replace: Option<&str>,
        key: Option<&str>,
    ) -> Result<Self, String> {
        let console = key.is_none();
        let records = match key {
            Some(key) => {
                crate::providers::key_profiles::records_for_key(storage, FAMILY, key, &identity)
            }
            None => storage.load_provider_account_records(FAMILY),
        }
        .map_err(|_| "Could not read OpenCode workspaces.")?;
        let id = match records.iter().find(|(known, _, _)| known == &identity) {
            // The card can outlive its keyring entry. Only that card can restore it.
            Some((_, id, data)) if replace == Some(id.as_str()) && connected(data) => id.clone(),
            Some((_, id, data))
                if replace.is_none()
                    && !connected(data)
                    && is_account_provider_id(id)
                    && provider_family(id) == FAMILY =>
            {
                id.clone()
            }
            Some(_) if console => return Err("This workspace is already connected.".into()),
            Some(_) => return Err("This Go key is already connected.".into()),
            None => match replace {
                Some(id)
                    if records
                        .iter()
                        .any(|(_, known, data)| known == id && connected(data)) =>
                {
                    if records.iter().any(|(_, known, data)| {
                        known == id
                            && serde_json::from_str::<Value>(data)
                                .is_ok_and(|d| d["console"] == true)
                    }) {
                        return Err("Sign in to the same OpenCode account and workspace.".into());
                    }
                    id.to_owned()
                }
                Some(_) => return Err("Workspace changed. Try again.".into()),
                None => allocate_account_provider_id(&records, FAMILY, &identity),
            },
        };
        let mut workspace = Self::new(id, identity);
        workspace.console = console;
        Ok(workspace)
    }

    pub fn check(&self, key: &str) -> Result<ProviderSnapshot, ProviderError> {
        self.read_with(&OpenCodeClient::new()?, key)
    }

    fn read_with(
        &self,
        client: &OpenCodeClient,
        key: &str,
    ) -> Result<ProviderSnapshot, ProviderError> {
        if fingerprint(key) != self.identity {
            return Err(ProviderError::new(
                ProviderErrorKind::Authentication,
                "This Go key changed. Replace it in Accounts.",
            )
            .without_snapshot());
        }
        let quotas = client.quotas(key, &self.limits)?;
        let mut snapshot = super::snapshot(None, quotas, Default::default(), vec![], Utc::now());
        snapshot.provider_id.clone_from(&self.id);
        Ok(snapshot)
    }

    pub fn change_key(
        id: &str,
        key: Option<&str>,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let _write = KEYRING_WRITE
            .lock()
            .map_err(|_| "The system keyring is unavailable.")?;
        ApiKeyStore::new_with_sources(id, &[], &[]).change_with(key, commit)
    }

    pub fn verify_console(
        &self,
        session: &Session,
        previous_key: Option<&str>,
    ) -> Result<ProviderRefresh, ProviderError> {
        let client = OpenCodeClient::new()?;
        if let Some(expected) = previous_key {
            self.verify_migration(&client, session, expected)?;
        }
        self.read_console(&client, session)
    }

    fn verify_migration(
        &self,
        client: &OpenCodeClient,
        session: &Session,
        expected: &str,
    ) -> Result<(), ProviderError> {
        let previous =
            self.store
                .load()
                .map_err(|_| keyring_error())?
                .filter(|key| fingerprint(key.as_str()) == expected)
                .ok_or_else(|| {
                    ProviderError::new(ProviderErrorKind::CredentialStorage,
                "The saved key is missing or changed. Restore it before switching to Console.")
                })?;
        let org = client.key_workspace(previous.as_str()).map_err(|error| {
            ProviderError::new(
                ProviderError::from(error).kind(),
                "Could not verify the current workspace. Your saved key is unchanged.",
            )
        })?;
        if org != session.org {
            return Err(ProviderError::new(
                ProviderErrorKind::Authentication,
                "Choose the workspace that owns this Go key, or add a separate account.",
            ));
        }
        Ok(())
    }

    fn read_console(
        &self,
        client: &OpenCodeClient,
        session: &Session,
    ) -> Result<ProviderRefresh, ProviderError> {
        if !self.console || session.identity() != self.identity {
            return Err(session_error());
        }
        let quotas = client.scoped_quotas(
            &session.access,
            Some(&session.org),
            &self.identity,
            &self.limits,
        )?;
        let mut snapshot = super::snapshot(
            self.console_plan(client, session, Instant::now()),
            quotas,
            Default::default(),
            vec![],
            Utc::now(),
        );
        snapshot.provider_id.clone_from(&self.id);
        Ok(self.reading(snapshot, session.label.clone()))
    }

    // The plan is optional and changes far less often than the quota. Remember
    // unsuccessful lookups too, without slowing down other workspaces.
    fn console_plan(
        &self,
        client: &OpenCodeClient,
        session: &Session,
        now: Instant,
    ) -> Option<String> {
        let mut last = self.plan.lock().ok()?;
        if let Some((at, value)) = &*last {
            if now.duration_since(*at) < Duration::from_secs(3600) {
                return value.clone();
            }
        }
        let plan = client.plan(session);
        *last = Some((now, plan.clone()));
        plan
    }

    fn reading(&self, snapshot: ProviderSnapshot, label: Option<String>) -> ProviderRefresh {
        ProviderRefresh {
            snapshot,
            cache_identity: Some(self.identity.clone()),
            source: crate::models::SnapshotSource::Live,
            account_label: label,
            account: None,
        }
    }

    fn dashboard(
        &self,
        lookup: impl FnOnce(&str) -> Result<String, OpenCodeError>,
    ) -> Result<String, String> {
        const UNAVAILABLE: &str =
            "Could not verify the OpenCode workspace. Check its connection in Accounts.";
        let secret = self
            .store
            .load()
            .map_err(|_| keyring_error().to_string())?
            .ok_or(UNAVAILABLE)?;
        let org = if self.console {
            let session: Session =
                serde_json::from_str(secret.as_str()).map_err(|_| UNAVAILABLE)?;
            if session.identity() != self.identity {
                return Err(UNAVAILABLE.into());
            }
            session.org.clone()
        } else {
            if fingerprint(secret.as_str()) != self.identity {
                return Err(UNAVAILABLE.into());
            }
            lookup(secret.as_str()).map_err(|_| UNAVAILABLE)?
        };
        // A workspace identifier must be a single path segment.
        let Some(("org" | "wrk", value)) = org.split_once('_') else {
            return Err(UNAVAILABLE.into());
        };
        if value.is_empty()
            || org.len() > 64
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        {
            return Err(UNAVAILABLE.into());
        }
        Ok(format!("{CONSOLE}/{org}/go"))
    }

    fn refresh_console(
        &self,
        client: &OpenCodeClient,
        stored: &str,
    ) -> Result<ProviderRefresh, ProviderError> {
        let mut session: Session = serde_json::from_str(stored).map_err(|_| session_error())?;
        if session.identity() != self.identity {
            return Err(session_error());
        }
        if session.expires > Utc::now().timestamp_millis() + 60_000 {
            match self.read_console(client, &session) {
                Err(error) if error.kind() == ProviderErrorKind::Authentication => {}
                result => return result,
            }
        }
        client
            .renew(&mut session, &self.limits)
            .map_err(|error| match error {
                OpenCodeError::InvalidAuth => session_error(),
                other => other.into(),
            })?;
        {
            let _write = KEYRING_WRITE.lock().map_err(|_| keyring_error())?;
            let current = self.store.load().map_err(|_| keyring_error())?;
            if current.as_ref().map(|s| s.as_str()) != Some(stored) {
                return Err(session_error());
            }
            self.store
                .save(&session.encode().map_err(|_| keyring_error())?)
                .map_err(|_| keyring_error())?;
        }
        self.read_console(client, &session).map_err(|e| {
            if e.kind() == ProviderErrorKind::Authentication {
                session_error()
            } else {
                e
            }
        })
    }
}

fn keyring_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::CredentialStorage,
        "Could not access the OpenCode workspace in the system keyring.",
    )
}

fn session_error() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Authentication,
        "Sign in to this OpenCode workspace again in Accounts.",
    )
    .without_snapshot()
}

impl UsageProvider for Workspace {
    fn definition(&self) -> ProviderDefinition {
        let mut definition = super::definition();
        definition.id.clone_from(&self.id);
        definition.display_name = "OpenCode Workspace".into();
        definition.links = vec![ProviderLink::new("Go dashboard", CONSOLE)];
        definition.local_usage_source_note = None;
        definition
            .metrics
            .retain(|metric| matches!(metric.source, MetricSource::Quota { .. }));
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen(FAMILY, &self.id, 1);
        }
        definition
    }
    fn has_local_credentials(&self) -> bool {
        true
    }
    fn link_url(&self, link: &ProviderLink) -> Result<String, String> {
        if link.url != CONSOLE {
            return Ok(link.url.clone());
        }
        self.dashboard(|key| OpenCodeClient::new()?.key_workspace(key))
    }
    fn is_connected_profile(&self) -> bool {
        true
    }
    fn is_key_profile(&self) -> bool {
        true
    }
    fn is_browser_profile(&self) -> bool {
        self.console
    }
    fn joins_active_refresh(&self) -> bool {
        true
    }
    fn supports_account_names(&self) -> bool {
        true
    }
    fn account_identity(&self) -> Option<&str> {
        Some(&self.identity)
    }
    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Resolved(&self.identity)
    }
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|r| r.snapshot)
    }
    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        let key = self
            .store
            .load()
            .map_err(|_| keyring_error())?
            .ok_or_else(|| {
                if self.console {
                    return session_error();
                }
                ProviderError::new(
                    ProviderErrorKind::Authentication,
                    "Go key missing. Replace it in Accounts.",
                )
            })?;
        if self.console {
            return self.refresh_console(&OpenCodeClient::new()?, key.as_str());
        }
        self.check(key.as_str())
            .map(|snapshot| self.reading(snapshot, None))
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::mock_console;
    use super::*;

    fn start_service(
        db: &Arc<Storage>,
    ) -> (
        crate::service::ProviderService,
        Arc<crate::settings::SettingsService>,
    ) {
        use crate::providers::ProviderRegistry;
        let mut base = super::super::definition();
        base.fallback_enabled = true;
        let mut runtimes = ProviderRegistry::from_definitions(vec![base])
            .unwrap()
            .snapshot()
            .runtimes();
        runtimes.extend(saved(db).unwrap());
        let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
        let (settings, _) =
            crate::settings::SettingsService::new_deferred(db.clone(), registry.clone()).unwrap();
        let settings = Arc::new(settings);
        let service = crate::service::ProviderService::new_with_settings(
            registry,
            db.clone(),
            settings.clone(),
        );
        (service, settings)
    }

    fn session() -> Session {
        Session {
            client: Default::default(),
            access: "initial".into(),
            refresh: "original".into(),
            expires: Utc::now().timestamp_millis() + 600_000,
            user: "user".into(),
            org: "team".into(),
            label: Some("Design".into()),
        }
    }

    #[test]
    fn dashboard_resolves_the_current_workspace_only_on_click() {
        let mut login = session();
        login.org = "org_Studio123".into();
        let workspace = console(&login);
        workspace.store.save(&login.encode().unwrap()).unwrap();
        let link = &workspace.definition().links[0];
        assert_eq!(link.url, CONSOLE);
        assert_eq!(
            workspace.link_url(link).unwrap(),
            "https://opencode.ai/console/org_Studio123/go"
        );
        login.org = "org_Other".into();
        workspace.store.save(&login.encode().unwrap()).unwrap();
        assert!(workspace.link_url(link).is_err());
        let mut keyed = Workspace::new("opencode@a1b2c3d4".into(), fingerprint("saved"));
        keyed.store = ApiKeyStore::in_memory();
        keyed.store.save("saved").unwrap();
        assert_eq!(
            keyed
                .dashboard(|key| {
                    assert_eq!(key, "saved");
                    Ok("wrk_Example".into())
                })
                .unwrap(),
            "https://opencode.ai/console/wrk_Example/go"
        );
        for invalid in [
            "",
            "org_",
            "org_../org_Other",
            "wrk_foo?bar",
            "https://other.invalid",
            "unknown",
        ] {
            assert!(keyed.dashboard(|_| Ok(invalid.to_owned())).is_err());
        }
        keyed.store.save("replaced").unwrap();
        assert!(keyed
            .dashboard(|_| panic!("do not send another workspace's key"))
            .is_err());
    }

    #[test]
    fn migrating_a_key_requires_the_same_verified_workspace() {
        let login = session();
        let workspace = console(&login);
        let url = mock_console(|path, headers| match path {
            "/api/v2/me" if headers.contains("authorization: bearer old") => {
                (200, r#"{"workspace":{"id":"team"}}"#)
            }
            "/api/v2/me" if headers.contains("authorization: bearer wrong") => {
                (200, r#"{"workspace":{"id":"other"}}"#)
            }
            _ => (403, "{}"),
        });
        let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
        for key in ["wrong", "expired", "old"] {
            workspace.store.save(key).unwrap();
            assert_eq!(
                workspace
                    .verify_migration(&client, &login, &fingerprint(key))
                    .is_ok(),
                key == "old"
            );
            assert_eq!(workspace.store.load().unwrap().unwrap().as_str(), key);
        }
        assert!(workspace
            .verify_migration(&client, &login, &fingerprint("different"))
            .is_err());
    }

    #[test]
    fn only_the_original_key_can_reclaim_a_removed_legacy_card() {
        let dir = tempfile::tempdir().unwrap();
        let db = Storage::open(&dir.path().join("legacy.db")).unwrap();
        let id = "opencode@1234abcd";
        let old = crate::hashing::sha256_hex(b"removed");
        db.save_provider_account_record(FAMILY, &old, id, r#"{"customName":"Team"}"#)
            .unwrap();
        assert_ne!(Workspace::select(&db, "other", None).unwrap().id, id);
        assert_eq!(db.load_provider_account_records(FAMILY).unwrap()[0].0, old);
        assert_eq!(Workspace::select(&db, "removed", None).unwrap().id, id);
        assert_eq!(
            db.load_provider_account_records(FAMILY).unwrap(),
            vec![(
                fingerprint("removed"),
                id.into(),
                r#"{"customName":"Team"}"#.into()
            )]
        );
    }

    #[test]
    fn switching_a_key_card_to_console_preserves_layout_and_locks_reconnect_to_its_member() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Storage::open(&dir.path().join("quota.db")).unwrap());
        let id = "opencode@01234567";
        let key_id = fingerprint("old");
        db.save_provider_account_record(FAMILY, &key_id, id, r#"{"savedKey":true}"#)
            .unwrap();
        let (service, settings) = start_service(&db);
        let mut layout = settings.get();
        layout.provider_names.insert(id.into(), "Work".into());
        let row = layout.providers.iter_mut().find(|p| p.id == id).unwrap();
        row.enabled = true;
        row.metrics[0].pinned = true;
        settings
            .update_from_view(
                layout,
                settings.settings_revision(),
                settings.account_revision(),
            )
            .unwrap();
        let mut expected = settings.get();
        // The test starts from a stored record before the startup detection pass.
        expected
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .detected = true;
        let mut login = session();
        let workspace = Arc::new(Workspace::for_session(&db, &login, Some(id)).unwrap());
        assert_eq!(workspace.id, id);
        let url = mock_console(|path, _| match path {
            "/" => (200, USAGE),
            _ => (503, "{}"),
        });
        let reading = workspace
            .read_console(
                &OpenCodeClient::for_test(&url, Duration::from_secs(2)),
                &login,
            )
            .unwrap();
        service
            .change_profile(
                id,
                &workspace.identity,
                Some((
                    workspace.clone(),
                    crate::settings::ProfileSource::ReplaceKey(&key_id),
                    reading,
                )),
            )
            .unwrap();
        let (restarted, restored) = start_service(&db);
        assert_eq!(restored.get().provider_names[id], "Work");
        assert_eq!(restored.get().providers, expected.providers);
        assert_eq!(restored.catalog().browser_profile_ids, [id]);
        let records = db.load_provider_account_records(FAMILY).unwrap();
        assert_eq!(records.len(), 1);
        for private in ["Design", "initial", "original"] {
            assert!(!records[0].2.contains(private));
        }
        assert!(Workspace::for_session(&db, &login, None).is_err());
        assert_eq!(
            Workspace::for_session(&db, &login, Some(id)).unwrap().id,
            id
        );
        login.user = "other".into();
        assert!(Workspace::for_session(&db, &login, Some(id)).is_err());
        assert_ne!(Workspace::for_session(&db, &login, None).unwrap().id, id);
        login.user = "user".into();
        login.org = "second".into();
        assert!(Workspace::for_session(&db, &login, Some(id)).is_err());
        restarted
            .change_profile(id, &workspace.identity, None)
            .unwrap();
        assert!(saved(&db).unwrap().is_empty());
    }

    fn console(session: &Session) -> Workspace {
        let mut workspace = Workspace::new("opencode@11223344".into(), session.identity());
        workspace.console = true;
        workspace.store = ApiKeyStore::in_memory();
        workspace
    }

    const USAGE: &str =
        r#"{"usage":{"rolling":{"percent":45},"weekly":{"percent":30},"monthly":{"percent":20}}}"#;
    const RENEWED: &str =
        r#"{"access_token":"renewed","refresh_token":"rotated","expires_in":3600,"org_id":"team"}"#;

    #[test]
    fn console_reads_only_the_selected_workspace_even_if_the_plan_is_unavailable() {
        let session = session();
        for plan in [true, false] {
            let workspace = console(&session);
            let url = mock_console(move |path, headers| match path {
                "/" if headers.contains("x-opencode-org-id: team")
                    && headers.contains("authorization: bearer initial") =>
                {
                    (200, USAGE)
                }
                "/api/go/status" if headers.contains("x-org-id: team") && plan => {
                    (200, r#"{"product":"go-plus"}"#)
                }
                _ => (503, "{}"),
            });
            let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
            let reading = workspace.read_console(&client, &session).unwrap();
            assert_eq!(reading.snapshot.quotas[0].used_percent, 45.0);
            assert_eq!(reading.snapshot.plan.as_deref(), plan.then_some("Go Plus"));
            assert_eq!(reading.account_label.as_deref(), Some("Design"));
            assert!(!serde_json::to_string(&reading.snapshot)
                .unwrap()
                .contains("Design"));
        }
    }

    #[test]
    fn console_checks_each_plan_hourly_and_always_refreshes_quotas() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let counts = Arc::new([
            AtomicUsize::new(0),
            AtomicUsize::new(0),
            AtomicUsize::new(0),
        ]);
        let requests = counts.clone();
        let url = mock_console(move |path, headers| match path {
            "/" => {
                requests[0].fetch_add(1, SeqCst);
                (200, USAGE)
            }
            "/api/go/status" if headers.contains("x-org-id: team") => {
                requests[1].fetch_add(1, SeqCst);
                (200, r#"{"product":"go-plus"}"#)
            }
            "/api/go/status" if headers.contains("x-org-id: second") => {
                if requests[2].fetch_add(1, SeqCst) == 0 {
                    (503, "{}")
                } else {
                    (200, r#"{"product":"go"}"#)
                }
            }
            _ => (403, "{}"),
        });
        let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
        let first = session();
        let mut second = session();
        second.org = "second".into();
        let a = console(&first);
        let b = console(&second);
        for _ in 0..2 {
            let one = a.read_console(&client, &first).unwrap();
            let two = b.read_console(&client, &second).unwrap();
            assert_eq!(one.snapshot.plan.as_deref(), Some("Go Plus"));
            assert!(two.snapshot.plan.is_none());
        }
        assert_eq!(counts[0].load(SeqCst), 4);
        assert_eq!(counts[1].load(SeqCst), 1);
        assert_eq!(counts[2].load(SeqCst), 1);
        let later = Instant::now() + Duration::from_secs(3600);
        assert_eq!(
            b.console_plan(&client, &second, later).as_deref(),
            Some("Go")
        );
        assert_eq!(counts[2].load(SeqCst), 2);
    }

    #[test]
    fn a_401_rotates_once_and_a_late_renewal_cannot_restore_a_deleted_session() {
        let mut session = session();
        let workspace = console(&session);
        let url = mock_console(|path, headers| match path {
            "/auth/device/token" => (200, RENEWED),
            "/" if headers.contains("authorization: bearer initial") => (401, "{}"),
            "/" if headers.contains("authorization: bearer renewed") => (200, USAGE),
            _ => (503, "{}"),
        });
        let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
        let initial = session.encode().unwrap();
        workspace.store.save(&initial).unwrap();
        let result = workspace.refresh_console(&client, &initial).unwrap();
        assert_eq!(result.snapshot.quotas[0].used_percent, 45.0);
        let saved = workspace.store.load().unwrap().unwrap();
        let rotated: Session = serde_json::from_str(saved.as_str()).unwrap();
        assert_eq!(rotated.refresh, "rotated");
        session.expires = 0;
        workspace.store.delete().unwrap();
        let stale = workspace
            .refresh_console(&client, &session.encode().unwrap())
            .err()
            .unwrap();
        assert!(stale.discards_snapshot());
        assert!(workspace.store.load().unwrap().is_none());
    }

    #[test]
    fn renewal_refuses_another_org_and_quota_failures_do_not_retry_as_login_errors() {
        let mut session = session();
        let workspace = console(&session);
        session.expires = 0;
        let stored = session.encode().unwrap();
        workspace.store.save(&stored).unwrap();
        let url = mock_console(|_, _| {
            (
                200,
                r#"{"access_token":"unrelated","refresh_token":"other","expires_in":3600,"org_id":"other"}"#,
            )
        });
        let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
        assert!(workspace
            .refresh_console(&client, &stored)
            .err()
            .unwrap()
            .discards_snapshot());
        assert_eq!(
            workspace.store.load().unwrap().unwrap().as_str(),
            stored.as_str()
        );
        session.expires = Utc::now().timestamp_millis() + 120_000;
        for (status, kind) in [
            (403, ProviderErrorKind::Permission),
            (429, ProviderErrorKind::RateLimited),
        ] {
            let url = crate::providers::test_http::serve_once(status, &[], "{}");
            let client = OpenCodeClient::for_test(&url, Duration::from_secs(2));
            assert_eq!(
                workspace
                    .refresh_console(&client, &session.encode().unwrap())
                    .err()
                    .unwrap()
                    .kind(),
                kind
            );
        }
        assert!(workspace.limits.check(&session.identity()).is_err());
    }

    #[test]
    fn a_limited_workspace_does_not_block_another_workspace_or_a_new_key() {
        let key = "first";
        let workspace = Workspace::new("opencode@12345678".into(), fingerprint(key));
        let url = crate::providers::test_http::serve_once(429, &[("Retry-After", "300")], "{}");
        let client = OpenCodeClient::for_test(&url, std::time::Duration::from_secs(3));
        for _ in 0..2 {
            assert_eq!(
                workspace.read_with(&client, key).unwrap_err().kind(),
                ProviderErrorKind::RateLimited
            );
        }
        let url = crate::providers::test_http::serve_once(
            200,
            &[],
            r#"{"usage":{"rolling":{"percent":20},"weekly":{"percent":30},"monthly":{"percent":40}}}"#,
        );
        let client = OpenCodeClient::for_test(&url, std::time::Duration::from_secs(3));
        assert!(client.quotas("second", &workspace.limits).is_ok());
        let bucket = workspace.limits.key_bucket(key, "go");
        assert!(workspace.limits.check(&bucket).is_err());
        let replaced = Workspace::new(workspace.id.clone(), fingerprint("replacement"));
        assert!(replaced.limits.check(&bucket).is_ok());
    }

    #[test]
    fn workspace_quotas_are_isolated_and_deduplicated_without_storing_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let key = "test-go-workspace";
        let workspace = Workspace::select(&db, key, None).unwrap();
        let url = crate::providers::test_http::serve_once(
            200,
            &[],
            r#"{"usage":{"rolling":{"percent":20},"weekly":{"percent":30},"monthly":{"percent":40}}}"#,
        );
        let client = OpenCodeClient::for_test(&url, std::time::Duration::from_secs(3));
        assert!(workspace
            .read_with(&client, "different")
            .unwrap_err()
            .discards_snapshot());
        let snapshot = workspace.read_with(&client, key).unwrap();
        assert_eq!(snapshot.provider_id, workspace.id);
        assert_eq!(snapshot.quotas.len(), 3);
        assert!(snapshot.usage.today.is_none());
        assert_eq!(workspace.definition().metrics.len(), 3);
        let start = || start_service(&db);
        let (service, settings) = start();
        let workspace = Arc::new(workspace);
        let reading = crate::providers::ProviderRefresh {
            snapshot,
            source: crate::models::SnapshotSource::Live,
            cache_identity: Some(workspace.identity.clone()),
            account_label: None,
            account: None,
        };
        service
            .change_profile(
                &workspace.id,
                &workspace.identity,
                Some((
                    workspace.clone(),
                    crate::settings::ProfileSource::SavedKey(Some("Sandbox")),
                    reading,
                )),
            )
            .unwrap();
        assert!(settings.enabled_provider_ids().contains(&workspace.id));
        assert_eq!(
            settings.catalog().key_profile_ids,
            std::slice::from_ref(&workspace.id)
        );
        assert_eq!(
            service.state().providers[&workspace.id]
                .snapshot
                .as_ref()
                .unwrap()
                .quotas
                .len(),
            3
        );
        assert!(Workspace::select(&db, key, None).is_err());
        assert_ne!(
            Workspace::select(&db, "second", None).unwrap().id,
            workspace.id
        );
        assert_eq!(saved(&db).unwrap().len(), 1);
        assert!(!format!("{:?}", db.load_provider_account_records(FAMILY).unwrap()).contains(key));
        let (restored, active) = start();
        assert_eq!(active.get().provider_names[&workspace.id], "Sandbox");
        assert_eq!(
            active.active_account_identity(&workspace.id).as_deref(),
            Some(workspace.identity.as_str())
        );
        let mut custom = active.get();
        custom
            .provider_names
            .insert(workspace.id.clone(), "Studio".into());
        custom
            .providers
            .iter_mut()
            .find(|item| item.id == workspace.id)
            .unwrap()
            .metrics[0]
            .pinned = true;
        active
            .update_from_view(
                custom,
                active.settings_revision(),
                active.account_revision(),
            )
            .unwrap();
        let before = active.get();
        let replace = |key: &str| {
            let runtime = Arc::new(Workspace::select(&db, key, Some(&workspace.id)).unwrap());
            let mut snapshot = restored.state().providers[&workspace.id]
                .snapshot
                .clone()
                .unwrap();
            snapshot.quotas[0].used_percent = 77.0;
            let reading = crate::providers::ProviderRefresh {
                snapshot,
                source: crate::models::SnapshotSource::Live,
                cache_identity: Some(runtime.identity.clone()),
                account_label: None,
                account: None,
            };
            restored.change_profile(
                &workspace.id,
                &runtime.identity,
                Some((
                    runtime.clone(),
                    crate::settings::ProfileSource::ReplaceKey(&workspace.identity),
                    reading,
                )),
            )
        };
        replace("second").unwrap();
        assert!(replace("late").is_err());
        assert_eq!(
            Workspace::select(&db, "second", Some(&workspace.id))
                .unwrap()
                .id,
            workspace.id
        );
        assert!(Workspace::select(&db, "second", Some("opencode@eeeeeeee")).is_err());
        assert_eq!(active.get().providers, before.providers);
        assert_eq!(active.get().provider_names, before.provider_names);
        assert!(db
            .load_snapshot_for_identity(&workspace.id, CacheIdentity::Resolved(&workspace.identity))
            .unwrap()
            .is_none());
        let (restored, active) = start();
        let new_identity = fingerprint("second");
        assert_eq!(
            active.active_account_identity(&workspace.id).as_ref(),
            Some(&new_identity)
        );
        assert_eq!(active.get().provider_names[&workspace.id], "Studio");
        assert_eq!(
            restored.state().providers[&workspace.id]
                .snapshot
                .as_ref()
                .unwrap()
                .quotas[0]
                .used_percent,
            77.0
        );
        assert_eq!(saved(&db).unwrap().len(), 1);
        restored
            .change_profile(&workspace.id, &new_identity, None)
            .unwrap();
        assert!(!restored.state().providers.contains_key(&workspace.id));
        assert!(saved(&db).unwrap().is_empty());
        assert_eq!(
            Workspace::select(&db, "second", None).unwrap().id,
            workspace.id
        );
        assert!(Workspace::select(&db, "late", Some(&workspace.id)).is_err());
    }
}
