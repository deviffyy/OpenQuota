mod auth;
mod client;
mod mapper;

use std::sync::Arc;

use chrono::Utc;
use reqwest::StatusCode;
use thiserror::Error;

use crate::models::{
    ApiKeyStatus, MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind,
    ProviderLink, ProviderSnapshot, UsageHistory,
};

use self::{
    auth::KimiAuthStore,
    client::{EndpointResponse, KimiClient},
    mapper::map_usage,
};

use super::{ProviderError, UsageProvider};

pub(super) fn current_identity() -> Option<String> {
    KimiAuthStore::new()
        .load()
        .ok()
        .flatten()
        .map(|key| super::api_key::fingerprint("kimi", key.as_str()))
}

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "kimi".into(),
        display_name: "Kimi".into(),
        short_name: "K".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![
            ProviderLink::new("Dashboard", "https://www.kimi.com/code/console"),
            ProviderLink::new("API Keys", "https://www.kimi.com/code/console"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "kimi.session",
                "Session",
                "session",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "S",
            ),
            MetricDefinition::quota(
                "kimi.weekly",
                "Weekly",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "W",
            ),
        ],
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub(super) enum KimiError {
    #[error("Add a Kimi API key in Customize or set KIMI_API_KEY.")]
    MissingKey,
    #[error("The Kimi API key is invalid. Check it in the Kimi Code console.")]
    InvalidKey,
    #[error("Could not reach Kimi. Check your internet connection.")]
    ConnectionFailed,
    #[error("Kimi usage data is temporarily unavailable.")]
    InvalidResponse,
    #[error("Kimi request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error(transparent)]
    RateLimited(#[from] super::rate_limit::RateLimited),
    #[error("The Kimi API key could not be read or updated.")]
    CredentialStorage,
}

impl From<KimiError> for ProviderError {
    fn from(error: KimiError) -> Self {
        let kind = match error {
            KimiError::MissingKey | KimiError::InvalidKey => ProviderErrorKind::Authentication,
            KimiError::ConnectionFailed => ProviderErrorKind::Network,
            KimiError::RequestFailed(429) | KimiError::RateLimited(_) => {
                ProviderErrorKind::RateLimited
            }
            KimiError::RequestFailed(401) => ProviderErrorKind::Authentication,
            KimiError::RequestFailed(403) => ProviderErrorKind::Permission,
            KimiError::RequestFailed(_) | KimiError::InvalidResponse => {
                ProviderErrorKind::InvalidResponse
            }
            KimiError::CredentialStorage => ProviderErrorKind::CredentialStorage,
        };
        ProviderError::new(kind, error.to_string())
    }
}

pub struct KimiProvider {
    auth: KimiAuthStore,
    client: Arc<KimiClient>,
}

impl KimiProvider {
    pub fn new() -> Result<Self, ProviderError> {
        Ok(Self {
            auth: KimiAuthStore::new(),
            client: Arc::new(KimiClient::new().map_err(ProviderError::from)?),
        })
    }

    #[cfg(test)]
    fn with_dependencies(auth: KimiAuthStore, client: KimiClient) -> Self {
        Self {
            auth,
            client: Arc::new(client),
        }
    }
}
impl super::api_key::KeySource for KimiProvider {
    fn load_key(&self) -> Result<super::api_key::SecretString, ProviderError> {
        self.auth
            .load()
            .map_err(ProviderError::from)?
            .ok_or_else(|| KimiError::MissingKey.into())
    }

    fn fetch_usage(&self, api_key: &str) -> Result<ProviderSnapshot, ProviderError> {
        let response = required_response(self.client.fetch(api_key))?;
        let mapped = map_usage(&response.body)?;
        Ok(ProviderSnapshot {
            provider_id: "kimi".into(),
            plan: mapped.plan,
            quotas: mapped.quotas,
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        })
    }
}

impl UsageProvider for KimiProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        self.auth.has_local_credentials()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        self.refresh_for_service().map(|reading| reading.snapshot)
    }

    fn cache_identity(&self) -> super::CacheIdentity<'_> {
        super::CacheIdentity::Unavailable
    }

    fn key_source(&self) -> Option<&dyn super::api_key::KeySource> {
        Some(self)
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        Some(self.auth.status().map_err(ProviderError::from))
    }

    fn save_api_key(&self, value: &str) -> Result<(), ProviderError> {
        self.auth.save(value).map_err(ProviderError::from)
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        self.auth.delete().map_err(ProviderError::from)
    }
}

