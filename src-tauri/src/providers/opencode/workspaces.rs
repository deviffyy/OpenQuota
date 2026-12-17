use std::sync::Arc;

use chrono::Utc;
use serde_json::Value;

use super::{client::OpenCodeClient, OpenCodePaths, RateLimits};
use crate::{
    hashing::sha256_hex,
    models::{MetricSource, ProviderDefinition, ProviderErrorKind, ProviderSnapshot},
    providers::{
        api_key::ApiKeyStore, is_account_provider_id, provider_family, CacheIdentity,
        ProviderError, UsageProvider,
    },
    settings::allocate_account_provider_id,
    storage::{Storage, StorageError},
};

const FAMILY: &str = "opencode";

pub(crate) struct Workspace {
    pub id: String,
    pub identity: String,
    store: ApiKeyStore,
    limits: RateLimits,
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
        .map(|(identity, id, _)| Arc::new(Workspace::new(id, identity)) as Arc<dyn UsageProvider>)
        .collect())
}

// Go keys are scoped to one workspace. The quota endpoint does not identify
// the workspace, so only a repeated key can be recognized reliably.
fn fingerprint(key: &str) -> String {
    sha256_hex(key.as_bytes())
}

impl Workspace {
    fn new(id: String, identity: String) -> Self {
        let store = ApiKeyStore::new_with_sources(&id, &[], &[]);
        Self {
            id,
            identity,
            store,
            limits: RateLimits::default(),
        }
    }

    pub fn prepare(storage: &Storage, key: &str) -> Result<Self, String> {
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
        Self::select(storage, key)
    }

    fn select(storage: &Storage, key: &str) -> Result<Self, String> {
        let identity = fingerprint(key);
        let records = storage
            .load_provider_account_records(FAMILY)
            .map_err(|_| "Could not read OpenCode workspaces.")?;
        let id = match records.iter().find(|(known, _, _)| known == &identity) {
            Some((_, id, data))
                if !connected(data)
                    && is_account_provider_id(id)
                    && provider_family(id) == FAMILY =>
            {
                id.clone()
            }
            Some(_) => return Err("This Go key is already connected.".into()),
            None => allocate_account_provider_id(&records, FAMILY, &identity),
        };
        Ok(Self::new(id, identity))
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
                "This Go key changed. Remove the workspace and connect it again.",
            )
            .without_snapshot());
        }
        let quotas = client.quotas(key, &self.limits)?;
        let mut snapshot = super::snapshot(None, quotas, Default::default(), vec![], Utc::now());
        snapshot.provider_id.clone_from(&self.id);
        Ok(snapshot)
    }

    pub fn save(&self, key: &str) -> Result<(), String> {
        self.store
            .save(key)
            .map_err(|_| "Could not save the Go key in the system keyring.".into())
    }

    pub fn forget(id: &str) -> bool {
        ApiKeyStore::new_with_sources(id, &[], &[]).delete().is_ok()
    }
}

impl UsageProvider for Workspace {
    fn definition(&self) -> ProviderDefinition {
        let mut definition = super::definition();
        definition.id.clone_from(&self.id);
        definition.display_name = "OpenCode Workspace".into();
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
    fn is_connected_profile(&self) -> bool {
        true
    }
    fn is_key_profile(&self) -> bool {
        true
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
        let key = self
            .store
            .load()
            .map_err(|_| {
                ProviderError::new(
                    ProviderErrorKind::CredentialStorage,
                    "Could not read the Go key. Check the system keyring.",
                )
            })?
            .ok_or_else(|| {
                ProviderError::new(
                    ProviderErrorKind::Authentication,
                    "Go key missing. Remove the workspace and connect it again.",
                )
            })?;
        self.check(key.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(workspace.limits.check(&workspace.identity).is_err());
        let replaced = Workspace::new(workspace.id.clone(), fingerprint("replacement"));
        assert!(replaced.limits.check(&replaced.identity).is_ok());
    }

    #[test]
    fn workspace_quotas_are_isolated_and_deduplicated_without_storing_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let key = "test-go-workspace";
        let workspace = Workspace::select(&db, key).unwrap();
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
        let start = || {
            use crate::providers::ProviderRegistry;
            let mut base = super::super::definition();
            base.fallback_enabled = true;
            let mut runtimes = ProviderRegistry::from_definitions(vec![base])
                .unwrap()
                .snapshot()
                .runtimes();
            runtimes.extend(saved(&db).unwrap());
            let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
            let (settings, _) =
                crate::settings::SettingsService::new_deferred(db.clone(), registry.clone())
                    .unwrap();
            let settings = Arc::new(settings);
            let service = crate::service::ProviderService::new_with_settings(
                registry,
                db.clone(),
                settings.clone(),
            );
            (service, settings)
        };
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
                    crate::settings::ProfileSource::SavedKey,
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
        assert!(Workspace::select(&db, key).is_err());
        assert_ne!(Workspace::select(&db, "second").unwrap().id, workspace.id);
        assert_eq!(saved(&db).unwrap().len(), 1);
        assert!(!format!("{:?}", db.load_provider_account_records(FAMILY).unwrap()).contains(key));
        let (restored, active) = start();
        assert_eq!(
            active.active_account_identity(&workspace.id).as_deref(),
            Some(workspace.identity.as_str())
        );
        restored
            .change_profile(&workspace.id, &workspace.identity, None)
            .unwrap();
        assert!(!restored.state().providers.contains_key(&workspace.id));
        assert!(saved(&db).unwrap().is_empty());
        assert_eq!(Workspace::select(&db, key).unwrap().id, workspace.id);
    }
}
