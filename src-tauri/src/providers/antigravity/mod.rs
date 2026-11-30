mod client;
mod discovery;
mod mapper;

use chrono::Utc;
use serde_json::Value;
use thiserror::Error;

use crate::models::{
    MetricDefinition, MetricSection, ProviderDefinition, ProviderSnapshot, UsageHistory,
};

use self::{
    client::AntigravityClient,
    discovery::discover,
    mapper::{
        build_legacy_quotas, parse_command_model_configs, parse_plan, parse_quota_summary,
        parse_user_status,
    },
};

pub(crate) fn definition() -> ProviderDefinition {
    ProviderDefinition {
        id: "antigravity".into(),
        display_name: "Antigravity".into(),
        short_name: "A".into(),
        fallback_enabled: false,
        local_usage_source_note: None,
        links: vec![],
        metrics: vec![
            MetricDefinition::quota(
                "antigravity.geminiPro",
                "Session",
                "geminiPro",
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                "S",
            ),
            MetricDefinition::quota(
                "antigravity.geminiWeekly",
                "Weekly",
                "geminiWeekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "W",
            ),
            MetricDefinition::quota(
                "antigravity.claude",
                "Claude",
                "claude",
                true,
                true,
                MetricSection::OnDemand,
                false,
                "C",
            ),
            MetricDefinition::quota(
                "antigravity.claudeWeekly",
                "Claude Weekly",
                "claudeWeekly",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "CW",
            ),
        ],
    }
}

#[derive(Debug, Error)]
pub enum AntigravityError {
    #[error("Start Antigravity or run `agy` to see quota. OpenQuota reads it from the running official client.")]
    NoLocalClient,
    #[error("Antigravity usage is temporarily unavailable. Try again shortly.")]
    Unavailable,
}

impl AntigravityError {
    fn kind(&self) -> crate::models::ProviderErrorKind {
        use crate::models::ProviderErrorKind as Kind;

        match self {
            AntigravityError::NoLocalClient => Kind::LocalData,
            AntigravityError::Unavailable => Kind::Network,
        }
    }
}

pub struct AntigravityProvider {
    client: AntigravityClient,
}

impl AntigravityProvider {
    pub fn new() -> Result<Self, AntigravityError> {
        Ok(Self {
            client: AntigravityClient::new()?,
        })
    }

    /// Read the subscription quota exclusively from the official Antigravity
    /// client running locally (its language-server Connect-RPC endpoint).
    ///
    /// Recent Antigravity builds keep the loopback ports and CSRF token in a
    /// `~/.gemini/antigravity/daemon/hub_*.json` state file rather than on the
    /// command line, so `discover()` returns every candidate endpoint and we
    /// use the first one that answers.
    ///
    /// Compliance: we do not read the Antigravity OAuth credential from the OS
    /// keychain, do not refresh it at Google's token endpoint, and do not call
    /// the Cloud Code `v1internal` quota endpoints. Reusing that OAuth login
    /// state from a third-party application is not permitted under
    /// Antigravity's terms and can get the user's Google account flagged by
    /// anti-abuse systems. Reading the official client's own local state is the
    /// compliant method: no credential leaves the machine and OpenQuota makes
    /// no request to Google's backend.
    fn refresh_inner(&self) -> Result<ProviderSnapshot, AntigravityError> {
        let servers = discover();
        if servers.is_empty() {
            return Err(AntigravityError::NoLocalClient);
        }
        for server in &servers {
            if let Ok(snapshot) =
                build_snapshot(|method| self.client.call_language_server(server, method))
            {
                return Ok(snapshot);
            }
        }
        Err(AntigravityError::Unavailable)
    }
}

/// Turn the responses from the local language server into a snapshot. Kept as a
/// pure function over a "call the local server" closure so the compliant mapping
/// is exercised without needing a running Antigravity process.
fn build_snapshot(
    call_language_server: impl Fn(&str) -> Option<Value>,
) -> Result<ProviderSnapshot, AntigravityError> {
    // Richest path: the pooled 5-hour/weekly bucket summary, when the local
    // language server exposes it, plus the plan from GetUserStatus.
    if let Some(quotas) = call_language_server("RetrieveUserQuotaSummary")
        .as_ref()
        .and_then(parse_quota_summary)
        .filter(|quotas| !quotas.is_empty())
    {
        let plan = call_language_server("GetUserStatus")
            .as_ref()
            .and_then(parse_plan);
        return Ok(snapshot(plan, quotas));
    }

    // Primary documented method: GetUserStatus carries the plan and per-model
    // fraction quota. GetCommandModelConfigs is a plan-less fallback.
    if let Some(status) = call_language_server("GetUserStatus") {
        if let Some((plan, configs)) = parse_user_status(&status) {
            let quotas = build_legacy_quotas(configs);
            if !quotas.is_empty() {
                return Ok(snapshot(plan, quotas));
            }
        }
    }
    if let Some(configs) = call_language_server("GetCommandModelConfigs")
        .as_ref()
        .and_then(parse_command_model_configs)
    {
        let quotas = build_legacy_quotas(configs);
        if !quotas.is_empty() {
            return Ok(snapshot(None, quotas));
        }
    }

    Err(AntigravityError::Unavailable)
}