fn required_response(
    response: Result<EndpointResponse, KimiError>,
) -> Result<EndpointResponse, KimiError> {
    let response = response?;
    if matches!(response.status, StatusCode::UNAUTHORIZED) {
        return Err(KimiError::InvalidKey);
    }
    if !response.status.is_success() {
        return Err(KimiError::RequestFailed(response.status.as_u16()));
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        sync::{Arc, Mutex},
        time::Duration,
    };

    use crate::{
        models::ProviderErrorKind,
        providers::{api_key::*, test_http, UsageProvider},
    };

    use super::{auth::KimiAuthStore, client::KimiClient, definition, KimiProvider};

    #[derive(Default)]
    struct MemorySecrets(Mutex<HashMap<String, Vec<u8>>>);

    impl SecretBackend for MemorySecrets {
        fn read(&self, account: &str) -> Result<Option<SecretBytes>, String> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(account)
                .cloned()
                .map(SecretBytes::new))
        }
        fn write(&self, account: &str, value: &[u8]) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_owned(), value.to_vec());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    struct Environment(HashMap<String, String>);
    impl EnvironmentReader for Environment {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    fn auth(key: Option<&str>) -> KimiAuthStore {
        KimiAuthStore::with_store(ApiKeyStore::with_backends(
            "kimi",
            "KIMI_API_KEY",
            Arc::new(MemorySecrets::default()),
            Arc::new(Environment(
                key.map(|value| HashMap::from([("KIMI_API_KEY".into(), value.into())]))
                    .unwrap_or_default(),
            )),
        ))
    }

    const QUOTA_BODY: &str = r#"{"user":{"membership":{"level":"LEVEL_BASIC"}},
        "usage":{"limit":"100","used":"25","resetTime":"2026-08-10T02:17:43.139020Z"},
        "limits":[{"window":{"duration":300,"timeUnit":"TIME_UNIT_MINUTE"},
        "detail":{"limit":"100","remaining":"80","resetTime":"2026-08-07T06:17:43.139020Z"}}]}"#;

    #[test]
    fn service_readings_and_failures_belong_to_the_effective_key() {
        let auth = auth(None);
        let read = |status| {
            KimiProvider::with_dependencies(
                auth.clone(),
                KimiClient::for_test(
                    &test_http::serve_once(status, &[], QUOTA_BODY),
                    Duration::from_secs(2),
                ),
            )
            .refresh_for_service()
        };
        auth.save("first-test-key").unwrap();
        let first = read(200)
            .unwrap()
            .cache_identity
            .expect("key-bound reading");
        assert!(!first.contains("first-test-key"));
        let unavailable = read(429).err().unwrap();
        assert_eq!(unavailable.attempted_identity.as_ref(), Some(&first));
        assert!(!unavailable.discards_snapshot());

        auth.save("next-test-key").unwrap();
        let second = read(200).unwrap().cache_identity.unwrap();
        assert_ne!(first, second);
        for status in [401, 403, 429, 500] {
            let error = read(status).err().unwrap();
            assert_eq!(error.attempted_identity.as_ref(), Some(&second));
            assert_eq!(error.discards_snapshot(), matches!(status, 401 | 403));
            assert!(!format!("{error:?}").contains("next-test-key"));
        }
        auth.delete().unwrap();
        assert!(read(200).err().unwrap().discards_snapshot());
    }

    #[test]
    fn saved_key_lifecycle_keeps_the_automatic_card_and_keyring_separate() {
        use crate::{
            providers::{
                key_profiles::{self, KeyProfile},
                ProviderRegistry,
            },
            service::ProviderService,
            settings::{ProfileSource, SettingsService},
            storage::Storage,
        };
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Storage::open(&dir.path().join("test.db")).unwrap());
        let auth = auth(Some("automatic-key"));
        let primary = |status| {
            Arc::new(KimiProvider::with_dependencies(
                auth.clone(),
                KimiClient::for_test(
                    &test_http::serve_once(status, &[], QUOTA_BODY),
                    Duration::from_secs(2),
                ),
            )) as Arc<dyn UsageProvider>
        };
        let base = primary(200);
        let start = || {
            let mut fallback = crate::providers::opencode::definition();
            fallback.fallback_enabled = true;
            let mut runtimes = ProviderRegistry::from_definitions(vec![fallback])
                .unwrap()
                .snapshot()
                .runtimes();
            runtimes.push(base.clone());
            key_profiles::append_saved(&db, &mut runtimes).unwrap();
            let registry = Arc::new(ProviderRegistry::new(runtimes).unwrap());
            let (settings, _) =
                SettingsService::new_deferred(db.clone(), registry.clone()).unwrap();
            let settings = Arc::new(settings);
            (
                ProviderService::new_with_settings(registry, db.clone(), settings.clone()),
                settings,
            )
        };
        let vault = ApiKeyStore::in_memory();
        let prepare = |primary, key: &str, replace: Option<&str>| {
            KeyProfile::prepare(&db, primary, key, replace)
                .map(|p| Arc::new(p.with_store(vault.clone())))
        };
        for invalid in ["", "two words", "automatic-key"] {
            assert!(prepare(base.clone(), invalid, None).is_err());
        }
        let (service, settings) = start();
        let service = Arc::new(service);
        auth.save("work-key").unwrap();
        // Saving through the app enables the automatic card before refreshing it.
        settings
            .reconcile_provider_credential_state("kimi", true, true)
            .unwrap();
        let previous = tauri::async_runtime::block_on(service.refresh("kimi", true));
        assert!(previous.snapshot.is_some());
        auth.delete().unwrap();
        let profile = prepare(primary(200), "work-key", None).unwrap();
        let id = profile.id.as_str();
        let reading = profile.verify("work-key").unwrap();
        assert!(vault.load().unwrap().is_none());
        profile
            .change_key("work-key", || {
                service.change_profile(
                    id,
                    &profile.identity,
                    Some((
                        profile.clone(),
                        ProfileSource::SavedKey(Some(" Team ")),
                        reading,
                    )),
                )
            })
            .unwrap();
        assert!(settings.enabled_provider_ids().contains(&id.to_owned()));
        assert!(service.state().providers["kimi"].covered);
        assert!(prepare(base.clone(), "work-key", None).is_err());
        assert!(
            !format!("{:?}", db.load_provider_account_records("kimi").unwrap())
                .contains("work-key")
        );
        assert_eq!(auth.load().unwrap().unwrap().as_str(), "automatic-key");
        let (restored, settings) = start();
        assert_eq!(settings.get().provider_names[id], "Team");
        assert_eq!(
            restored.state().providers[id]
                .snapshot
                .as_ref()
                .unwrap()
                .quotas
                .len(),
            2
        );
        assert_eq!(
            settings.active_account_identity(id).as_deref(),
            Some(profile.identity.as_str())
        );

        // A later automatic switch must stop before the network request.
        auth.save("work-key").unwrap();
        let covered = base
            .refresh_for_catalog(&settings.registry().snapshot())
            .err()
            .unwrap();
        assert!(covered.covered && covered.discards_snapshot());
        auth.delete().unwrap();
        let failed = prepare(primary(401), "bad-key", Some(id)).unwrap();
        assert!(failed.verify("bad-key").is_err());
        assert_eq!(vault.load().unwrap().unwrap().as_str(), "work-key");

        let replacement = prepare(primary(200), "new-key", Some(id)).unwrap();
        assert_eq!(replacement.id, id);
        assert!(replacement
            .change_key("new-key", || Err("Write failed".into()))
            .is_err());
        assert_eq!(vault.load().unwrap().unwrap().as_str(), "work-key");
        let next = replacement.verify("new-key").unwrap();
        replacement
            .change_key("new-key", || {
                restored.change_profile(
                    id,
                    &replacement.identity,
                    Some((
                        replacement.clone(),
                        ProfileSource::ReplaceKey(&profile.identity),
                        next,
                    )),
                )
            })
            .unwrap();
        assert!(profile.refresh().unwrap_err().discards_snapshot());
        assert_eq!(settings.get().provider_names[id], "Team");
        assert!(restored
            .change_profile(id, &profile.identity, None)
            .is_err());
        assert_eq!(vault.load().unwrap().unwrap().as_str(), "new-key");
        vault
            .change_with(None, || {
                restored.change_profile(id, &replacement.identity, None)
            })
            .unwrap();
        assert!(vault.load().unwrap().is_none());
        assert!(key_profiles::bindings(&db, "kimi").unwrap().is_empty());
        assert!(!restored.state().providers.contains_key(id));
        assert_eq!(prepare(base, "new-key", None).unwrap().id, id);
    }

    #[test]
    fn refresh_maps_usage_and_window() {
        let url = test_http::serve_once(200, &[], QUOTA_BODY);
        let provider = KimiProvider::with_dependencies(
            auth(Some("secret")),
            KimiClient::for_test(&url, Duration::from_secs(1)),
        );

        let snapshot = provider.refresh().unwrap();
        assert_eq!(snapshot.provider_id, "kimi");
        assert_eq!(snapshot.plan.as_deref(), Some("Basic"));
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["session", "weekly"]
        );
    }

    #[test]
    fn repeated_refresh_waits_only_for_the_limited_key() {
        let auth = auth(Some("key-a"));
        let provider = KimiProvider::with_dependencies(
            auth.clone(),
            KimiClient::for_test(
                &test_http::serve_once(429, &[("Retry-After", "600")], "{}"),
                Duration::from_secs(1),
            ),
        );
        let first = provider.refresh().unwrap_err();
        assert_eq!(first.kind(), ProviderErrorKind::RateLimited);
        // The one-shot listener has closed. A second HTTP attempt would fail.
        let deferred = provider.refresh().unwrap_err();
        assert_eq!(deferred.kind(), ProviderErrorKind::RateLimited);
        assert_eq!(first.to_string(), deferred.to_string());
        assert!(!first.to_string().contains("key-a"));
        auth.save("key-b").unwrap();
        assert_eq!(
            provider.refresh().unwrap_err().kind(),
            ProviderErrorKind::Network
        );
        auth.delete().unwrap();
        assert_eq!(
            provider.refresh().unwrap_err().kind(),
            ProviderErrorKind::RateLimited
        );
    }

    #[test]
    fn missing_invalid_and_rate_limited_keys_are_distinct() {
        let missing = KimiProvider::with_dependencies(
            auth(None),
            KimiClient::for_test(
                &test_http::serve_once(200, &[], QUOTA_BODY),
                Duration::from_secs(1),
            ),
        )
        .refresh()
        .unwrap_err();
        assert_eq!(missing.kind(), ProviderErrorKind::Authentication);

        let invalid = KimiProvider::with_dependencies(
            auth(Some("bad-key")),
            KimiClient::for_test(
                &test_http::serve_once(401, &[], "{}"),
                Duration::from_secs(1),
            ),
        )
        .refresh()
        .unwrap_err();
        assert_eq!(invalid.kind(), ProviderErrorKind::Authentication);
        assert!(!invalid.to_string().contains("bad-key"));

        let forbidden = KimiProvider::with_dependencies(
            auth(Some("secret")),
            KimiClient::for_test(
                &test_http::serve_once(403, &[], "{}"),
                Duration::from_secs(1),
            ),
        )
        .refresh()
        .unwrap_err();
        assert_eq!(forbidden.kind(), ProviderErrorKind::Permission);

        let rate_limited = KimiProvider::with_dependencies(
            auth(Some("secret")),
            KimiClient::for_test(
                &test_http::serve_once(429, &[], "{}"),
                Duration::from_secs(1),
            ),
        )
        .refresh()
        .unwrap_err();
        assert_eq!(rate_limited.kind(), ProviderErrorKind::RateLimited);
    }

    #[test]
    fn definition_exposes_expected_identity_and_metrics() {
        let definition = definition();
        assert_eq!(definition.id, "kimi");
        assert_eq!(definition.display_name, "Kimi");
        assert_eq!(
            definition
                .links
                .iter()
                .map(|link| link.label.as_str())
                .collect::<Vec<_>>(),
            ["Dashboard", "API Keys"]
        );
    }
}
