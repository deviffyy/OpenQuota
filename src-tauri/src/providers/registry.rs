use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, RwLock},
};

use crate::models::{MetricSection, MetricSource, ProviderCatalog, ProviderDefinition};

use super::{CacheIdentity, UsageProvider};

const MAX_DEFAULT_PINS: usize = 2;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProviderRegistryError {
    #[error("Provider registry contains no providers.")]
    Empty,
    #[error("Provider definition is invalid: {0}")]
    Invalid(String),
}

pub struct ProviderRegistry(RwLock<Arc<RegistrySnapshot>>);

pub struct RegistrySnapshot {
    runtimes: HashMap<String, Arc<dyn UsageProvider>>,
    catalog: ProviderCatalog,
    definition_indices: HashMap<String, usize>,
    metric_indices: HashMap<String, (usize, usize)>,
}

impl ProviderRegistry {
    pub fn new(providers: Vec<Arc<dyn UsageProvider>>) -> Result<Self, ProviderRegistryError> {
        if providers.is_empty() {
            return Err(ProviderRegistryError::Empty);
        }

        let mut runtimes = HashMap::new();
        let mut definitions = Vec::with_capacity(providers.len());
        let mut definition_indices = HashMap::new();
        let mut metric_indices = HashMap::new();
        let mut metric_owners = BTreeMap::<String, String>::new();
        let mut api_key_provider_ids = Vec::new();
        let mut profile_provider_ids = Vec::new();
        let mut local_profile_ids = Vec::new();
        let mut browser_profile_ids = Vec::new();
        let mut key_profile_ids = Vec::new();

        for provider in providers {
            let mut definition = provider.definition();
            definition.links = definition
                .links
                .iter()
                .filter_map(crate::models::ProviderLink::visible)
                .collect();
            if runtimes.contains_key(&definition.id) {
                return Err(invalid(format!(
                    "duplicate provider id `{}`",
                    definition.id
                )));
            }
            validate_definition(&definition, &metric_owners)?;
            let provider_index = definitions.len();
            definition_indices.insert(definition.id.clone(), provider_index);
            for (metric_index, metric) in definition.metrics.iter().enumerate() {
                metric_owners.insert(metric.id.clone(), definition.id.clone());
                metric_indices.insert(metric.id.clone(), (provider_index, metric_index));
            }
            if provider.supports_api_key_configuration() {
                api_key_provider_ids.push(definition.id.clone());
            }
            if provider.is_connected_profile() {
                profile_provider_ids.push(definition.id.clone());
            }
            if provider.is_local_profile() {
                local_profile_ids.push(definition.id.clone());
            }
            if provider.is_browser_profile() {
                browser_profile_ids.push(definition.id.clone());
            }
            if provider.is_key_profile() {
                key_profile_ids.push(definition.id.clone());
            }
            runtimes.insert(definition.id.clone(), provider);
            definitions.push(definition);
        }
        // Keep the tray, notifications and exports distinct without using login emails.
        let mut families = BTreeMap::<_, Vec<_>>::new();
        for id in definitions
            .iter()
            .map(|d| &d.id)
            .filter(|id| super::is_account_provider_id(id))
        {
            families
                .entry(super::provider_family(id).to_owned())
                .or_default()
                .push(definition_indices[id]);
        }
        let mut account_aliases = BTreeMap::new();
        for (family, mut indices) in families {
            // A newly linked account is inserted next to the default, but
            // persistent records load by ID. Number the same set consistently
            // without changing the dashboard or registry order.
            indices.sort_unstable_by_key(|&index| definitions[index].id.as_str());
            let kind = if api_key_provider_ids.contains(&family) {
                "Key"
            } else {
                "Account"
            };
            let prefix = definition_indices
                .get(&family)
                .map(|&slot| format!("{} ", definitions[slot].display_name))
                .unwrap_or_default();
            for (index, &slot) in indices.iter().enumerate() {
                let definition = &mut definitions[slot];
                let alias = format!("{prefix}{kind} {}", index + 1);
                if indices.len() > 1
                    && (profile_provider_ids.contains(&definition.id)
                        || matches!(family.as_str(), "cursor" | "grok"))
                {
                    definition.display_name.clone_from(&alias);
                }
                account_aliases.insert(definition.id.clone(), alias);
            }
        }
        if !definitions
            .iter()
            .any(|definition| definition.fallback_enabled)
        {
            return Err(invalid("registry has no fallback-enabled provider"));
        }

        Ok(Self(RwLock::new(Arc::new(RegistrySnapshot {
            runtimes,
            catalog: ProviderCatalog {
                cli_sign_in_families: definitions
                    .iter()
                    .filter(|d| {
                        matches!(d.id.as_str(), "antigravity" | "devin" | "grok" | "cursor")
                            || (d.id == "copilot" && super::copilot::login::client_id().is_some())
                    })
                    .map(|d| d.id.clone())
                    .collect(),
                device_code_families: definitions
                    .iter()
                    .filter(|d| matches!(d.id.as_str(), "codex" | "grok"))
                    .map(|d| d.id.clone())
                    .collect(),
                google_sign_in_families: definitions
                    .iter()
                    .filter(|d| d.id == "antigravity")
                    .map(|d| d.id.clone())
                    .collect(),
                profile_folder_families: definitions
                    .iter()
                    .filter(|d| matches!(d.id.as_str(), "cursor" | "grok"))
                    .map(|d| d.id.clone())
                    .collect(),
                credential_file_families: definitions
                    .iter()
                    .filter(|d| d.id == "devin")
                    .map(|d| d.id.clone())
                    .collect(),
                github_cli_families: definitions
                    .iter()
                    .filter(|d| d.id == "copilot")
                    .map(|d| d.id.clone())
                    .collect(),
                activity_families: definitions
                    .iter()
                    .filter(|d| d.id == "codex")
                    .map(|d| d.id.clone())
                    .collect(),
                combinable_families: definitions
                    .iter()
                    .filter(|d| matches!(d.id.as_str(), "claude" | "codex"))
                    .map(|d| d.id.clone())
                    .collect(),
                providers: definitions,
                account_aliases,
                api_key_provider_ids,
                profile_provider_ids,
                local_profile_ids,
                browser_profile_ids,
                key_profile_ids,
            },
            definition_indices,
            metric_indices,
        }))))
    }

