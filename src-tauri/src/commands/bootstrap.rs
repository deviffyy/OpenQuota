use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};

use crate::{
    commands::settings::settings_view_state,
    models::{ProviderCatalog, SettingsViewState},
    service::{ProviderService, UsageViewState},
    settings::SettingsService,
};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapState {
    pub usage: UsageViewState,
    pub settings: SettingsViewState,
    pub catalog: ProviderCatalog,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_warning: Option<&'static str>,
}

#[tauri::command]
pub fn get_bootstrap_state(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
) -> BootstrapState {
    BootstrapState {
        usage: service.state(),
        settings: settings_view_state(&app, &settings),
        catalog: settings.catalog(),
        account_warning: None,
    }
}
