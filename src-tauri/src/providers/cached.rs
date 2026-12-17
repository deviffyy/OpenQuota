//! Read the same account-scoped cache as the desktop without constructing network clients.
use super::{
    antigravity, claude, codex, copilot, cursor, devin, grok, kimi, minimax, opencode, openrouter,
    provider_family, zai, CacheIdentity,
};
use crate::{
    models::{ProviderDefinition, ProviderLayout, ProviderSnapshot},
    storage::{Storage, StorageError},
};
use chrono::{DateTime, Utc};
use std::collections::HashMap;

pub(crate) fn definitions() -> Vec<ProviderDefinition> {
    vec![
        claude::definition(),
        codex::definition(),
        cursor::definition(),
        antigravity::definition(),
        copilot::definition(),
        devin::definition(),
        grok::definition(),
        opencode::definition(),
        openrouter::definition(),
        zai::definition(),
        kimi::definition(),
        minimax::definition(),
    ]
}

#[derive(Default)]
pub(crate) struct Readings {
    pub snapshots: HashMap<String, ProviderSnapshot>,
    pub covered: bool,
}

pub(crate) fn read(
    storage: &Storage,
    family: &str,
    layouts: &[&ProviderLayout],
    now: DateTime<Utc>,
) -> Result<Readings, StorageError> {
    let automatic = layouts.iter().any(|layout| layout.id == family);
    let keyed = |resolve: fn() -> Option<String>| {
        scoped(
            storage,
            family,
            layouts,
            automatic.then(resolve).flatten(),
            Vec::new(),
        )
    };
    match family {
        "claude" => Ok(Readings {
            snapshots: claude::cached_readings(storage, now)?
                .into_iter()
                .map(|row| (row.provider_id.clone(), row))
                .collect(),
            covered: false,
        }),
        "codex" => scoped(
            storage,
            family,
            layouts,
            automatic.then(codex::current_identity).flatten(),
            codex::profiles::cache_bindings(storage)?,
        ),
        "opencode" => scoped(
            storage,
            family,
            layouts,
            automatic
                .then(opencode::OpenCodeProvider::current_identity)
                .flatten(),
            opencode::workspaces::bindings(storage)?
                .into_iter()
                .map(|(identity, id, _)| (id, identity))
                .collect(),
        ),
        "kimi" => keyed(kimi::current_identity),
        "minimax" => keyed(minimax::current_identity),
        "openrouter" => keyed(openrouter::current_identity),
        "zai" => keyed(zai::current_identity),
        _ => {
            let mut readings = Readings::default();
            if automatic {
                if let Some(snapshot) =
                    storage.load_snapshot_for_identity(family, CacheIdentity::Unscoped)?
                {
                    readings.snapshots.insert(family.to_owned(), snapshot);
                }
            }
            Ok(readings)
        }
    }
}

fn scoped(
    storage: &Storage,
    family: &str,
    layouts: &[&ProviderLayout],
    current: Option<String>,
    bindings: Vec<(String, String)>,
) -> Result<Readings, StorageError> {
    let mut readings = Readings::default();
    let mut identities: HashMap<_, _> = bindings.into_iter().collect();
    if let Some(identity) = current {
        if identities.values().any(|other| other == &identity) {
            readings.covered = true;
        } else {
            identities.insert(family.to_owned(), identity);
        }
    }
    for layout in layouts {
        if provider_family(&layout.id) != family {
            continue;
        }
        let Some(identity) = identities.get(&layout.id) else {
            continue;
        };
        if let Some(snapshot) =
            storage.load_snapshot_for_identity(&layout.id, CacheIdentity::Resolved(identity))?
        {
            readings.snapshots.insert(layout.id.clone(), snapshot);
        }
    }
    Ok(readings)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_cache_needs_current_identity_and_a_saved_match_is_only_shown_once() {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("cache.db")).unwrap();
        for family in ["codex", "opencode", "kimi", "minimax", "openrouter", "zai"] {
            let id = format!("{family}@12345678");
            let layout = |id: &str| ProviderLayout {
                id: id.into(),
                enabled: true,
                detected: true,
                expanded: true,
                metrics: vec![],
            };
            let default = layout(family);
            let profile = layout(&id);
            for row in [&default, &profile] {
                storage
                    .save_snapshot_for_identity(
                        &ProviderSnapshot {
                            provider_id: row.id.clone(),
                            plan: None,
                            quotas: Vec::new(),
                            value_metrics: Vec::new(),
                            status_metrics: Vec::new(),
                            notices: Vec::new(),
                            usage: Default::default(),
                            warnings: Vec::new(),
                            refreshed_at: Utc::now(),
                        },
                        Some("one"),
                    )
                    .unwrap();
            }
            for identity in [None, Some("another".to_owned())] {
                assert!(scoped(&storage, family, &[&default], identity, vec![])
                    .unwrap()
                    .snapshots
                    .is_empty());
            }
            let bindings = vec![(id.clone(), "one".to_owned())];
            let result = scoped(
                &storage,
                family,
                &[&default, &profile],
                Some("one".to_owned()),
                bindings,
            )
            .unwrap();
            assert!(result.covered);
            assert_eq!(result.snapshots.len(), 1);
            assert!(result.snapshots.contains_key(&id));
        }
    }
}
