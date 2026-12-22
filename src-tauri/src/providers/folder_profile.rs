use std::path::PathBuf;

use super::{is_account_provider_id, provider_family, AccountRefresh, ProviderRefresh};
use crate::{
    models::{ProviderDefinition, ProviderSnapshot, SnapshotSource},
    settings::allocate_account_provider_id,
    storage::{Storage, StorageError},
};

pub(super) struct FolderProfile {
    pub id: String,
    pub identity: String,
}

impl FolderProfile {
    pub fn resolve(storage: &Storage, family: &str, identity: String) -> Result<Self, String> {
        let records = storage
            .load_provider_account_records(family)
            .map_err(|_| "Could not read saved profiles.")?;
        let id = records
            .iter()
            .find(|(key, id, _)| {
                key == &identity && provider_family(id) == family && is_account_provider_id(id)
            })
            .map(|(_, id, _)| id.clone())
            .unwrap_or_else(|| allocate_account_provider_id(&records, family, &identity));
        Ok(Self { id, identity })
    }

    pub fn saved(storage: &Storage, family: &str) -> Result<Vec<(Self, PathBuf)>, StorageError> {
        Ok(storage
            .load_provider_account_records(family)?
            .into_iter()
            .filter_map(|(identity, id, payload)| {
                let data = serde_json::from_str::<serde_json::Value>(&payload).ok()?;
                let path = PathBuf::from(data["profileHome"].as_str()?);
                (path.is_absolute()
                    && provider_family(&id) == family
                    && is_account_provider_id(&id))
                .then_some((Self { id, identity }, path))
            })
            .collect())
    }

    pub fn definition(&self, mut definition: ProviderDefinition) -> ProviderDefinition {
        for metric in &mut definition.metrics {
            metric.id = metric.id.replacen(&definition.id, &self.id, 1);
        }
        definition.id.clone_from(&self.id);
        definition.display_name.push_str(" Account");
        definition
    }
}

// Only the automatic card changes its account when the active CLI or desktop login changes.
pub(super) fn verified_reading(
    family: &'static str,
    profile: Option<&FolderProfile>,
    mut snapshot: ProviderSnapshot,
    identity: String,
    account_label: Option<String>,
) -> ProviderRefresh {
    let account = if let Some(profile) = profile {
        snapshot.provider_id.clone_from(&profile.id);
        None
    } else {
        Some(AccountRefresh {
            family,
            provider_id: family,
            identity: identity.clone(),
        })
    };
    ProviderRefresh {
        snapshot,
        cache_identity: Some(identity),
        account_label,
        account,
        source: SnapshotSource::Live,
    }
}