    pub fn snapshot(&self) -> Arc<RegistrySnapshot> {
        self.0.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(crate) fn replace(&self, next: Self) {
        *self.0.write().unwrap_or_else(|e| e.into_inner()) = next.snapshot();
    }

    pub fn runtime(&self, id: &str) -> Option<Arc<dyn UsageProvider>> {
        self.snapshot().runtime(id)
    }

    pub fn catalog(&self) -> ProviderCatalog {
        self.snapshot().catalog.clone()
    }

    pub fn definition(&self, id: &str) -> Option<ProviderDefinition> {
        self.snapshot().definition(id).cloned()
    }

    pub fn supports_account_names(&self, id: &str) -> bool {
        self.snapshot().supports_account_names(id)
    }

    pub fn observed_account_provider_ids(&self) -> Vec<String> {
        self.snapshot().observed_account_provider_ids()
    }
}

impl RegistrySnapshot {
    pub(crate) fn covered_at_launch(&self, id: &str) -> bool {
        self.cache_identity(id)
            .resolved_value()
            .is_some_and(|identity| self.has_profile(id, identity))
    }

    pub(crate) fn has_profile(&self, id: &str, identity: &str) -> bool {
        self.catalog
            .profile_provider_ids
            .iter()
            .chain(&self.catalog.local_profile_ids)
            .any(|profile| {
                super::provider_family(profile) == id
                    && self
                        .runtime(profile)
                        .is_some_and(|runtime| runtime.account_identity() == Some(identity))
            })
    }

    pub fn runtimes(&self) -> Vec<Arc<dyn UsageProvider>> {
        self.catalog
            .providers
            .iter()
            .filter_map(|def| self.runtime(&def.id))
            .collect()
    }

    pub fn catalog(&self) -> &ProviderCatalog {
        &self.catalog
    }

    pub fn runtime(&self, id: &str) -> Option<Arc<dyn UsageProvider>> {
        self.runtimes.get(id).cloned()
    }

    pub fn definition(&self, id: &str) -> Option<&ProviderDefinition> {
        self.definition_indices
            .get(id)
            .and_then(|index| self.catalog.providers.get(*index))
    }

    pub(crate) fn identifies_login_remotely(&self, family: &str) -> bool {
        self.catalog
            .github_cli_families
            .iter()
            .chain(&self.catalog.credential_file_families)
            .chain(&self.catalog.profile_folder_families)
            .chain(&self.catalog.google_sign_in_families)
            .any(|id| id == family)
    }

    pub(crate) fn has_login_profiles(&self, family: &str) -> bool {
        self.catalog
            .profile_provider_ids
            .iter()
            .chain(&self.catalog.local_profile_ids)
            .any(|id| {
                super::provider_family(id) == family && !self.catalog.key_profile_ids.contains(id)
            })
    }

