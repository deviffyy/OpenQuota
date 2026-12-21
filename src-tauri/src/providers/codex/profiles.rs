use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use super::{auth, browser, CodexAuthState, CodexClient, CodexError, CodexProvider};
use crate::{
    models::ProviderDefinition, pricing::PricingStore, providers::UsageProvider,
    settings::allocate_account_provider_id, storage::Storage,
};

pub(super) struct Profile {
    pub id: String,
    pub home: PathBuf,
    pub browser: bool,
}

impl Profile {
    pub fn definition(&self) -> ProviderDefinition {
        let mut definition = super::definition();
        definition.id.clone_from(&self.id);
        definition.display_name = "Codex Account".into();
        definition.fallback_enabled = false;
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen("codex.", &format!("{}.", self.id), 1);
            metric.default_pinned = false;
        }
        definition
    }

    pub fn login(&self, expected: Option<&str>) -> Result<CodexAuthState, CodexError> {
        if self.browser {
            return Err(CodexError::InvalidAuth);
        }
        let auth = read_login(&self.home)?;
        if expected.is_none() || auth.profile_key().as_deref() != expected {
            return Err(CodexError::ProfileChanged);
        }
        Ok(auth)
    }
}

fn read_login(home: &Path) -> Result<CodexAuthState, CodexError> {
    let path = home.join("auth.json");
    let file = path
        .symlink_metadata()
        .map_err(|_| CodexError::NotLoggedIn)?;
    if !file.is_file() || file.len() > 1024 * 1024 {
        return Err(CodexError::InvalidAuth);
    }
    auth::load_from_path(&path)
}

pub(super) enum Connection {
    Folder(Profile),
    Browser { id: String, name: String },
}

fn connection(id: String, payload: &str) -> Option<Connection> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    if let Some(name) = value.get("codexLogin") {
        let name = name.as_str()?;
        return browser::valid_name(name).then(|| Connection::Browser {
            id,
            name: name.to_owned(),
        });
    }
    let home = PathBuf::from(value.get("profileHome")?.as_str()?);
    home.is_absolute().then_some(Connection::Folder(Profile {
        id,
        home,
        browser: false,
    }))
}

pub(super) fn connected(storage: &Storage) -> Result<Vec<(String, Connection)>, CodexError> {
    Ok(storage
        .load_provider_account_records("codex")?
        .into_iter()
        .filter(|(_, id, _)| {
            id.starts_with("codex@") && crate::providers::is_account_provider_id(id)
        })
        .filter_map(|(identity, id, data)| Some((identity, connection(id, &data)?)))
        .collect())
}

pub(crate) struct CodexProfiles {
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    pub(super) client: CodexClient,
    pub(crate) summaries: super::activity::Summaries,
    pub(super) activity_limits: super::RateLimits,
    pub(super) pending_reports: Mutex<HashSet<String>>,
    root: PathBuf,
}

impl CodexProfiles {
    pub fn new(
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        root: PathBuf,
    ) -> Result<Self, CodexError> {
        Ok(Self {
            storage,
            pricing,
            client: CodexClient::new()?,
            summaries: Default::default(),
            activity_limits: Default::default(),
            pending_reports: Default::default(),
            root,
        })
    }

    fn profile(&self, source: Connection) -> Profile {
        match source {
            Connection::Folder(profile) => profile,
            Connection::Browser { id, name } => Profile {
                id,
                home: self.root.join(name),
                browser: true,
            },
        }
    }

    pub(super) fn resolve(&self, id: &str, identity: &str) -> Result<Profile, CodexError> {
        connected(&self.storage)?
            .into_iter()
            .filter(|(key, _)| key == identity)
            .map(|(_, source)| self.profile(source))
            .find(|p| p.id == id)
            .ok_or(CodexError::ProfileChanged)
    }

    fn runtime(&self, identity: String, source: Connection) -> Arc<dyn UsageProvider> {
        Arc::new(CodexProvider {
            limits: Default::default(),
            profile: Some(self.profile(source)),
            account_identity: Some(identity),
            storage: self.storage.clone(),
            pricing: self.pricing.clone(),
            client: self.client.clone(),
        })
    }

    pub fn saved(&self) -> Result<Vec<Arc<dyn UsageProvider>>, CodexError> {
        Ok(connected(&self.storage)?
            .into_iter()
            .map(|(identity, source)| self.runtime(identity, source))
            .collect())
    }

