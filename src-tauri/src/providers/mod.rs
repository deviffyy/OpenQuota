pub mod antigravity;
pub mod api_key;
pub mod claude;
pub(crate) mod cli_login;
pub mod codex;
pub mod copilot;
pub mod credential_store;
pub mod cursor;
mod daily_usage;
mod detection;
mod device_code;
pub mod devin;
mod folder_profile;
pub mod grok;
pub(crate) mod key_profiles;
pub mod kimi;
mod log_usage;
pub mod minimax;
pub mod opencode;
pub mod openrouter;
mod pi_usage;
mod rate_limit;
mod registry;
#[cfg(test)]
pub mod test_http;
pub mod zai;

pub use detection::{detect_local_credentials, CredentialProbeResults, CredentialProbeStatus};
pub use registry::ProviderRegistry;
pub(crate) use registry::RegistrySnapshot;

use crate::models::{ApiKeyStatus, ProviderDefinition, ProviderErrorKind, ProviderSnapshot};

use std::{
    sync::{Arc, Mutex, OnceLock, Weak},
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

// Owned by one linked account. A missing plan should not make each quota
// refresh wait for another settings request.
#[derive(Default)]
struct AccountPlan(Mutex<Option<(Instant, Option<String>)>>);

impl AccountPlan {
    fn read(&self, now: Instant, fetch: impl FnOnce() -> Option<String>) -> Option<String> {
        let mut last = self.0.lock().ok()?;
        if let Some((at, value)) = &*last {
            if now.duration_since(*at) < Duration::from_secs(3600) {
                return value.clone();
            }
        }
        let plan = fetch();
        *last = Some((now, plan.clone()));
        plan
    }
}

#[derive(Default)]
pub(crate) struct AccountSignIn(Mutex<Option<PendingSignIn>>);

struct PendingSignIn {
    cancel: oneshot::Sender<()>,
    link: Weak<SignInLink>,
    code: Option<oneshot::Sender<zeroize::Zeroizing<String>>>,
}

// The sign-in task is the only owner of this validated link. Finishing the
// task or cancelling makes it unavailable to further panel actions.
pub(crate) struct SignInLink {
    pub id: String,
    pub url: OnceLock<zeroize::Zeroizing<String>>,
    pub claude_profile: OnceLock<std::path::PathBuf>,
}

impl AccountSignIn {
    pub fn begin(&self) -> Result<(oneshot::Receiver<()>, Arc<SignInLink>), String> {
        let mut pending = self.0.lock().map_err(|_| "Sign-in unavailable.")?;
        if pending
            .as_ref()
            .is_some_and(|attempt| !attempt.cancel.is_closed())
        {
            return Err("Another sign-in is in progress.".into());
        }
        let (send, receive) = oneshot::channel();
        let link = Arc::new(SignInLink {
            id: uuid::Uuid::new_v4().to_string(),
            url: OnceLock::new(),
            claude_profile: OnceLock::new(),
        });
        *pending = Some(PendingSignIn {
            cancel: send,
            link: Arc::downgrade(&link),
            code: None,
        });
        Ok((receive, link))
    }

    pub fn link(&self, id: &str) -> Option<Arc<SignInLink>> {
        let pending = self.0.lock().ok()?;
        let attempt = pending.as_ref().filter(|p| !p.cancel.is_closed())?;
        attempt.link.upgrade().filter(|link| {
            link.id == id && (link.url.get().is_some() || link.claude_profile.get().is_some())
        })
    }

    pub fn request_code(
        &self,
        link: &Arc<SignInLink>,
    ) -> Option<oneshot::Receiver<zeroize::Zeroizing<String>>> {
        let mut pending = self.0.lock().ok()?;
        let attempt = pending.as_mut()?;
        if attempt.cancel.is_closed()
            || !attempt.link.ptr_eq(&Arc::downgrade(link))
            || attempt.code.is_some()
        {
            return None;
        }
        let (send, receive) = oneshot::channel();
        attempt.code = Some(send);
        Some(receive)
    }

    pub fn submit_code(&self, id: &str, code: zeroize::Zeroizing<String>) -> Option<()> {
        let mut pending = self.0.lock().ok()?;
        let attempt = pending.as_mut()?;
        let link = attempt.link.upgrade()?;
        if attempt.cancel.is_closed() || link.id != id || link.url.get().is_none() {
            return None;
        }
        let send = attempt.code.take()?;
        attempt.link = Weak::new();
        send.send(code).ok()
    }

    pub fn cancel(&self) {
        if let Ok(mut pending) = self.0.lock() {
            if let Some(attempt) = pending.take() {
                let _ = attempt.cancel.send(());
            }
        }
    }
}

#[test]
fn only_the_prompted_attempt_can_receive_a_single_code() {
    let state = AccountSignIn::default();
    let (_rx, first) = state.begin().unwrap();
    let mut old = state.request_code(&first).unwrap();
    state.cancel();
    let (_rx, second) = state.begin().unwrap();
    second
        .url
        .set("https://example.invalid".to_string().into())
        .unwrap();
    let code = || zeroize::Zeroizing::new("test".to_string());
    assert!(state.submit_code(&second.id, code()).is_none());
    assert!(state.request_code(&first).is_none());
    let mut current = state.request_code(&second).unwrap();
    assert!(state.submit_code(&first.id, code()).is_none());
    assert!(state.submit_code(&second.id, code()).is_some());
    assert!(state.link(&second.id).is_none());
    assert!(state.submit_code(&second.id, code()).is_none());
    assert_eq!(current.try_recv().unwrap().as_str(), "test");
    assert!(old.try_recv().is_err());
}

#[test]
fn sign_in_link_expires_on_cancel_or_completion_and_cannot_be_reused() {
    let state = AccountSignIn::default();
    let (_rx, first) = state.begin().unwrap();
    assert!(state.link(&first.id).is_none());
    first
        .url
        .set(zeroize::Zeroizing::new("https://example.invalid".into()))
        .unwrap();
    assert!(state.link(&first.id).is_some());
    state.cancel();
    assert!(state.link(&first.id).is_none());
    let (rx, second) = state.begin().unwrap();
    second
        .url
        .set(zeroize::Zeroizing::new("https://example.invalid".into()))
        .unwrap();
    assert!(state.link(&first.id).is_none());
    assert!(state.link(&second.id).is_some());
    drop(rx);
    assert!(state.link(&second.id).is_none());
    let (_rx, link) = state.begin().unwrap();
    let id = link.id.clone();
    drop(link);
    assert!(state.link(&id).is_none());
}

pub fn provider_family(provider_id: &str) -> &str {
    provider_id
        .split_once('@')
        .map(|(family, _)| family)
        .unwrap_or(provider_id)
}

pub fn is_account_provider_id(provider_id: &str) -> bool {
    provider_id.split_once('@').is_some_and(|(family, suffix)| {
        (matches!(
            family,
            "claude"
                | "codex"
                | "copilot"
                | "cursor"
                | "devin"
                | "grok"
                | "opencode"
                | "antigravity"
        ) || key_profiles::resolver(family).is_some())
            && suffix.len() == 8
            && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

pub fn remember_default_account(
    storage: &crate::storage::Storage,
    family: &str,
    identity: &str,
) -> Result<(), crate::storage::StorageError> {
    let records = storage.load_provider_account_records(family)?;
    if records
        .iter()
        .any(|(known_identity, provider_id, _)| known_identity == identity && provider_id == family)
    {
        return Ok(());
    }
    if records
        .iter()
        .any(|(known_identity, provider_id, _)| known_identity == identity || provider_id == family)
    {
        return Ok(());
    }
    storage.save_provider_account_record(family, identity, family, "{}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheIdentity<'a> {
    Unscoped,
    Resolved(&'a str),
    Unavailable,
}

pub struct AccountRefresh {
    pub family: &'static str,
    pub provider_id: &'static str,
    pub identity: String,
}

pub struct ProviderRefresh {
    pub snapshot: ProviderSnapshot,
    pub source: crate::models::SnapshotSource,
    pub cache_identity: Option<String>,
    /// Display hint for the current session. Never use it to identify a cache entry.
    pub account_label: Option<String>,
    pub account: Option<AccountRefresh>,
}

impl<'a> CacheIdentity<'a> {
    pub fn resolved_value(self) -> Option<&'a str> {
        match self {
            Self::Resolved(value) => Some(value),
            Self::Unscoped | Self::Unavailable => None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    kind: ProviderErrorKind,
    message: String,
    discard_snapshot: bool,
    pub(crate) covered: bool,
    pub(crate) attempted_identity: Option<String>,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            discard_snapshot: false,
            covered: false,
            attempted_identity: None,
        }
    }

    pub fn from_display(kind: ProviderErrorKind, error: impl std::fmt::Display) -> Self {
        Self::new(kind, error.to_string())
    }

    pub fn kind(&self) -> ProviderErrorKind {
        self.kind
    }

    pub fn without_snapshot(mut self) -> Self {
        self.discard_snapshot = true;
        self
    }

    pub fn discards_snapshot(&self) -> bool {
        self.discard_snapshot
    }

    pub fn covered_by_another_account(mut self) -> Self {
        self.covered = true;
        self.without_snapshot()
    }
}

pub trait UsageProvider: Send + Sync {
    fn definition(&self) -> ProviderDefinition;
    fn has_local_credentials(&self) -> bool;
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError>;

    // Resolve account-specific paths only when the user opens a declared link.
    fn link_url(&self, link: &crate::models::ProviderLink) -> Result<String, String> {
        Ok(link.url.clone())
    }

    fn manual_refresh_only(&self) -> bool {
        false
    }

    fn can_reuse_saved_snapshot(&self, _snapshot: &ProviderSnapshot) -> bool {
        false
    }

    fn joins_active_refresh(&self) -> bool {
        false
    }

    fn refresh_for_catalog(
        &self,
        catalog: &registry::RegistrySnapshot,
    ) -> Result<ProviderRefresh, ProviderError> {
        if let Some(source) = self.key_source() {
            let family = self.definition().id;
            return api_key::refresh(
                &family,
                || source.load_key(),
                |key| {
                    if catalog.has_profile(&family, &api_key::fingerprint(&family, key.as_str())) {
                        return Err(ProviderError::new(
                            ProviderErrorKind::Authentication,
                            "Already tracked by a saved key.",
                        )
                        .covered_by_another_account());
                    }
                    source.fetch_usage(key.as_str())
                },
            );
        }
        self.refresh_for_service()
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        if let Some(source) = self.key_source() {
            return api_key::refresh(
                &self.definition().id,
                || source.load_key(),
                |key| source.fetch_usage(key.as_str()),
            );
        }
        let snapshot = self.refresh()?;
        Ok(ProviderRefresh {
            snapshot,
            source: crate::models::SnapshotSource::Live,
            cache_identity: self.cache_identity().resolved_value().map(str::to_owned),
            account_label: None,
            account: None,
        })
    }

    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Unscoped
    }

    fn supports_account_names(&self) -> bool {
        false
    }

    fn is_connected_profile(&self) -> bool {
        false
    }

    // Local profiles own their log history. Keep them out of shared-history groups.
    fn is_local_profile(&self) -> bool {
        false
    }

    fn local_profile_directory(&self) -> Option<&std::path::Path> {
        None
    }

    fn is_browser_profile(&self) -> bool {
        false
    }

    fn billing_organization(&self) -> Option<String> {
        None
    }

    fn is_key_profile(&self) -> bool {
        false
    }

    fn shared_history(&self, _enabled: &[String]) -> Option<crate::models::UsageHistory> {
        None
    }

    fn key_source(&self) -> Option<&dyn api_key::KeySource> {
        None
    }

    fn supports_api_key_configuration(&self) -> bool {
        self.key_source().is_some()
    }

    fn account_identity(&self) -> Option<&str> {
        None
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        None
    }

    fn save_api_key(&self, _value: &str) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            ProviderErrorKind::Internal,
            "That provider does not accept an API key.",
        ))
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            ProviderErrorKind::Internal,
            "That provider does not accept an API key.",
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        antigravity, claude, codex, copilot, cursor, devin, grok, kimi, minimax, opencode,
        openrouter, remember_default_account, zai, ProviderError,
    };
    use crate::models::ProviderErrorKind;
    use tempfile::tempdir;

    #[test]
    fn saved_keys_use_the_same_strict_account_id_format_as_other_profiles() {
        for family in ["kimi", "minimax", "openrouter", "zai"] {
            assert!(super::is_account_provider_id(&format!("{family}@1234abcd")));
            for suffix in ["", "123", "87654321x", "nothex00", "1234@abc"] {
                assert!(!super::is_account_provider_id(&format!(
                    "{family}@{suffix}"
                )));
            }
        }
        assert!(!super::is_account_provider_id("unknown@1234abcd"));
    }

    #[test]
    fn remembered_default_account_is_stable_across_identity_changes() {
        let directory = tempdir().unwrap();
        let storage =
            crate::storage::Storage::open(&directory.path().join("openquota.db")).unwrap();

        remember_default_account(&storage, "codex", "identity-a").unwrap();
        remember_default_account(&storage, "codex", "identity-b").unwrap();

        assert_eq!(
            storage.load_provider_account_records("codex").unwrap(),
            [("identity-a".into(), "codex".into(), "{}".into())]
        );
    }

    #[test]
    fn provider_errors_expose_only_the_safe_message() {
        let error = ProviderError::new(
            ProviderErrorKind::Network,
            "Could not connect to the provider.",
        );

        assert_eq!(error.kind(), ProviderErrorKind::Network);
        assert_eq!(error.to_string(), "Could not connect to the provider.");
        assert!(!error.to_string().contains("secret-token"));
    }

    #[test]
    fn provider_quick_links_match_the_declared_browser_destinations() {
        let links = |definition: crate::models::ProviderDefinition| {
            definition
                .links
                .into_iter()
                .map(|link| (link.label, link.url))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            links(claude::definition()),
            [
                ("Status".into(), "https://status.anthropic.com/".into()),
                (
                    "Dashboard".into(),
                    "https://claude.ai/settings/usage".into()
                ),
            ]
        );
        assert_eq!(
            links(codex::definition()),
            [
                ("Status".into(), "https://status.openai.com/".into()),
                (
                    "Dashboard".into(),
                    "https://chatgpt.com/codex/settings/usage".into()
                ),
            ]
        );
        assert_eq!(
            links(cursor::definition()),
            [
                ("Status".into(), "https://status.cursor.com/".into()),
                (
                    "Dashboard".into(),
                    "https://www.cursor.com/dashboard".into()
                ),
            ]
        );
        assert!(links(antigravity::definition()).is_empty());
        assert_eq!(
            links(copilot::definition()),
            [
                ("Status".into(), "https://www.githubstatus.com/".into()),
                (
                    "Dashboard".into(),
                    "https://github.com/settings/billing".into()
                ),
            ]
        );
        assert_eq!(
            links(devin::definition()),
            [(
                "Dashboard".into(),
                "https://app.devin.ai/settings/plans".into()
            )]
        );
        assert_eq!(
            links(grok::definition()),
            [("Usage".into(), "https://grok.com/?_s=usage".into())]
        );
        assert_eq!(
            links(opencode::definition()),
            [("Dashboard".into(), "https://opencode.ai/auth".into())]
        );
        assert_eq!(
            links(openrouter::definition()),
            [
                ("Activity".into(), "https://openrouter.ai/activity".into()),
                (
                    "Credits".into(),
                    "https://openrouter.ai/settings/credits".into()
                ),
            ]
        );
        assert_eq!(
            links(zai::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://z.ai/manage-apikey/coding-plan/personal/my-plan".into()
                ),
                (
                    "API Keys".into(),
                    "https://z.ai/manage-apikey/apikey-list".into()
                ),
            ]
        );
        assert_eq!(
            links(kimi::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://www.kimi.com/code/console".into()
                ),
                (
                    "API Keys".into(),
                    "https://www.kimi.com/code/console".into()
                ),
            ]
        );
        assert_eq!(
            links(minimax::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://platform.minimax.io/console/plan".into()
                ),
                (
                    "API Keys".into(),
                    "https://platform.minimax.io/console/access".into()
                ),
            ]
        );
    }
}
