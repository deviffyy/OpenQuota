pub(crate) mod accounts;
pub(crate) mod code;
mod mapper;
pub(crate) mod session;

use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use chrono::Utc;

use crate::{
    child_process::{background_command, output_with_timeout},
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderErrorKind, ProviderSnapshot,
        UsageHistory,
    },
    providers::{ProviderError, UsageProvider},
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
                "antigravity.argonWeekly",
                "Argon Weekly",
                "argonWeekly",
                false,
                true,
                MetricSection::OnDemand,
                false,
                "AW",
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

pub struct AntigravityProvider;

impl AntigravityProvider {
    pub fn new(legacy_cache: &Path) -> Self {
        if let Err(error) = fs::remove_file(legacy_cache) {
            if error.kind() != io::ErrorKind::NotFound {
                crate::app_warn!("antigravity", "could not remove the obsolete token cache");
            }
        }
        Self
    }
}

fn cli_path() -> Option<PathBuf> {
    let mut directories = Vec::new();
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        directories.push(PathBuf::from(local).join("agy/bin"));
    }
    #[cfg(unix)]
    {
        if let Some(home) = env::var_os("HOME") {
            directories.push(PathBuf::from(home).join(".local/bin"));
        }
        directories.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    }
    if let Some(path) = env::var_os("PATH") {
        directories.extend(env::split_paths(&path).filter(|path| path.is_absolute()));
    }
    // Desktop launches on Unix may not inherit the shell's mise shims.
    #[cfg(unix)]
    if let Some(data) = env::var_os("MISE_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("XDG_DATA_HOME").map(|root| PathBuf::from(root).join("mise")))
        .or_else(|| env::var_os("HOME").map(|root| PathBuf::from(root).join(".local/share/mise")))
        .filter(|path| path.is_absolute())
    {
        directories.push(data.join("shims"));
    }
    directories
        .into_iter()
        .map(|dir| dir.join(if cfg!(windows) { "agy.exe" } else { "agy" }))
        .find(|path| {
            let Ok(metadata) = path.metadata() else {
                return false;
            };
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if metadata.permissions().mode() & 0o111 == 0 {
                    return false;
                }
            }
            metadata.is_file()
        })
}

impl UsageProvider for AntigravityProvider {
    fn definition(&self) -> ProviderDefinition {
        definition()
    }

    fn has_local_credentials(&self) -> bool {
        cli_path().is_some()
    }

    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
        let executable = cli_path().ok_or_else(|| {
            ProviderError::new(
                ProviderErrorKind::LocalData,
                "Install Antigravity CLI 1.5.22 or later, then refresh.",
            )
        })?;
        usage(&mut background_command(executable.as_os_str()), false)
    }

    fn refresh_for_catalog(
        &self,
        catalog: &super::RegistrySnapshot,
    ) -> Result<super::ProviderRefresh, ProviderError> {
        if !catalog.has_profiles("antigravity") {
            return self.refresh_for_service();
        }
        accounts::refresh_default(catalog, || self.refresh())
    }
}

fn usage(
    command: &mut std::process::Command,
    linked: bool,
) -> Result<ProviderSnapshot, ProviderError> {
    command
        .args(["usage", "--json"])
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    let output = output_with_timeout(command, Duration::from_secs(30)).map_err(|_| {
        ProviderError::new(
            ProviderErrorKind::LocalData,
            "Antigravity CLI could not complete the quota check. Try again.",
        )
    })?;
    if !output.status.success() {
        if linked {
            let message = String::from_utf8_lossy(&output.stderr);
            if message.contains("Please sign in") || message.contains("expired or revoked") {
                return Err(session::invalid());
            }
            return Err(ProviderError::new(
                ProviderErrorKind::LocalData,
                "Antigravity CLI could not read this account. Refresh or sign in again.",
            ));
        }
        return Err(ProviderError::new(
            ProviderErrorKind::LocalData,
            "Run agy usage --json in a terminal to check your CLI version and sign-in.",
        ));
    }
    snapshot(&output.stdout)
}

fn snapshot(bytes: &[u8]) -> Result<ProviderSnapshot, ProviderError> {
    let quotas = mapper::quotas(bytes).ok_or_else(|| {
        ProviderError::new(
            ProviderErrorKind::InvalidResponse,
            "Antigravity CLI returned no readable quota windows.",
        )
    })?;
    Ok(ProviderSnapshot {
        provider_id: "antigravity".into(),
        plan: None,
        quotas,
        value_metrics: Vec::new(),
        status_metrics: Vec::new(),
        notices: Vec::new(),
        usage: UsageHistory::default(),
        warnings: Vec::new(),
        refreshed_at: Utc::now(),
    })
}