    pub fn prepare(&self, home: &Path) -> Result<Arc<dyn UsageProvider>, String> {
        self.prepare_for(home, CodexAuthState::observed_login().as_ref())
    }

    fn prepare_for(
        &self,
        home: &Path,
        primary: Option<&CodexAuthState>,
    ) -> Result<Arc<dyn UsageProvider>, String> {
        let auth = read_login(home)
            .map_err(|_| "Select a Codex home containing a ChatGPT login in auth.json.")?;
        let identity = auth.profile_key().ok_or(
            "Codex could not identify both the user and workspace. Sign in again with the CLI.",
        )?;
        let id = self.available_id(
            &identity,
            auth.workspace_key().as_deref(),
            primary,
            Some(home),
        )?;
        Ok(self.runtime(
            identity,
            Connection::Folder(Profile {
                id,
                home: home.to_owned(),
                browser: false,
            }),
        ))
    }

    fn available_id(
        &self,
        identity: &str,
        workspace: Option<&str>,
        primary: Option<&CodexAuthState>,
        folder: Option<&Path>,
    ) -> Result<String, String> {
        if let Some(current) = primary {
            if current.identity_key().as_deref() == Some(identity) {
                return Err("This account is already tracked through the Codex CLI.".into());
            }
            if current.workspace_key().as_deref() == workspace && current.profile_key().is_none() {
                return Err(
                    "The current Codex login cannot be distinguished from this profile.".into(),
                );
            }
        }
        let records = self
            .storage
            .load_provider_account_records("codex")
            .map_err(|_| "Could not read saved Codex accounts.")?;
        for (key, id, data) in &records {
            if let Some(saved) = connection(id.clone(), data) {
                if key == identity
                    || matches!(saved, Connection::Folder(p) if Some(p.home.as_path()) == folder)
                {
                    return Err("This Codex account or folder is already connected.".into());
                }
            }
        }
        let id = records
            .iter()
            .find(|(key, id, _)| key == identity && id != "codex")
            .map(|(_, id, _)| id.clone())
            .unwrap_or_else(|| allocate_account_provider_id(&records, "codex", identity));
        Ok(id)
    }

    pub fn login_home(&self) -> Result<tempfile::TempDir, String> {
        std::fs::create_dir_all(&self.root)
            .and_then(|_| {
                tempfile::Builder::new()
                    .prefix("login-")
                    .rand_bytes(16)
                    .tempdir_in(&self.root)
            })
            .map_err(|_| "Could not create a private Codex folder.".into())
    }

    pub fn browser_home(&self, provider: &str, identity: &str) -> Result<Option<PathBuf>, String> {
        Ok(connected(&self.storage)
            .map_err(|e| e.to_string())?
            .into_iter()
            .find_map(|(key, source)| match source {
                Connection::Browser { id, name } if id == provider && key == identity => {
                    Some(self.root.join(name))
                }
                _ => None,
            }))
    }

