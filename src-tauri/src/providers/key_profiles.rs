//! Extra API keys use the primary provider's HTTP client and mapping but
//! never inherit its credential sources or write to its keyring entry.
use std::sync::Arc;

use super::{
    api_key::{self, ApiKeyStore},
    is_account_provider_id, provider_family, CacheIdentity, ProviderError, ProviderRefresh,
    UsageProvider,
};
use crate::{
    hashing::sha256_hex,
    models::{ProviderDefinition, ProviderErrorKind, ProviderSnapshot, SnapshotSource},
    settings::allocate_account_provider_id,
    storage::{Storage, StorageError},
};

pub(super) fn resolver(family: &str) -> Option<fn() -> Option<String>> {
    match family {
        "kimi" => Some(super::kimi::current_identity),
        "minimax" => Some(super::minimax::current_identity),
        "openrouter" => Some(super::openrouter::current_identity),
        "zai" => Some(super::zai::current_identity),
        _ => None,
    }
}

fn connected(data: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(data).is_ok_and(|v| v["savedKey"] == true)
}

fn legacy_tag(tag: &str) -> bool {
    tag.len() == 64 && tag.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Earlier builds identified saved key cards by the token's plain digest.
/// Only rebind a card after checking the original credential. Preserve its
/// provider ID and settings, and leave stale snapshots scoped to the old ID.
pub(crate) fn upgrade_saved_keys(
    storage: &Storage,
    load: impl Fn(&str) -> Option<api_key::SecretString>,
) -> Result<(), StorageError> {
    for (family, old, id, data) in storage.load_all_provider_account_records()? {
        if (family != "opencode" && resolver(&family).is_none())
            || provider_family(&id) != family
            || !is_account_provider_id(&id)
            || !legacy_tag(&old)
            || !serde_json::from_str::<serde_json::Value>(&data)
                .is_ok_and(|v| v["savedKey"] == true && v["console"] != true)
        {
            continue;
        }
        let Some(key) = load(&id) else { continue };
        if sha256_hex(key.as_str().as_bytes()) == old {
            let identity = api_key::fingerprint(&family, key.as_str());
            storage.upgrade_account_record(&family, &old, &identity)?;
        }
    }
    Ok(())
}

// Removed cards have no vault entry. Only the same key can reclaim their
// original slot. Never change an active binding during account selection.
pub(crate) fn records_for_key(
    storage: &Storage,
    family: &str,
    token: &str,
    identity: &str,
) -> Result<Vec<(String, String, String)>, StorageError> {
    let records = storage.load_provider_account_records(family)?;
    if !records.iter().any(|(tag, _, _)| tag == identity)
        && records
            .iter()
            .any(|(tag, _, data)| legacy_tag(tag) && !connected(data))
    {
        let old = sha256_hex(token.as_bytes());
        if records.iter().any(|(tag, id, data)| {
            tag == &old
                && provider_family(id) == family
                && is_account_provider_id(id)
                && !connected(data)
        }) {
            storage.upgrade_account_record(family, &old, identity)?;
            return storage.load_provider_account_records(family);
        }
    }
    Ok(records)
}

pub(super) fn bindings(
    storage: &Storage,
    family: &str,
) -> Result<Vec<(String, String)>, StorageError> {
    Ok(storage
        .load_provider_account_records(family)?
        .into_iter()
        .filter(|(_, id, data)| {
            provider_family(id) == family && is_account_provider_id(id) && connected(data)
        })
        .map(|(identity, id, _)| (id, identity))
        .collect())
}

pub(crate) fn append_saved(
    storage: &Storage,
    runtimes: &mut Vec<Arc<dyn UsageProvider>>,
) -> Result<(), StorageError> {
    let mut saved = Vec::new();
    for primary in runtimes.iter().filter(|p| p.key_source().is_some()) {
        let family = primary.definition().id;
        for (id, identity) in bindings(storage, &family)? {
            let profile = KeyProfile::new(primary.clone(), id, identity);
            saved.push(Arc::new(profile) as Arc<dyn UsageProvider>);
        }
    }
    runtimes.extend(saved);
    Ok(())
}

pub(crate) struct KeyProfile {
    pub id: String,
    pub identity: String,
    primary: Arc<dyn UsageProvider>,
    store: ApiKeyStore,
}

impl KeyProfile {
    #[cfg(test)]
    pub(super) fn with_store(mut self, store: ApiKeyStore) -> Self {
        self.store = store;
        self
    }

    fn new(primary: Arc<dyn UsageProvider>, id: String, identity: String) -> Self {
        let store = ApiKeyStore::new_with_sources(&id, &[], &[]);
        Self {
            id,
            identity,
            primary,
            store,
        }
    }

    pub fn prepare(
        storage: &Storage,
        primary: Arc<dyn UsageProvider>,
        key: &str,
        replace: Option<&str>,
    ) -> Result<Self, String> {
        let family = primary.definition().id;
        let source = primary.key_source().ok_or("Unknown API key provider.")?;
        if key.is_empty()
            || key.len() > 4096
            || key.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err("Enter a valid API key.".into());
        }
        match source.load_key() {
            Ok(current) if current.as_str() == key => {
                return Err("This key is already in use on the default card.".into())
            }
            Err(error) if error.kind() != ProviderErrorKind::Authentication => {
                return Err(error.to_string())
            }
            _ => {}
        }
        let identity = api_key::fingerprint(&family, key);
        let records = records_for_key(storage, &family, key, &identity)
            .map_err(|_| "Could not read saved accounts.")?;
        let valid_id = |id: &str| provider_family(id) == family && is_account_provider_id(id);
        let id = match records.iter().find(|(known, _, _)| known == &identity) {
            Some((_, id, data))
                if valid_id(id)
                    && ((replace.is_none() && !connected(data))
                        || (replace == Some(id.as_str()) && connected(data))) =>
            {
                id.clone()
            }
            Some(_) => return Err("This API key is already linked to another card.".into()),
            None => match replace {
                None => allocate_account_provider_id(&records, &family, &identity),
                Some(id)
                    if valid_id(id)
                        && records
                            .iter()
                            .any(|(_, saved, data)| saved == id && connected(data)) =>
                {
                    id.to_owned()
                }
                Some(_) => return Err("Account changed. Try again.".into()),
            },
        };
        Ok(Self::new(primary, id, identity))
    }

    fn fetch(&self, key: &str) -> Result<ProviderSnapshot, ProviderError> {
        if api_key::fingerprint(provider_family(&self.id), key) != self.identity {
            return Err(missing_key());
        }
        let mut snapshot = self
            .primary
            .key_source()
            .ok_or_else(missing_key)?
            .fetch_usage(key)?;
        snapshot.provider_id.clone_from(&self.id);
        Ok(snapshot)
    }

    pub fn verify(&self, key: &str) -> Result<ProviderRefresh, String> {
        let snapshot = self.fetch(key).map_err(|e| e.to_string())?;
        Ok(ProviderRefresh {
            snapshot,
            cache_identity: Some(self.identity.clone()),
            source: SnapshotSource::Live,
            account: None,
            account_label: None,
        })
    }

    pub fn change_key(
        &self,
        key: &str,
        commit: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        self.store.change_with(Some(key), commit)
    }
}