    pub(crate) fn has_profiles(&self, family: &str) -> bool {
        self.catalog
            .profile_provider_ids
            .iter()
            .chain(&self.catalog.local_profile_ids)
            .any(|id| super::provider_family(id) == family)
    }

    pub fn cache_identity(&self, id: &str) -> CacheIdentity<'_> {
        if self.identifies_login_remotely(id) && self.has_login_profiles(id) {
            // The current automatic login cannot be confirmed before the first response.
            return CacheIdentity::Unavailable;
        }
        self.runtimes
            .get(id)
            .map(|runtime| runtime.cache_identity())
            .unwrap_or(CacheIdentity::Unscoped)
    }

    pub fn supports_account_names(&self, id: &str) -> bool {
        self.runtimes
            .get(id)
            .is_some_and(|runtime| runtime.supports_account_names())
    }

    pub fn observed_account_provider_ids(&self) -> Vec<String> {
        self.catalog
            .providers
            .iter()
            .filter(|definition| {
                self.runtimes
                    .get(&definition.id)
                    .is_some_and(|runtime| runtime.account_identity().is_some())
            })
            .map(|definition| definition.id.clone())
            .collect()
    }

    // A merged Cursor pool replaces the two default meters. Resolve it by
    // source so saved accounts use their own metric ids.
    pub fn single_pool_pin(
        &self,
        layout: &crate::models::ProviderLayout,
        snapshot: &crate::models::ProviderSnapshot,
    ) -> Option<&str> {
        if super::provider_family(&layout.id) != "cursor" || snapshot.provider_id != layout.id {
            return None;
        }
        let reports = |id: &str| snapshot.quotas.iter().any(|q| q.id == id);
        if !reports("usage") || reports("auto") || reports("api") {
            return None;
        }
        let metrics = &self.definition(&layout.id)?.metrics;
        let quota = |id: &str| {
            metrics.iter().find(
                |m| matches!(&m.source, MetricSource::Quota { source_id, .. } if source_id == id),
            )
        };
        let auto = quota("auto")?;
        let api = quota("api")?;
        let pool = quota("usage")?;
        let pinned = |id: &str| layout.metrics.iter().any(|m| m.id == id && m.pinned);
        (layout.metrics.iter().filter(|m| m.pinned).count() == 2
            && pinned(&auto.id)
            && pinned(&api.id)
            && layout.metrics.iter().any(|m| m.id == pool.id))
        .then_some(&pool.id)
    }

    pub fn metric(&self, id: &str) -> Option<&crate::models::MetricDefinition> {
        let (provider_index, metric_index) = *self.metric_indices.get(id)?;
        self.catalog
            .providers
            .get(provider_index)?
            .metrics
            .get(metric_index)
    }
}

impl ProviderRegistry {
    #[cfg(test)]
    pub fn from_definitions(
        definitions: Vec<ProviderDefinition>,
    ) -> Result<Self, ProviderRegistryError> {
        Self::new(
            definitions
                .into_iter()
                .map(|definition| {
                    Arc::new(DefinitionOnlyProvider(definition)) as Arc<dyn UsageProvider>
                })
                .collect(),
        )
    }
}

#[cfg(test)]
struct DefinitionOnlyProvider(ProviderDefinition);

#[cfg(test)]
impl UsageProvider for DefinitionOnlyProvider {
    fn definition(&self) -> ProviderDefinition {
        self.0.clone()
    }

    fn supports_account_names(&self) -> bool {
        matches!(super::provider_family(&self.0.id), "claude" | "codex")
    }

    fn has_local_credentials(&self) -> bool {
        false
    }

    fn refresh(&self) -> Result<crate::models::ProviderSnapshot, super::ProviderError> {
        unreachable!()
    }
}