    pub fn prepare_browser(
        &self,
        reading: &browser::Reading,
        name: &str,
        reconnect: Option<&str>,
    ) -> Result<Arc<dyn UsageProvider>, String> {
        if !browser::valid_name(name) {
            return Err("Invalid Codex login folder.".into());
        }
        let id = if let Some(id) = reconnect {
            self.browser_home(id, &reading.identity)?
                .ok_or("Sign in to the same account and workspace to reconnect.")?;
            id.to_owned()
        } else {
            self.available_id(
                &reading.identity,
                Some(&reading.workspace_key),
                CodexAuthState::observed_login().as_ref(),
                None,
            )?
        };
        Ok(self.runtime(
            reading.identity.clone(),
            Connection::Browser {
                id,
                name: name.to_owned(),
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
    use serde_json::json;
    use tempfile::tempdir;

    use super::*;
    use crate::{
        models::ProviderErrorKind,
        providers::{test_http, CacheIdentity, ProviderRegistry},
        service::ProviderService,
        settings::SettingsService,
    };

    fn login(home: &Path, member: &str, workspace: &str) -> CodexAuthState {
        fs::create_dir_all(home).unwrap();
        let claims = json!({"https://api.openai.com/auth": {"chatgpt_user_id":member, "chatgpt_account_id":workspace}});
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let path = home.join("auth.json");
        fs::write(
            &path,
            json!({"email":"same@example.invalid","tokens":{
                "access_token":format!("header.{payload}.signature"),"account_id":workspace
            }})
            .to_string(),
        )
        .unwrap();
        auth::load_from_path(&path).unwrap()
    }

    fn profiles(root: &Path) -> CodexProfiles {
        let storage = Arc::new(Storage::open(&root.join("test.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(root.join("pricing")).unwrap());
        CodexProfiles::new(storage, pricing, root.join("logins")).unwrap()
    }

    fn client(status: u16) -> CodexClient {
        let usage = test_http::serve_once(status, &[("x-codex-primary-used-percent", "19")], "{}");
        let credits = if status == 200 {
            test_http::serve_once(200, &[], "{}")
        } else {
            String::new()
        };
        CodexClient::with_endpoints(&usage, &credits, "", Duration::from_secs(3)).unwrap()
    }

    #[test]
    fn profile_selection_rejects_ambiguous_and_duplicate_logins_without_saving_secrets() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let home = dir.path().join("work");
        let main = login(&dir.path().join("cli"), "owner", "personal");
        assert!(profiles.prepare_for(&home, None).is_err());
        login(&home, "owner", "personal");
        assert!(profiles.prepare_for(&home, Some(&main)).is_err());
        let mut mismatched = main.document.clone();
        mismatched["tokens"]["account_id"] = json!("different-workspace");
        fs::write(home.join("auth.json"), mismatched.to_string()).unwrap();
        assert!(profiles.prepare_for(&home, None).is_err());
        login(&home, "owner", "business");
        let work = profiles.prepare_for(&home, Some(&main)).unwrap();
        let definition = work.definition();
        assert!(definition.id.starts_with("codex@"));
        assert_eq!(definition.display_name, "Codex Account");
        assert!(definition
            .metrics
            .iter()
            .all(|m| !m.default_pinned && m.id.starts_with(&format!("{}.", definition.id))));
        login(&home, "coworker", "business");
        let changed = work.refresh_for_service().err().unwrap();
        assert!(changed.discards_snapshot());
        assert_eq!(changed.kind(), ProviderErrorKind::Authentication);
        let other = login(&home, "coworker", "business");
        let mut mixed_tokens = other.document;
        mixed_tokens["tokens"]["id_token"] = json!(login(&home, "owner", "business").access_token);
        fs::write(home.join("auth.json"), mixed_tokens.to_string()).unwrap();
        assert!(profiles.prepare_for(&home, None).is_err());
        fs::write(
            home.join("auth.json"),
            r#"{"tokens":{"account_id":"work","access_token":"unknown"}}"#,
        )
        .unwrap();
        assert!(profiles.prepare_for(&home, None).is_err());
        fs::write(home.join("auth.json"), r#"{"OPENAI_API_KEY":"test"}"#).unwrap();
        assert!(profiles.prepare_for(&home, None).is_err());
        assert!(profiles.saved().unwrap().is_empty());
    }

    #[test]
    fn automatic_login_does_not_guess_a_member_when_profiles_are_connected() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let work_home = dir.path().join("work");
        let work = login(&work_home, "owner", "team");
        let identity = work.profile_key().unwrap();
        profiles
            .storage
            .save_provider_account_record(
                "codex",
                &identity,
                "codex@abcdef12",
                &json!({"profileHome":work_home}).to_string(),
            )
            .unwrap();
        let automatic = CodexProvider {
            limits: Default::default(),
            profile: None,
            account_identity: None,
            storage: profiles.storage.clone(),
            pricing: profiles.pricing.clone(),
            client: client(200),
        };
        let cli = dir.path().join("cli");
        let owner = login(&cli, "owner", "team");
        let covered = automatic
            .refresh_candidates(vec![owner.clone()])
            .err()
            .unwrap();
        assert!(covered.covered);
        assert_eq!(
            covered.attempted_identity.as_deref(),
            Some(identity.as_str())
        );

        let mut document = owner.document.clone();
        document["tokens"]["access_token"] = json!("opaque-token");
        fs::write(cli.join("auth.json"), document.to_string()).unwrap();
        let unknown = auth::load_from_path(&cli.join("auth.json")).unwrap();
        assert_eq!(
            unknown.usage_identity(true).unwrap(),
            unknown.workspace_key()
        );
        let before = profiles
            .storage
            .load_provider_account_records("codex")
            .unwrap();
        assert_eq!(
            CodexProvider::launch_identity(&profiles.storage, vec![unknown.clone(), owner.clone()])
                .unwrap(),
            None
        );
        assert_eq!(
            profiles
                .storage
                .load_provider_account_records("codex")
                .unwrap(),
            before
        );
        let error = automatic
            .refresh_candidates(vec![unknown])
            .err()
            .expect("a workspace alone cannot identify a member");
        assert!(error.discards_snapshot() && !error.covered);
        assert_eq!(error.kind(), ProviderErrorKind::Authentication);

        let coworker = login(&cli, "coworker", "team");
        let mut mixed = coworker.document.clone();
        mixed["tokens"]["id_token"] = owner.document["tokens"]["access_token"].clone();
        fs::write(cli.join("auth.json"), mixed.to_string()).unwrap();
        let inconsistent = auth::load_from_path(&cli.join("auth.json")).unwrap();
        assert!(matches!(
            CodexProvider::ensure_candidate_source_current(
                &coworker,
                coworker.profile_key().as_deref(),
                false
            ),
            Err(CodexError::UnverifiedAccount)
        ));
        let error = automatic
            .refresh_candidates(vec![inconsistent])
            .err()
            .unwrap();
        assert!(error.discards_snapshot() && !error.covered);
        let coworker = login(&cli, "coworker", "team");
        assert_eq!(
            CodexProvider::launch_identity(&profiles.storage, vec![coworker.clone()]).unwrap(),
            coworker.profile_key()
        );
        let reading = automatic
            .refresh_candidates(vec![coworker.clone()])
            .unwrap();
        assert_eq!(reading.cache_identity, coworker.profile_key());
        assert_ne!(reading.cache_identity, Some(identity));
        assert_eq!(
            reading.account_label.as_deref(),
            Some("same@example.invalid")
        );
    }

    #[test]
    fn failed_quota_request_cannot_retain_a_reading_after_a_login_switch() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let home = dir.path().join("cli");
        for linked in [false, true] {
            let owner = login(&home, "owner", "team");
            let provider = CodexProvider {
                limits: Default::default(),
                profile: linked.then(|| Profile {
                    id: "codex@abcdef12".into(),
                    home: home.clone(),
                    browser: false,
                }),
                account_identity: owner.profile_key(),
                storage: profiles.storage.clone(),
                pricing: profiles.pricing.clone(),
                client: client(429),
            };
            // The caller has already loaded the original login for this request.
            login(&home, "coworker", "team");
            let failure = provider
                .refresh_candidates(vec![owner.clone()])
                .err()
                .unwrap();
            assert!(failure.discards_snapshot());
            assert_eq!(failure.kind(), ProviderErrorKind::Authentication);

            login(&home, "owner", "team");
            let limited = provider.refresh_candidates(vec![owner]).err().unwrap();
            assert_eq!(limited.kind(), ProviderErrorKind::RateLimited);
            assert!(!limited.discards_snapshot());
        }
    }

    #[test]
    fn saved_profiles_get_distinct_export_and_notification_labels() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let primary = login(&dir.path().join("primary"), "alice", "personal");
        for workspace in ["one", "two"] {
            let home = dir.path().join(workspace);
            let member = login(&home, "alice", workspace);
            let id = profiles
                .prepare_for(&home, Some(&primary))
                .unwrap()
                .definition()
                .id;
            profiles
                .storage
                .save_provider_account_record(
                    "codex",
                    &member.identity_key().unwrap(),
                    &id,
                    &json!({"profileHome":home}).to_string(),
                )
                .unwrap();
        }
        let (_, settings) = make_service(&profiles, &primary);
        let names: Vec<_> = settings
            .catalog()
            .providers
            .into_iter()
            .map(|p| p.display_name)
            .collect();
        assert_eq!(names, ["Codex", "Codex Account 1", "Codex Account 2"]);
    }

    fn activity_accounts(profiles: &CodexProfiles, root: &Path) -> [(&'static str, String); 2] {
        [("codex@00000001", "work"), ("codex@00000002", "personal")].map(|(id, workspace)| {
            let path = root.join(workspace);
            let identity = login(&path, "owner", workspace).profile_key().unwrap();
            profiles
                .storage
                .save_provider_account_record(
                    "codex",
                    &identity,
                    id,
                    &json!({"profileHome":path}).to_string(),
                )
                .unwrap();
            (id, identity)
        })
    }

    #[test]
    fn overlapping_activity_requests_only_send_one_read_per_account_and_report() {
        use super::super::activity::ActivityKind::{Models, Tokens};
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            sync::mpsc,
            thread,
        };

        let dir = tempdir().unwrap();
        let mut profiles = profiles(dir.path());
        let [(id, key), (personal, personal_key)] = activity_accounts(&profiles, dir.path());
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let timeout = Duration::from_secs(5);
        profiles.client = CodexClient::with_endpoints(&url, "", "", timeout).unwrap();

        // Hold the first response while the panel reopens and requests another report.
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let receive = || {
                let (stream, _) = server.accept().unwrap();
                stream.set_read_timeout(Some(timeout)).unwrap();
                for line in BufReader::new(&stream).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                stream
            };
            tx.send(receive()).unwrap();
            // A different report and a different account can both proceed.
            for _ in 0..2 {
                let mut stream = receive();
                stream
                    .write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 120\r\n")
                    .unwrap();
                stream
                    .write_all(b"Content-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            }
        });
        let tokens = || profiles.activity(id, &key, Tokens, None);
        let models = || profiles.activity(id, &key, Models, None);
        thread::scope(|scope| {
            let first = scope.spawn(tokens);
            let mut response = rx.recv_timeout(timeout).unwrap();
            let duplicate = tokens();
            let other = models();
            let other_account = profiles.activity(personal, &personal_key, Tokens, None);
            let body = r#"{"stats":{"lifetime_tokens":123}}"#;
            write!(
                response,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            assert!(first.join().unwrap().is_ok());
            assert!(matches!(duplicate, Err(CodexError::Busy)), "{duplicate:?}");
            assert!(matches!(other, Err(CodexError::RateLimited(_))));
            assert!(matches!(other_account, Err(CodexError::RateLimited(_))));
        });
        worker.join().unwrap();
        let ok = test_http::serve_once(200, &[], r#"{"stats":{"lifetime_tokens":456}}"#);
        profiles.client = CodexClient::with_endpoints(&ok, "", "", timeout).unwrap();
        assert!(matches!(
            profiles.activity(id, &key, Models, None),
            Err(CodexError::RateLimited(_))
        ));
        assert!(matches!(
            profiles.activity(personal, &personal_key, Tokens, None),
            Err(CodexError::RateLimited(_))
        ));
        assert!(profiles.activity(id, &key, Tokens, None).is_ok());
    }

    #[test]
    fn activity_backoff_and_live_quota_are_independent_for_each_login() {
        use super::super::activity::ActivityKind::{Credits, Models, Tokens};
        let dir = tempdir().unwrap();
        let mut profiles = profiles(dir.path());
        let accounts = activity_accounts(&profiles, dir.path());
        let (work, work_key) = &accounts[0];
        let (personal, personal_key) = &accounts[1];
        let limited = test_http::serve_once(429, &[("Retry-After", "120")], "{}");
        profiles.client =
            CodexClient::with_endpoints(&limited, "", "", Duration::from_secs(2)).unwrap();
        assert!(matches!(
            profiles.activity(work, work_key, Tokens, None),
            Err(CodexError::RateLimited(_))
        ));
        let ok = test_http::serve_once(200, &[], r#"{"stats":{"lifetime_tokens":123}}"#);
        profiles.client = CodexClient::with_endpoints(&ok, "", "", Duration::from_secs(2)).unwrap();
        assert!(matches!(
            profiles.activity(work, work_key, Tokens, None),
            Err(CodexError::RateLimited(_))
        ));
        assert!(profiles
            .activity(personal, personal_key, Tokens, None)
            .is_ok());
        let limited = test_http::serve_once(429, &[("retry-after", "120")], "{}");
        profiles.client =
            CodexClient::with_endpoints(&limited, "", "", Duration::from_secs(2)).unwrap();
        assert!(matches!(
            profiles.activity(work, work_key, Credits, Some("Team")),
            Err(CodexError::RateLimited(_))
        ));
        let ok = test_http::serve_once(200, &[], r#"{"data":[]}"#);
        profiles.client = CodexClient::with_endpoints(&ok, "", "", Duration::from_secs(2)).unwrap();
        assert!(matches!(
            profiles.activity(work, work_key, Credits, Some("Team")),
            Err(CodexError::RateLimited(_))
        ));
        assert!(profiles.activity(work, work_key, Models, None).is_ok());
        profiles.client = client(200);
        let runtime = profiles
            .saved()
            .unwrap()
            .into_iter()
            .find(|p| p.definition().id == *work)
            .unwrap();
        assert!(runtime.refresh_for_service().is_ok());
    }

    #[test]
    fn folder_reset_uses_its_own_login_and_stops_after_account_changes() {
        use crate::providers::codex::reset_claim::{
            CodexResetClaimService, ResetClaimOutcome, ResetRequest,
        };
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let home = dir.path().join("work");
        let identity = login(&home, "owner", "work").profile_key().unwrap();
        let id = "codex@abcd1234";
        profiles
            .storage
            .save_provider_account_record(
                "codex",
                &identity,
                id,
                &json!({"profileHome":home}).to_string(),
            )
            .unwrap();
        let expiry = chrono::Utc::now() + chrono::Duration::hours(1);
        let request = ResetRequest {
            provider_id: id.into(),
            refreshed_at: chrono::Utc::now(),
            expires_at: expiry,
            redeem_request_id: "request".into(),
        };
        let credits=json!({"credits":[{"id":"selected","status":"available","expires_at":expiry.timestamp()}]}).to_string();
        let consume = test_http::serve_once(200, &[], r#"{"code":"reset"}"#);
        let service = |status| {
            let list = test_http::serve_once(status, &[], &credits);
            CodexResetClaimService::with_client(
                CodexClient::with_endpoints("", &list, &consume, Duration::from_secs(3)).unwrap(),
            )
        };
        for status in [401, 403, 429] {
            assert_eq!(
                service(status).claim(&request, &identity, &profiles, || true),
                ResetClaimOutcome::Failed
            );
        }
        assert_eq!(
            service(200).claim(&request, &identity, &profiles, || false),
            ResetClaimOutcome::Failed
        );
        let selected = service(200);
        login(&home, "other", "work");
        assert_eq!(
            selected.claim(&request, &identity, &profiles, || true),
            ResetClaimOutcome::Failed
        );
        login(&home, "owner", "work");
        assert_eq!(
            selected.claim(&request, &identity, &profiles, || true),
            ResetClaimOutcome::Success
        );
    }

    #[test]
    fn shared_history_only_scans_enabled_profiles_with_the_expected_login() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let home = dir.path().join("Work account");
        let login_a = login(&home, "alice", "workspace");
        let login_b = login(&dir.path().join("second"), "bob", "workspace");
        let profile = profiles.prepare_for(&home, Some(&login_b)).unwrap();
        let id = profile.definition().id;
        let metadata = json!({"profileHome": home});
        profiles
            .storage
            .save_provider_account_record(
                "codex",
                &login_a.identity_key().unwrap(),
                &id,
                &metadata.to_string(),
            )
            .unwrap();
        fs::create_dir_all(home.join("sessions")).unwrap();
        let event = json!({
            "timestamp":chrono::Utc::now().to_rfc3339(), "type":"event_msg",
            "payload":{"type":"token_count","model":"gpt-5.5","info":{
                "last_token_usage":{"input_tokens":100,"output_tokens":10,"total_tokens":110}
            }}
        });
        fs::write(home.join("sessions/rollout.jsonl"), event.to_string()).unwrap();
        let tokens = |enabled: &[String]| {
            profile
                .shared_history(enabled)
                .unwrap()
                .last_30_days
                .map_or(0, |period| period.tokens)
        };
        assert_eq!(tokens(&[]), 0);
        assert_eq!(tokens(std::slice::from_ref(&id)), 110);
        login(&home, "bob", "workspace");
        assert_eq!(tokens(&[id]), 0);
    }

    fn make_service(
        profiles: &CodexProfiles,
        cli: &CodexAuthState,
    ) -> (ProviderService, Arc<SettingsService>) {
        let base = CodexProvider {
            limits: Default::default(),
            profile: None,
            account_identity: cli.identity_key(),
            storage: profiles.storage.clone(),
            pricing: profiles.pricing.clone(),
            client: profiles.client.clone(),
        };
        let mut runtimes = vec![Arc::new(base) as Arc<dyn UsageProvider>];
        runtimes.extend(profiles.saved().unwrap());
        let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
        let (settings, _) =
            SettingsService::new_deferred(profiles.storage.clone(), registry.clone()).unwrap();
        let settings = Arc::new(settings);
        let service = ProviderService::new_with_settings(
            registry,
            profiles.storage.clone(),
            settings.clone(),
        );
        (service, settings)
    }

    #[test]
    fn browser_login_cancellation_is_exclusive_and_untrusted_names_are_rejected() {
        let dir = tempdir().unwrap();
        let profiles = profiles(dir.path());
        let pending = crate::providers::AccountSignIn::default();
        let (mut cancel, _link) = pending.begin().unwrap();
        let home = profiles.login_home().unwrap();
        assert!(home.path().starts_with(&profiles.root));
        assert!(pending.begin().is_err());
        pending.cancel();
        assert_eq!(cancel.try_recv(), Ok(()));
        let _next = pending.begin().unwrap();
        let other = profiles.login_home().unwrap();
        assert_ne!(home.path(), other.path());
        assert!(connection("codex@abcdef12".into(), r#"{"codexLogin":"../profile"}"#).is_none());
        assert!(profiles.saved().unwrap().is_empty());
    }

    #[test]
    fn browser_reconnect_requires_the_same_member_and_preserves_card_settings() {
        let dir = tempdir().unwrap();
        let mut profiles = profiles(dir.path());
        let primary = login(&dir.path().join("personal"), "owner", "personal");
        let home = dir.path().join("external");
        let work = login(&home, "owner", "work");
        let identity = work.profile_key().unwrap();
        profiles.client = client(200);
        let profile = profiles.prepare_for(&home, Some(&primary)).unwrap();
        let id = profile.definition().id;
        let snapshot = profile.refresh().unwrap();
        let reading = || browser::Reading {
            account_label: Some("work@example.invalid".into()),
            identity: identity.clone(),
            workspace_key: work.workspace_key().unwrap(),
            snapshot: snapshot.clone(),
        };
        let (service, settings) = make_service(&profiles, &primary);
        let commit = |runtime, name: &str, data: browser::Reading| {
            service
                .change_profile(
                    &id,
                    &identity,
                    Some((
                        runtime,
                        crate::settings::ProfileSource::Browser(name),
                        data.into_refresh(&id),
                    )),
                )
                .unwrap();
        };
        let first = "login-1234567890abcdef";
        let second = "login-abcdef1234567890";
        let runtime = profiles.runtime(
            identity.clone(),
            Connection::Browser {
                id: id.clone(),
                name: first.into(),
            },
        );
        commit(runtime, first, reading());
        assert_eq!(
            service.state().providers[&id].account_label.as_deref(),
            Some("work@example.invalid")
        );
        assert!(!settings.get().provider_names.contains_key(&id));
        assert!(profiles
            .storage
            .load_provider_account_records("codex")
            .unwrap()
            .iter()
            .all(|(_, _, data)| !data.contains("@example.invalid")));
        assert!(profiles.prepare_for(&home, Some(&primary)).is_err());
        let mut prefs = settings.get();
        prefs.provider_names.insert(id.clone(), "Work".into());
        prefs
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .metrics[0]
            .pinned = true;
        settings
            .update_from_view(
                prefs,
                settings.settings_revision(),
                settings.account_revision(),
            )
            .unwrap();
        let mut data = reading();
        data.identity = auth::member_key_for("work", "coworker");
        assert!(profiles.prepare_browser(&data, second, Some(&id)).is_err());
        assert_eq!(
            profiles.browser_home(&id, &identity).unwrap(),
            Some(profiles.root.join(first))
        );
        data.identity.clone_from(&identity);
        let runtime = profiles.prepare_browser(&data, second, Some(&id)).unwrap();
        commit(runtime, second, data);
        assert_eq!(
            settings.catalog().browser_profile_ids,
            std::slice::from_ref(&id)
        );
        assert_eq!(settings.get().provider_names[&id], "Work");
        assert!(
            settings
                .get()
                .providers
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .metrics[0]
                .pinned
        );
        assert!(profiles.saved().unwrap()[0].is_browser_profile());
        assert_eq!(
            profiles.browser_home(&id, &identity).unwrap(),
            Some(profiles.root.join(second))
        );
        service.change_profile(&id, &identity, None).unwrap();
        assert!(profiles.saved().unwrap().is_empty());
        assert!(home.join("auth.json").is_file());
    }

    #[test]
    fn add_refresh_restore_and_remove_preserve_other_accounts_and_cli_files() {
        let dir = tempdir().unwrap();
        let mut profiles = profiles(dir.path());
        let primary = login(&dir.path().join("personal"), "owner", "personal");
        let home = dir.path().join("business");
        let work = login(&home, "owner", "work");
        let identity = work.identity_key().unwrap();
        let before = fs::read(home.join("auth.json")).unwrap();
        let (service, settings) = make_service(&profiles, &primary);
        let mut original = settings.get();
        let cli = original
            .providers
            .iter_mut()
            .find(|p| p.id == "codex")
            .unwrap();
        cli.enabled = false;
        cli.metrics[0].pinned = true;
        original
            .provider_names
            .insert("codex".into(), "Personal".into());
        settings
            .update_from_view(
                original,
                settings.settings_revision(),
                settings.account_revision(),
            )
            .unwrap();
        profiles.client = client(200);
        let runtime = profiles.prepare_for(&home, Some(&primary)).unwrap();
        let id = runtime.definition().id;
        let reading = runtime.refresh_for_service().unwrap();
        assert_eq!(reading.snapshot.quotas[0].used_percent, 19.0);
        assert_eq!(
            reading.account_label.as_deref(),
            Some("same@example.invalid")
        );
        service
            .change_profile(
                &id,
                &identity,
                Some((
                    runtime,
                    crate::settings::ProfileSource::Folder(home.to_str().unwrap()),
                    reading,
                )),
            )
            .unwrap();
        assert!(settings.enabled_provider_ids().contains(&id));
        assert!(!settings
            .enabled_provider_ids()
            .iter()
            .any(|id| id == "codex"));
        assert!(profiles.prepare_for(&home, None).is_err());
        assert_eq!(connected(&profiles.storage).unwrap()[0].0, identity);
        let mut preferences = settings.get();
        preferences
            .provider_names
            .insert(id.clone(), "Studio".into());
        preferences
            .providers
            .iter_mut()
            .find(|p| p.id == id)
            .unwrap()
            .metrics[0]
            .pinned = true;
        settings
            .update_from_view(
                preferences,
                settings.settings_revision(),
                settings.account_revision(),
            )
            .unwrap();
        assert_eq!(
            service.state().providers[&id]
                .snapshot
                .as_ref()
                .unwrap()
                .provider_id,
            id
        );
        let (switched, active) = make_service(&profiles, &work);
        assert!(switched.state().providers["codex"].covered);
        assert_eq!(
            switched.state().providers["codex"]
                .covered_identity
                .as_deref(),
            Some(identity.as_str())
        );
        assert!(active.active_account_identity("codex").is_none());
        assert_eq!(active.active_account_identity(&id), Some(identity.clone()));
        assert_eq!(active.get().provider_names[&id], "Studio");
        profiles.client = client(429);
        let (service, settings) = make_service(&profiles, &primary);
        assert!(!service.state().providers["codex"].covered);
        assert_eq!(settings.get().provider_names["codex"], "Personal");
        let restored = settings
            .get()
            .providers
            .into_iter()
            .find(|p| p.id == "codex")
            .unwrap();
        assert!(!restored.enabled && restored.metrics[0].pinned);
        assert_eq!(
            settings.active_account_identity("codex"),
            primary.identity_key()
        );
        assert_eq!(
            settings.catalog().profile_provider_ids,
            std::slice::from_ref(&id)
        );
        assert_eq!(settings.get().provider_names[&id], "Studio");
        assert!(
            settings
                .get()
                .providers
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .metrics[0]
                .pinned
        );
        let service = Arc::new(service);
        let state = tauri::async_runtime::block_on(service.refresh(&id, true));
        assert_eq!(state.error_kind, Some(ProviderErrorKind::RateLimited));
        assert!(state.snapshot.is_some());
        // The one-shot HTTP server is gone. A second request would fail with a network error.
        let retry = tauri::async_runtime::block_on(service.refresh(&id, true));
        assert_eq!(retry.error_kind, Some(ProviderErrorKind::RateLimited));
        assert_eq!(retry.error, state.error);
        assert_eq!(retry.snapshot, state.snapshot);
        assert!(service.state().providers["codex"].error.is_none());
        assert!(service.change_profile(&id, "wrong-identity", None).is_err());
        service.change_profile(&id, &identity, None).unwrap();
        assert!(profiles.saved().unwrap().is_empty());
        assert!(!settings.enabled_provider_ids().contains(&id));
        assert!(settings.registry().runtime(&id).is_none());
        assert!(!service.state().providers.contains_key(&id));
        assert!(profiles
            .storage
            .load_snapshot_for_identity(&id, CacheIdentity::Resolved(&identity))
            .unwrap()
            .is_none());
        let records = profiles
            .storage
            .load_provider_account_records("codex")
            .unwrap();
        for (_, _, payload) in records {
            assert!(!payload.contains("access_token") && !payload.contains("profileHome"));
        }
        assert_eq!(fs::read(home.join("auth.json")).unwrap(), before);
        assert_eq!(
            profiles
                .prepare_for(&home, Some(&primary))
                .unwrap()
                .definition()
                .id,
            id
        );
    }
}