fn missing_key() -> ProviderError {
    ProviderError::new(
        ProviderErrorKind::Authentication,
        "Replace the saved API key in Accounts.",
    )
    .without_snapshot()
}

impl UsageProvider for KeyProfile {
    fn definition(&self) -> ProviderDefinition {
        let mut definition = self.primary.definition();
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen(&definition.id, &self.id, 1);
        }
        definition.id.clone_from(&self.id);
        definition.display_name.push_str(" Key");
        definition.fallback_enabled = false;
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
    fn supports_account_names(&self) -> bool {
        true
    }
    fn joins_active_refresh(&self) -> bool {
        true
    }
    fn account_identity(&self) -> Option<&str> {
        Some(&self.identity)
    }
    fn cache_identity(&self) -> CacheIdentity<'_> {
        CacheIdentity::Resolved(&self.identity)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|reading| reading.snapshot)
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        api_key::refresh(
            provider_family(&self.id),
            || {
                self.store
                    .load()
                    .map_err(|_| {
                        ProviderError::new(
                            ProviderErrorKind::CredentialStorage,
                            "Could not read the system keyring.",
                        )
                    })?
                    .ok_or_else(missing_key)
            },
            |key| self.fetch(key.as_str()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{kimi, minimax, openrouter, zai, ProviderRegistry};

    #[test]
    fn verified_legacy_cards_keep_names_order_and_tray_pins_across_restarts() {
        use crate::models::{AppSettings, MetricLayout, MetricSection, ProviderLayout};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy.db");
        let db = Storage::open(&path).unwrap();
        let vault = ApiKeyStore::in_memory();
        vault.save("test-credential").unwrap();
        let old = sha256_hex(b"test-credential");
        let payload = r#"{"savedKey":true,"customName":"Team"}"#;
        let mut settings = AppSettings::default();
        let families = ["opencode", "kimi", "zai", "minimax", "openrouter"];
        for family in families {
            let id = format!("{family}@1234abcd");
            db.save_provider_account_record(family, &old, &id, payload)
                .unwrap();
            settings.provider_names.insert(id.clone(), "Team".into());
            settings.providers.push(ProviderLayout {
                metrics: vec![MetricLayout {
                    id: format!("{id}.session"),
                    enabled: true,
                    pinned: true,
                    section: MetricSection::AlwaysVisible,
                }],
                id,
                enabled: true,
                detected: true,
                expanded: false,
            });
        }
        db.save_settings(&settings).unwrap();
        upgrade_saved_keys(&db, |_| vault.load().unwrap()).unwrap();
        drop(db);
        let db = Storage::open(&path).unwrap();
        upgrade_saved_keys(&db, |_| panic!("a migrated key must not be read again")).unwrap();
        assert_eq!(db.load_settings().unwrap(), Some(settings));
        let mut tags = std::collections::HashSet::new();
        for family in families {
            let tag = api_key::fingerprint(family, "test-credential");
            assert_ne!(tag, old);
            assert!(!tag.contains("test-credential"));
            assert!(tags.insert(tag.clone()));
            assert_eq!(
                db.load_provider_account_records(family).unwrap(),
                vec![(tag, format!("{family}@1234abcd"), payload.into())]
            );
        }
    }

    #[test]
    fn migration_skips_console_removed_unavailable_and_mismatched_keys() {
        let dir = tempfile::tempdir().unwrap();
        let db = Storage::open(&dir.path().join("keys.db")).unwrap();
        for (family, data) in [
            ("opencode", r#"{"savedKey":true,"console":true}"#),
            ("zai", "{}"),
            ("codex", r#"{"savedKey":true}"#),
            ("kimi", r#"{"savedKey":true}"#),
            ("minimax", r#"{"savedKey":true}"#),
        ] {
            db.save_provider_account_record(
                family,
                &sha256_hex(b"old"),
                &format!("{family}@1234abcd"),
                data,
            )
            .unwrap();
        }
        let before = db.load_all_provider_account_records().unwrap();
        let vault = ApiKeyStore::in_memory();
        vault.save("different").unwrap();
        upgrade_saved_keys(&db, |id| match id {
            "kimi@1234abcd" => vault.load().unwrap(),
            "minimax@1234abcd" => None,
            _ => panic!("unrelated keyring entry"),
        })
        .unwrap();
        assert_eq!(db.load_all_provider_account_records().unwrap(), before);
    }

    #[test]
    fn saved_card_definitions_and_aliases_are_isolated_for_every_key_source() {
        let dir = tempfile::tempdir().unwrap();
        let db = Storage::open(&dir.path().join("keys.db")).unwrap();
        let mut fallback = crate::providers::opencode::definition();
        fallback.fallback_enabled = true;
        let mut runtimes = ProviderRegistry::from_definitions(vec![fallback])
            .unwrap()
            .snapshot()
            .runtimes();
        runtimes.push(Arc::new(kimi::KimiProvider::new().unwrap()));
        runtimes.push(Arc::new(minimax::MiniMaxProvider::new().unwrap()));
        runtimes.push(Arc::new(openrouter::OpenRouterProvider::new().unwrap()));
        runtimes.push(Arc::new(zai::ZaiProvider::new()));
        let families = ["kimi", "minimax", "openrouter", "zai"];
        for family in families {
            for suffix in ["1234abcd", "1111abcd"] {
                db.save_provider_account_record(
                    family,
                    suffix,
                    &format!("{family}@{suffix}"),
                    r#"{"savedKey":true}"#,
                )
                .unwrap();
            }
            db.save_provider_account_record(family, "removed", &format!("{family}@2222abcd"), "{}")
                .unwrap();
        }
        append_saved(&db, &mut runtimes).unwrap();
        let registry = ProviderRegistry::new(runtimes).unwrap();
        let view = registry.snapshot();
        assert_eq!(view.catalog().key_profile_ids.len(), 8);
        for family in families {
            let first = format!("{family}@1234abcd");
            let second = format!("{family}@1111abcd");
            assert_ne!(
                view.catalog().account_aliases[&first],
                view.catalog().account_aliases[&second]
            );
            assert!(view
                .catalog()
                .api_key_provider_ids
                .contains(&family.to_owned()));
            assert!(!view.catalog().api_key_provider_ids.contains(&first));
            let definition = view.runtime(&first).unwrap().definition();
            assert!(definition.display_name.ends_with(" Key"));
            assert!(definition
                .metrics
                .iter()
                .all(|m| m.id.starts_with(&format!("{first}."))));
            assert!(view.has_profile(family, "1234abcd"));
            assert!(!view.has_profile(family, "removed"));
        }
    }
}