fn validate_definition(
    provider: &ProviderDefinition,
    metric_owners: &BTreeMap<String, String>,
) -> Result<(), ProviderRegistryError> {
    if provider.id.trim().is_empty() {
        return Err(invalid("provider id is empty"));
    }
    if provider.display_name.trim().is_empty() {
        return Err(invalid(format!(
            "provider `{}` has no display name",
            provider.id
        )));
    }
    if provider.short_name.trim().is_empty() {
        return Err(invalid(format!(
            "provider `{}` has no tray short name",
            provider.id
        )));
    }
    if provider.metrics.is_empty() {
        return Err(invalid(format!(
            "provider `{}` has no metrics",
            provider.id
        )));
    }

    let prefix = format!("{}.", provider.id);
    let mut local_ids = BTreeMap::<&str, ()>::new();
    let mut default_pins = 0;
    let mut has_visible_metric = false;

    for metric in &provider.metrics {
        if !metric.id.starts_with(&prefix) || metric.id.len() == prefix.len() {
            return Err(invalid(format!(
                "metric `{}` must use provider prefix `{prefix}`",
                metric.id
            )));
        }
        if local_ids.insert(metric.id.as_str(), ()).is_some()
            || metric_owners.contains_key(&metric.id)
        {
            return Err(invalid(format!("duplicate metric id `{}`", metric.id)));
        }
        if metric.label.trim().is_empty() {
            return Err(invalid(format!("metric `{}` has no label", metric.id)));
        }
        if metric
            .source
            .source_id()
            .is_some_and(|source| source.trim().is_empty())
        {
            return Err(invalid(format!(
                "metric `{}` has an empty source id",
                metric.id
            )));
        }
        if matches!(metric.source, MetricSource::Trend) && metric.pinnable {
            return Err(invalid(format!(
                "trend metric `{}` cannot be pinnable",
                metric.id
            )));
        }
        if metric.default_pinned && (!metric.pinnable || !metric.default_enabled) {
            return Err(invalid(format!(
                "metric `{}` has an invalid default pin",
                metric.id
            )));
        }
        if metric.pinnable != metric.tray.is_some() {
            return Err(invalid(format!(
                "metric `{}` has inconsistent tray metadata",
                metric.id
            )));
        }
        if metric
            .tray
            .as_ref()
            .is_some_and(|tray| tray.short_label.trim().is_empty())
        {
            return Err(invalid(format!(
                "metric `{}` has an empty tray label",
                metric.id
            )));
        }
        default_pins += usize::from(metric.default_pinned);
        has_visible_metric |=
            metric.default_enabled && metric.default_section == MetricSection::AlwaysVisible;
    }

    if default_pins > MAX_DEFAULT_PINS {
        return Err(invalid(format!(
            "provider `{}` has more than {MAX_DEFAULT_PINS} default pins",
            provider.id
        )));
    }
    if !has_visible_metric {
        return Err(invalid(format!(
            "provider `{}` has no default always-visible metric",
            provider.id
        )));
    }
    Ok(())
}