fn snapshot(plan: Option<String>, quotas: Vec<crate::models::QuotaWindow>) -> ProviderSnapshot {
    ProviderSnapshot {
        provider_id: "antigravity".into(),
        plan,
        quotas,
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: Utc::now(),
    }
}

impl crate::providers::UsageProvider for AntigravityProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        // The compliant source is the official client's local language-server
        // state; there is no credential of our own to detect.
        !discover().is_empty()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, crate::providers::ProviderError> {
        self.refresh_inner()
            .map_err(|error| crate::providers::ProviderError::from_display(error.kind(), error))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use serde_json::{json, Value};

    use super::{build_snapshot, definition, AntigravityError};
    use crate::models::ProviderErrorKind;

    fn call(
        method: &str,
        calls: &RefCell<Vec<String>>,
        responses: &[(&str, Value)],
    ) -> Option<Value> {
        calls.borrow_mut().push(method.to_owned());
        responses
            .iter()
            .find(|(name, _)| *name == method)
            .map(|(_, value)| value.clone())
    }

    #[test]
    fn pooled_bucket_summary_is_preferred_and_short_circuits() {
        let summary: Value =
            serde_json::from_str(include_str!("fixtures/quota_summary.json")).unwrap();
        let status = json!({"userStatus": {"userTier": {"name": "Google AI Pro"}}});
        let responses = [
            ("RetrieveUserQuotaSummary", summary),
            ("GetUserStatus", status),
        ];
        let calls = RefCell::new(Vec::new());

        let snapshot = build_snapshot(|method| call(method, &calls, &responses)).unwrap();

        assert_eq!(snapshot.plan.as_deref(), Some("Pro"));
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["geminiPro", "claudeWeekly"]
        );
        // Once the authoritative summary is available, the fallback RPC is not used.
        assert!(!calls
            .borrow()
            .iter()
            .any(|method| method == "GetCommandModelConfigs"));
    }

    #[test]
    fn get_user_status_per_model_quota_is_the_primary_documented_fallback() {
        let status = json!({"userStatus": {
            "userTier": {"name": "Google AI Ultra"},
            "cascadeModelConfigData": {"clientModelConfigs": [
                {"label": "Gemini 3 Pro", "quotaInfo": {"remainingFraction": 0.4}},
                {"label": "Claude Sonnet", "quotaInfo": {"remainingFraction": 0.9}}
            ]}
        }});
        let responses = [("GetUserStatus", status)];
        let calls = RefCell::new(Vec::new());

        let snapshot = build_snapshot(|method| call(method, &calls, &responses)).unwrap();

        assert_eq!(snapshot.plan.as_deref(), Some("Ultra"));
        assert_eq!(
            snapshot
                .quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["geminiPro", "claude"]
        );
        assert_eq!(snapshot.quotas[0].used_percent, 60.0);
    }

    #[test]
    fn command_model_configs_is_the_planless_last_resort() {
        let configs = json!({"clientModelConfigs": [
            {"label": "Claude Opus", "quotaInfo": {"remainingFraction": 0.25}}
        ]});
        let responses = [("GetCommandModelConfigs", configs)];
        let calls = RefCell::new(Vec::new());

        let snapshot = build_snapshot(|method| call(method, &calls, &responses)).unwrap();

        assert!(snapshot.plan.is_none());
        assert_eq!(snapshot.quotas[0].id, "claude");
        assert_eq!(snapshot.quotas[0].used_percent, 75.0);
    }

    #[test]
    fn no_local_quota_data_is_a_transient_unavailable_result() {
        let result = build_snapshot(|_| None);
        assert!(matches!(result, Err(AntigravityError::Unavailable)));
    }

    #[test]
    fn errors_are_local_data_or_network_never_authentication() {
        assert_eq!(
            AntigravityError::NoLocalClient.kind(),
            ProviderErrorKind::LocalData
        );
        assert_eq!(
            AntigravityError::Unavailable.kind(),
            ProviderErrorKind::Network
        );
    }

    #[test]
    fn definition_keeps_the_shared_pool_metrics() {
        let definition = definition();
        assert_eq!(definition.id, "antigravity");
        assert!(!definition.fallback_enabled);
        assert!(definition.links.is_empty());
        assert_eq!(
            definition
                .metrics
                .iter()
                .map(|metric| metric.id.as_str())
                .collect::<Vec<_>>(),
            [
                "antigravity.geminiPro",
                "antigravity.geminiWeekly",
                "antigravity.claude",
                "antigravity.claudeWeekly"
            ]
        );
    }
}