fn invalid(message: impl Into<String>) -> ProviderRegistryError {
    ProviderRegistryError::Invalid(message.into())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::{
        models::{
            MetricDefinition, MetricSection, MetricSource, ProviderDefinition, ProviderSnapshot,
        },
        providers::{ProviderError, UsageProvider},
    };

    use super::{ProviderRegistry, ProviderRegistryError};

    struct StubProvider(ProviderDefinition);

    struct ApiKeyStubProvider(ProviderDefinition);

    impl UsageProvider for StubProvider {
        fn definition(&self) -> ProviderDefinition {
            self.0.clone()
        }

        fn has_local_credentials(&self) -> bool {
            false
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            unreachable!()
        }
    }

    impl UsageProvider for ApiKeyStubProvider {
        fn definition(&self) -> ProviderDefinition {
            self.0.clone()
        }

        fn has_local_credentials(&self) -> bool {
            false
        }

        fn supports_api_key_configuration(&self) -> bool {
            true
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            unreachable!()
        }
    }

    fn definition(id: &str) -> ProviderDefinition {
        ProviderDefinition {
            id: id.into(),
            display_name: "Provider".into(),
            short_name: "P".into(),
            fallback_enabled: true,
            local_usage_source_note: None,
            links: vec![],
            metrics: vec![MetricDefinition::new(
                format!("{id}.session"),
                "Session",
                MetricSource::Quota {
                    source_id: "session".into(),
                    session_window: true,
                },
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                Some("S"),
                None,
            )],
        }
    }

    fn runtime(definition: ProviderDefinition) -> Arc<dyn UsageProvider> {
        Arc::new(StubProvider(definition))
    }

    #[test]
    fn account_numbers_survive_a_restart_without_reordering_cards() {
        use crate::menu_bar::{label_accounts, TextGroup};
        let (first, second) = ("codex@10000000", "codex@20000000");
        for order in [[second, first], [first, second]] {
            let registry = ProviderRegistry::new(
                ["codex", order[0], order[1]]
                    .into_iter()
                    .map(|id| runtime(definition(id)))
                    .collect(),
            )
            .unwrap();
            let catalog = registry.catalog();
            assert_eq!(catalog.providers[1].id, order[0]);
            assert_eq!(catalog.providers[2].id, order[1]);
            assert_eq!(catalog.account_aliases[first], "Provider Account 1");
            assert_eq!(catalog.account_aliases[second], "Provider Account 2");
            let mut groups = [second, "codex", first].map(|id| TextGroup {
                provider_id: id.into(),
                account_badge: None,
                values: vec![],
            });
            label_accounts(
                &mut groups,
                &crate::models::AppSettings::default(),
                &catalog,
            );
            assert_eq!(groups.map(|g| g.account_badge.unwrap()), ["2", "D", "1"]);
        }
    }

    #[test]
    fn private_labels_ignore_custom_names_and_discovered_account_names() {
        let mut extra = definition("claude@12345678");
        extra.display_name = "Private organization".into();
        let registry =
            ProviderRegistry::new(vec![runtime(definition("claude")), runtime(extra)]).unwrap();
        let catalog = registry.catalog();
        let account = &catalog.providers[1];
        let mut settings = crate::models::AppSettings::default();
        settings
            .provider_names
            .insert(account.id.clone(), "Client".into());
        assert_eq!(settings.provider_display_name(account, &catalog), "Client");
        settings.hide_account_names = true;
        assert_eq!(
            settings.provider_display_name(account, &catalog),
            "Provider Account 1"
        );
        assert_eq!(settings.provider_names[&account.id], "Client");
    }

    #[test]
    fn registry_preserves_definition_order_and_indexes_runtimes() {
        let registry = ProviderRegistry::new(vec![
            runtime(definition("first")),
            runtime(definition("second")),
        ])
        .unwrap();

        assert_eq!(
            registry
                .catalog()
                .providers
                .iter()
                .map(|provider| provider.id.as_str())
                .collect::<Vec<_>>(),
            ["first", "second"]
        );
        assert!(registry.runtime("second").is_some());
        assert!(registry.definition("first").is_some());
        assert!(registry.snapshot().metric("first.session").is_some());
    }

    #[test]
    fn registry_exposes_api_key_configuration_capabilities() {
        let registry = ProviderRegistry::new(vec![
            runtime(definition("local")),
            Arc::new(ApiKeyStubProvider(definition("keyed"))),
        ])
        .unwrap();

        assert_eq!(registry.catalog().api_key_provider_ids, ["keyed"]);
    }

    #[test]
    fn registry_exposes_only_trimmed_http_provider_links() {
        let mut provider = definition("links");
        provider.links = vec![
            crate::models::ProviderLink::new(" Status ", " https://status.example.com/ "),
            crate::models::ProviderLink::new("", "https://example.com/"),
            crate::models::ProviderLink::new("File", "file:///tmp/private"),
        ];

        let registry = ProviderRegistry::new(vec![runtime(provider)]).unwrap();

        assert_eq!(
            registry.definition("links").unwrap().links,
            vec![crate::models::ProviderLink::new(
                "Status",
                "https://status.example.com/"
            )]
        );
    }

    #[test]
    fn registry_rejects_duplicate_provider_and_metric_ids() {
        let duplicate_provider = ProviderRegistry::new(vec![
            runtime(definition("same")),
            runtime(definition("same")),
        ]);
        assert!(matches!(
            duplicate_provider,
            Err(ProviderRegistryError::Invalid(message)) if message.contains("duplicate provider")
        ));

        let mut duplicated = definition("metrics");
        duplicated.metrics.push(duplicated.metrics[0].clone());
        let duplicate_metric = ProviderRegistry::new(vec![runtime(duplicated)]);
        assert!(matches!(
            duplicate_metric,
            Err(ProviderRegistryError::Invalid(message)) if message.contains("duplicate metric")
        ));
    }

    #[test]
    fn registry_rejects_invalid_defaults_and_sources() {
        let mut invalid_pin = definition("pin");
        invalid_pin.metrics[0].pinnable = false;
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(invalid_pin)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("default pin")
        ));

        let mut hidden = definition("hidden");
        hidden.metrics[0].default_section = MetricSection::OnDemand;
        hidden.metrics[0].default_pinned = false;
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(hidden)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("always-visible")
        ));

        let mut empty_source = definition("source");
        empty_source.metrics[0].source = MetricSource::Quota {
            source_id: " ".into(),
            session_window: false,
        };
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(empty_source)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("empty source")
        ));

        let mut wrong_prefix = definition("prefix");
        wrong_prefix.metrics[0].id = "other.session".into();
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(wrong_prefix)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("provider prefix")
        ));

        let mut trend = definition("trend");
        trend.metrics[0].source = MetricSource::Trend;
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(trend)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("cannot be pinnable")
        ));

        let mut empty_tray = definition("tray");
        empty_tray.metrics[0].tray.as_mut().unwrap().short_label = " ".into();
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(empty_tray)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("empty tray label")
        ));

        let mut missing_tray = definition("missing-tray");
        missing_tray.metrics[0].tray = None;
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(missing_tray)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("inconsistent tray metadata")
        ));

        let mut no_fallback = definition("no-fallback");
        no_fallback.fallback_enabled = false;
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(no_fallback)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("no fallback-enabled")
        ));

        let mut too_many_pins = definition("pins");
        for suffix in ["weekly", "monthly"] {
            let mut metric = too_many_pins.metrics[0].clone();
            metric.id = format!("pins.{suffix}");
            if let MetricSource::Quota { source_id, .. } = &mut metric.source {
                *source_id = suffix.to_owned();
            }
            too_many_pins.metrics.push(metric);
        }
        assert!(matches!(
            ProviderRegistry::new(vec![runtime(too_many_pins)]),
            Err(ProviderRegistryError::Invalid(message)) if message.contains("more than 2 default pins")
        ));
    }

    #[test]
    fn builtin_provider_catalog_keeps_the_product_defaults() {
        use crate::providers::{
            antigravity, claude, codex, copilot, cursor, devin, grok, opencode, openrouter, zai,
        };

        let registry = ProviderRegistry::new(vec![
            runtime(claude::definition()),
            runtime(codex::definition()),
            runtime(cursor::definition()),
            runtime(antigravity::definition()),
            runtime(copilot::definition()),
            runtime(devin::definition()),
            runtime(grok::definition()),
            runtime(opencode::definition()),
            runtime(openrouter::definition()),
            runtime(zai::definition()),
        ])
        .unwrap();
        let catalog = registry.catalog();

        assert_eq!(
            catalog
                .providers
                .iter()
                .map(|provider| provider.id.as_str())
                .collect::<Vec<_>>(),
            [
                "claude",
                "codex",
                "cursor",
                "antigravity",
                "copilot",
                "devin",
                "grok",
                "opencode",
                "openrouter",
                "zai",
            ]
        );
        assert_eq!(
            registry
                .definition("codex")
                .unwrap()
                .metrics
                .iter()
                .map(|metric| metric.id.as_str())
                .collect::<Vec<_>>(),
            [
                "codex.session",
                "codex.weekly",
                "codex.spark",
                "codex.sparkWeekly",
                "codex.creditLimit",
                "codex.trend",
                "codex.credits",
                "codex.rateLimitResets",
                "codex.today",
                "codex.yesterday",
                "codex.last30",
            ]
        );
        assert!(registry.definition("codex").unwrap().fallback_enabled);
        assert!(registry.definition("claude").unwrap().fallback_enabled);
        assert!(registry.definition("cursor").unwrap().fallback_enabled);
        assert_eq!(
            catalog
                .cli_sign_in_families
                .iter()
                .any(|id| id == "copilot"),
            copilot::login::client_id().is_some()
        );
        assert!(catalog.github_cli_families.iter().any(|id| id == "copilot"));
        assert_eq!(catalog.device_code_families.len(), 2);
        for id in ["codex", "grok"] {
            assert!(catalog
                .device_code_families
                .iter()
                .any(|family| family == id));
        }
        for provider_id in [
            "antigravity",
            "copilot",
            "devin",
            "grok",
            "opencode",
            "openrouter",
            "zai",
        ] {
            assert!(!registry.definition(provider_id).unwrap().fallback_enabled);
        }
        assert!(registry
            .snapshot()
            .metric("claude.session")
            .unwrap()
            .source
            .session_window());

        let serialized = serde_json::to_value(catalog).unwrap();
        let codex = &serialized["providers"][1];
        assert_eq!(codex["displayName"], "Codex");
        let metrics = codex["metrics"].as_array().unwrap();
        let source =
            |id: &str| &metrics.iter().find(|metric| metric["id"] == id).unwrap()["source"];
        assert_eq!(
            source("codex.rateLimitResets"),
            &serde_json::json!({"kind":"value","sourceId":"rateLimitResets"})
        );
        assert_eq!(
            source("codex.last30"),
            &serde_json::json!({"kind":"usage","period":"last30Days"})
        );
    }
}
