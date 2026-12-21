use std::borrow::Cow;
use tauri::{image::Image, AppHandle};

#[cfg(not(target_os = "macos"))]
use crate::tray_icon;
use crate::{
    models::{
        AppSettings, MetricDefinition, MetricSource, MetricValue, MetricValueKind, ProviderLayout,
        ProviderSnapshot, QuotaFormat, QuotaWindow, UsageDisplay, UsageHistory, UsagePeriod,
        UsagePeriodSelection, ValueMetric,
    },
    providers::{provider_family, ProviderRegistry, RegistrySnapshot},
    service::UsageViewState,
};

mod combined;

const TRAY_ID: &str = "openquota-tray";

#[derive(Debug, Clone, PartialEq)]
struct TrayMetric {
    value: String,
    detail: String,
    gauge: Option<TrayGauge>,
}

#[derive(Debug, Clone, PartialEq)]
struct TrayGroup {
    provider_id: String,
    metrics: Vec<TrayMetric>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TrayGauge {
    display_fraction: f64,
    #[cfg(any(not(target_os = "macos"), test))]
    remaining_fraction: f64,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq)]
enum MacMenuBarIcon {
    Mark,
    Text(Vec<crate::menu_bar::TextGroup>),
    Bars(Vec<f64>),
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq)]
struct MacMenuBarPresentation {
    icon: MacMenuBarIcon,
}

pub fn update(
    app: &AppHandle,
    state: &UsageViewState,
    settings: &AppSettings,
    registry: &ProviderRegistry,
) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    let groups = resolved_groups(state, settings, registry);
    let tooltip = if groups.is_empty() {
        "OpenQuota".to_owned()
    } else {
        format!(
            "OpenQuota\n{}",
            groups
                .iter()
                .flat_map(|group| group.metrics.iter())
                .map(|metric| metric.detail.as_str())
                .collect::<Vec<_>>()
                .join(" · ")
        )
    };
    #[cfg(not(target_os = "linux"))]
    if tray.set_tooltip(Some(tooltip)).is_err() {
        crate::app_warn!("tray", "tray tooltip update failed");
    }
    #[cfg(target_os = "linux")]
    let _ = tooltip;

    #[cfg(not(target_os = "macos"))]
    {
        let icon = primary_gauge(&groups)
            .map(|gauge| tray_icon::render_gauge(gauge.display_fraction, gauge.remaining_fraction))
            .unwrap_or_else(mark_icon);
        if tray.set_icon(Some(icon)).is_err() {
            crate::app_warn!("tray", "tray icon update failed");
        }
    }

    #[cfg(target_os = "macos")]
    {
        let mut presentation = mac_menu_bar_presentation(&groups, settings.menu_bar_style);
        if let MacMenuBarIcon::Text(text) = &mut presentation.icon {
            crate::menu_bar::label_accounts(text, settings, registry.snapshot().catalog());
        }
        apply_mac_menu_bar_presentation(&tray, presentation);
    }
}

#[cfg(any(target_os = "macos", test))]
fn mac_menu_bar_presentation(
    groups: &[TrayGroup],
    style: crate::models::MenuBarStyle,
) -> MacMenuBarPresentation {
    match style {
        crate::models::MenuBarStyle::Text => {
            let text_groups = text_groups(groups);
            MacMenuBarPresentation {
                icon: if text_groups.is_empty() {
                    MacMenuBarIcon::Mark
                } else {
                    MacMenuBarIcon::Text(text_groups)
                },
            }
        }
        crate::models::MenuBarStyle::Bars => {
            let fractions = bar_fractions(groups);
            MacMenuBarPresentation {
                icon: if fractions.is_empty() {
                    MacMenuBarIcon::Mark
                } else {
                    MacMenuBarIcon::Bars(fractions)
                },
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn apply_mac_menu_bar_presentation(
    tray: &tauri::tray::TrayIcon,
    presentation: MacMenuBarPresentation,
) {
    match presentation.icon {
        MacMenuBarIcon::Mark => {
            // An empty value explicitly clears stale native text before the fallback mark is shown.
            if tray.set_title(Some("")).is_err() {
                crate::app_warn!("tray", "macOS menu bar title clear failed");
            }
            if tray.set_icon_templated(Some(mark_icon())).is_err() {
                crate::app_warn!("tray", "macOS menu bar icon update failed");
            }
        }
        MacMenuBarIcon::Text(groups) => {
            // Text is one template strip image (provider marks + values), matching the single native
            // status-item ownership model while allowing each provider to keep its visual identity.
            if tray.set_title(Some("")).is_err() {
                crate::app_warn!("tray", "macOS menu bar title clear failed");
            }
            let icon = crate::menu_bar::text_icon(&groups).unwrap_or_else(mark_icon);
            if tray.set_icon_templated(Some(icon)).is_err() {
                crate::app_warn!("tray", "macOS menu bar icon update failed");
            }
        }
        MacMenuBarIcon::Bars(fractions) => {
            // Clear Text before installing Bars so no stale value can remain beside the compact glyph.
            if tray.set_title(Some("")).is_err() {
                crate::app_warn!("tray", "macOS menu bar title clear failed");
            }
            if tray
                .set_icon_templated(Some(crate::menu_bar::bar_icon(&fractions)))
                .is_err()
            {
                crate::app_warn!("tray", "macOS menu bar icon update failed");
            }
        }
    }
}

#[cfg(any(target_os = "macos", test))]
fn bar_fractions(groups: &[TrayGroup]) -> Vec<f64> {
    groups
        .iter()
        .flat_map(|group| group.metrics.iter())
        .filter_map(|metric| metric.gauge.map(|gauge| gauge.display_fraction))
        .take(crate::menu_bar::MAX_BARS)
        .collect()
}

#[cfg(any(not(target_os = "macos"), test))]
fn primary_gauge(groups: &[TrayGroup]) -> Option<TrayGauge> {
    groups
        .iter()
        .flat_map(|group| group.metrics.iter())
        .find_map(|metric| metric.gauge)
}

#[cfg(any(target_os = "macos", test))]
fn text_groups(groups: &[TrayGroup]) -> Vec<crate::menu_bar::TextGroup> {
    groups
        .iter()
        .flat_map(|group| {
            // A combined row can have distinct pins from several accounts.
            group
                .metrics
                .chunks(crate::settings::MAX_PINS_PER_PROVIDER)
                .map(|chunk| crate::menu_bar::TextGroup {
                    account_badge: None,
                    provider_id: group.provider_id.clone(),
                    values: chunk.iter().map(|metric| metric.value.clone()).collect(),
                })
        })
        .collect()
}

// When the automatic login is already shown on a saved card, its pins can
// follow that login. Never copy a reading or change the user's saved layout.
fn tray_layout<'a>(
    card: &'a ProviderLayout,
    settings: &AppSettings,
    state: &UsageViewState,
    registry: &RegistrySnapshot,
) -> Cow<'a, ProviderLayout> {
    let family = provider_family(&card.id);
    if family == card.id || card.metrics.iter().any(|m| m.pinned) {
        return Cow::Borrowed(card);
    }
    let Some(identity) = state
        .providers
        .get(family)
        .filter(|automatic| automatic.covered)
        .and_then(|automatic| automatic.covered_identity.as_deref())
    else {
        return Cow::Borrowed(card);
    };
    let Some(saved) = state.providers.get(&card.id) else {
        return Cow::Borrowed(card);
    };
    if saved.snapshot_identity.as_deref() != Some(identity)
        || saved
            .snapshot
            .as_ref()
            .is_none_or(|s| s.provider_id != card.id)
    {
        return Cow::Borrowed(card);
    }
    let Some(automatic) = settings
        .providers
        .iter()
        .find(|p| p.enabled && p.id == family)
    else {
        return Cow::Borrowed(card);
    };
    let mut layout = Cow::Borrowed(card);
    for pin in automatic.metrics.iter().filter(|m| m.pinned) {
        let Some(source) = registry
            .metric(&pin.id)
            .map(|m| &m.source)
            .filter(|s| combined::supports(s))
        else {
            continue;
        };
        if let Some(metric) = layout.to_mut().metrics.iter_mut().find(|m| {
            registry
                .metric(&m.id)
                .is_some_and(|target| target.source == *source)
        }) {
            metric.pinned = true;
        }
    }
    layout
}

fn resolved_groups(
    state: &UsageViewState,
    settings: &AppSettings,
    registry: &ProviderRegistry,
) -> Vec<TrayGroup> {
    let registry = registry.snapshot();
    let layouts: Vec<_> = settings
        .providers
        .iter()
        .filter(|p| p.enabled && registry.definition(&p.id).is_some())
        .map(|p| {
            let mut layout = tray_layout(p, settings, state, &registry);
            let snapshot = state.providers.get(&p.id).and_then(|s| s.snapshot.as_ref());
            if let Some(pool) = snapshot.and_then(|s| registry.single_pool_pin(&layout, s)) {
                for metric in &mut layout.to_mut().metrics {
                    metric.pinned = metric.id == pool;
                }
            }
            layout
        })
        .collect();
    let active = layouts.iter().map(|p| p.as_ref());
    let mut families = std::collections::BTreeMap::<_, Vec<_>>::new();
    for provider in active.clone() {
        if state.providers.get(&provider.id).is_some_and(|s| s.covered) {
            continue;
        }
        let family = provider_family(&provider.id);
        if settings.combined_accounts.iter().any(|id| id == family) {
            families.entry(family).or_default().push(provider);
        }
    }
    families.retain(|_, accounts| accounts.len() > 1);

    let mut groups = Vec::new();
    for provider in active {
        let family = provider_family(&provider.id);
        let combined = families.get(family);
        if let Some(accounts) = combined {
            if accounts[0].id == provider.id {
                let metrics = combined::pinned(family, accounts, state, &registry, settings);
                if !metrics.is_empty() {
                    groups.push(TrayGroup {
                        provider_id: family.to_owned(),
                        metrics,
                    });
                }
            }
        }

        let snapshot = state
            .providers
            .get(&provider.id)
            .filter(|s| !s.covered)
            .and_then(|s| s.snapshot.as_ref());
        let history = state.shared_usage.get(family);
        let Some(definition) = registry.definition(&provider.id) else {
            continue;
        };
        let name = settings.provider_display_name(definition, registry.catalog());
        let metrics = provider
            .metrics
            .iter()
            .filter(|m| m.pinned)
            .filter_map(|pin| registry.metric(&pin.id))
            .filter(|metric| combined.is_none() || !combined::supports(&metric.source))
            .filter_map(|metric| {
                // Shared spend is pinned once in the original layout position,
                // even if a saved account covers the automatic login.
                if let (Some(history), MetricSource::Usage { period }) = (history, &metric.source) {
                    if provider.id != family {
                        return None;
                    }
                    let mut reading = usage_metric(&metric.label, usage_period(history, *period))?;
                    reading.detail = format!("{} {}", definition.display_name, reading.detail);
                    return Some(reading);
                }
                let mut result = tray_metric(metric, snapshot?, settings.usage_display)?;
                result.detail = format!("{name} {}", result.detail);
                Some(result)
            })
            .collect::<Vec<_>>();
        if !metrics.is_empty() {
            groups.push(TrayGroup {
                provider_id: provider.id.clone(),
                metrics,
            });
        }
    }
    groups
}

fn tray_metric(
    definition: &MetricDefinition,
    snapshot: &ProviderSnapshot,
    display: UsageDisplay,
) -> Option<TrayMetric> {
    let tray = definition.tray.as_ref()?;
    let quota = |id: &str| {
        snapshot
            .quotas
            .iter()
            .find(|quota| quota.id == id)
            .map(|quota| quota_metric(quota, display, false))
    };
    match &definition.source {
        MetricSource::Quota { source_id, .. } => quota(source_id),
        MetricSource::QuotaOrValue { source_id, .. } => {
            quota(source_id).or_else(|| value_metric(snapshot, source_id, tray.suffix.as_deref()))
        }
        MetricSource::Value { source_id } => {
            value_metric(snapshot, source_id, tray.suffix.as_deref())
        }
        MetricSource::Status { source_id } => status_metric(snapshot, source_id),
        MetricSource::Usage { period } => {
            usage_metric(&definition.label, usage_period(&snapshot.usage, *period))
        }
        MetricSource::Trend => None,
    }
}

fn quota_metric(quota: &QuotaWindow, display: UsageDisplay, combined: bool) -> TrayMetric {
    if quota.format == QuotaFormat::Count {
        if let (Some(used), Some(limit)) = (quota.used_value, quota.limit_value) {
            let used_fraction = (limit > 0.0).then(|| {
                if combined {
                    quota.used_percent / 100.0
                } else {
                    (used / limit).clamp(0.0, 1.0)
                }
            });
            let value = match display {
                UsageDisplay::Used => used,
                UsageDisplay::Left if combined => limit * (1.0 - quota.used_percent / 100.0),
                UsageDisplay::Left => (limit - used).max(0.0),
            };
            let word = match display {
                UsageDisplay::Used => "used",
                UsageDisplay::Left => "left",
            };
            let unit = quota.unit.as_deref().unwrap_or("requests");
            return TrayMetric {
                value: format!("{value:.0}"),
                detail: format!("{} {value:.0} {unit} {word}", quota.label),
                gauge: used_fraction.map(|used_fraction| TrayGauge {
                    display_fraction: match display {
                        UsageDisplay::Used => used_fraction,
                        UsageDisplay::Left => 1.0 - used_fraction,
                    },
                    #[cfg(any(not(target_os = "macos"), test))]
                    remaining_fraction: 1.0 - used_fraction,
                }),
            };
        }
    }
    let used_fraction = (quota.used_percent / 100.0).clamp(0.0, 1.0);
    let label = match (quota.format, quota.unit.as_deref()) {
        (QuotaFormat::Dollars, Some(code)) => format!("{} ({code})", quota.label),
        _ => quota.label.clone(),
    };
    let display_fraction = match display {
        UsageDisplay::Used => used_fraction,
        UsageDisplay::Left => 1.0 - used_fraction,
    };
    let percent = display_fraction * 100.0;
    let word = match display {
        UsageDisplay::Used => "used",
        UsageDisplay::Left => "left",
    };
    let value = if combined && percent > 0.0 && percent < 0.5 {
        "<1%".to_owned()
    } else if combined && (99.5..100.0).contains(&percent) {
        ">99%".to_owned()
    } else if combined {
        format!("{}%", percent.round())
    } else {
        format!("{percent:.0}%")
    };
    TrayMetric {
        detail: format!("{label} {value} {word}"),
        value,
        gauge: Some(TrayGauge {
            display_fraction,
            #[cfg(any(not(target_os = "macos"), test))]
            remaining_fraction: 1.0 - used_fraction,
        }),
    }
}

fn usage_period(history: &UsageHistory, period: UsagePeriodSelection) -> Option<&UsagePeriod> {
    match period {
        UsagePeriodSelection::Today => history.today.as_ref(),
        UsagePeriodSelection::Yesterday => history.yesterday.as_ref(),
        UsagePeriodSelection::Last30Days => history.last_30_days.as_ref(),
    }
}

fn status_metric(snapshot: &ProviderSnapshot, source_id: &str) -> Option<TrayMetric> {
    let metric = snapshot
        .status_metrics
        .iter()
        .find(|metric| metric.id == source_id)?;
    Some(TrayMetric {
        value: metric.text.clone(),
        detail: format!("{} {}", metric.label, metric.text),
        gauge: None,
    })
}

fn value_metric(
    snapshot: &ProviderSnapshot,
    source_id: &str,
    tray_suffix: Option<&str>,
) -> Option<TrayMetric> {
    let metric = snapshot
        .value_metrics
        .iter()
        .find(|metric| metric.id == source_id)?;
    Some(render_value_metric(metric, tray_suffix))
}

fn render_value_metric(metric: &ValueMetric, tray_suffix: Option<&str>) -> TrayMetric {
    let value = metric
        .values
        .iter()
        .map(format_tray_value)
        .collect::<Vec<_>>()
        .join(" · ");
    let detail = metric
        .values
        .iter()
        .map(format_detail_value)
        .collect::<Vec<_>>()
        .join(" · ");
    let value = tray_suffix
        .map(|suffix| format!("{value} {suffix}"))
        .unwrap_or(value);
    TrayMetric {
        value,
        detail: format!("{} {detail}", metric.label),
        gauge: None,
    }
}

fn format_tray_value(value: &MetricValue) -> String {
    let number = match value.kind {
        MetricValueKind::Dollars if value.currency.is_some() => format_currency(value),
        MetricValueKind::Dollars => format!("${:.0}", value.number),
        MetricValueKind::Count => format_tokens(value.number.max(0.0) as u64),
    };
    value
        .label
        .as_deref()
        .map(|label| format!("{number} {label}"))
        .unwrap_or(number)
}

fn format_currency(value: &MetricValue) -> String {
    let amount = format!("{:.4}", value.number);
    format!(
        "{} {}",
        value.currency.as_deref().unwrap_or("USD"),
        amount.trim_end_matches('0').trim_end_matches('.')
    )
}

fn format_detail_value(value: &MetricValue) -> String {
    let number = match value.kind {
        MetricValueKind::Dollars if value.currency.is_some() => format_currency(value),
        MetricValueKind::Dollars => format!("${:.2}", value.number),
        MetricValueKind::Count => format!("{:.0}", value.number),
    };
    value
        .label
        .as_deref()
        .map(|label| format!("{number} {label}"))
        .unwrap_or(number)
}

fn usage_metric(label: &str, period: Option<&UsagePeriod>) -> Option<TrayMetric> {
    let period = period?;
    let value = period
        .estimated_cost_usd
        .map(|value| format!("${value:.2}"))
        .unwrap_or_else(|| format_tokens(period.tokens));
    let detail = format!("{label} {value}");
    Some(TrayMetric {
        value,
        detail,
        gauge: None,
    })
}

fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 1_000 {
        format!("{:.1}K", tokens as f64 / 1_000.0)
    } else {
        tokens.to_string()
    }
}

fn mark_icon() -> Image<'static> {
    Image::from_bytes(include_bytes!("../icons/32x32.png"))
        .expect("bundled OpenQuota tray mark must be a valid PNG")
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::Utc;

    use crate::{
        models::{
            MetricDefinition, MetricSection, MetricValue, MetricValueKind, ProviderSnapshot,
            ProviderViewState, QuotaWindow, SnapshotSource, StatusMetric, StatusTone, UsageHistory,
            ValueMetric,
        },
        providers::{codex, cursor, ProviderRegistry},
        settings::default_settings,
    };

    use super::{
        bar_fractions, format_tokens, mac_menu_bar_presentation, primary_gauge, resolved_groups,
        text_groups, MacMenuBarIcon, MacMenuBarPresentation, TrayGauge, TrayGroup, TrayMetric,
    };
    use crate::service::UsageViewState;

    #[test]
    fn bundled_tray_mark_decodes_at_the_expected_size() {
        let image = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png"))
            .expect("bundled tray mark should decode");
        assert_eq!((image.width(), image.height()), (32, 32));
    }

    #[test]
    fn text_groups_keep_provider_identity_and_values_without_choosing_a_primary_metric() {
        let metric = |value: &str| TrayMetric {
            value: value.into(),
            detail: value.into(),
            gauge: None,
        };
        let groups = vec![
            TrayGroup {
                provider_id: "claude".into(),
                metrics: vec![metric("75%"), metric("40%")],
            },
            TrayGroup {
                provider_id: "codex".into(),
                metrics: vec![metric("90%")],
            },
        ];

        assert_eq!(
            text_groups(&groups),
            vec![
                crate::menu_bar::TextGroup {
                    account_badge: None,
                    provider_id: "claude".into(),
                    values: vec!["75%".into(), "40%".into()],
                },
                crate::menu_bar::TextGroup {
                    account_badge: None,
                    provider_id: "codex".into(),
                    values: vec!["90%".into()],
                },
            ]
        );
        assert!(text_groups(&[]).is_empty());
    }

    #[test]
    fn mac_text_to_bars_transition_explicitly_clears_the_native_title() {
        let groups = vec![TrayGroup {
            provider_id: "codex".into(),
            metrics: vec![TrayMetric {
                value: "75%".into(),
                detail: String::new(),
                gauge: Some(TrayGauge {
                    display_fraction: 0.75,
                    remaining_fraction: 0.75,
                }),
            }],
        }];

        assert_eq!(
            mac_menu_bar_presentation(&groups, crate::models::MenuBarStyle::Text),
            MacMenuBarPresentation {
                icon: MacMenuBarIcon::Text(vec![crate::menu_bar::TextGroup {
                    account_badge: None,
                    provider_id: "codex".into(),
                    values: vec!["75%".into()],
                }]),
            }
        );
        assert_eq!(
            mac_menu_bar_presentation(&groups, crate::models::MenuBarStyle::Bars),
            MacMenuBarPresentation {
                icon: MacMenuBarIcon::Bars(vec![0.75]),
            }
        );
    }

    #[test]
    fn mac_empty_and_unbounded_bar_states_fall_back_without_stale_text() {
        let unbounded = vec![TrayGroup {
            provider_id: "codex".into(),
            metrics: vec![TrayMetric {
                value: "$4".into(),
                detail: String::new(),
                gauge: None,
            }],
        }];
        let fallback = MacMenuBarPresentation {
            icon: MacMenuBarIcon::Mark,
        };

        assert_eq!(
            mac_menu_bar_presentation(&[], crate::models::MenuBarStyle::Text),
            fallback
        );
        assert_eq!(
            mac_menu_bar_presentation(&[], crate::models::MenuBarStyle::Bars),
            fallback
        );
        assert_eq!(
            mac_menu_bar_presentation(&unbounded, crate::models::MenuBarStyle::Bars),
            fallback
        );
    }

    #[test]
    fn bars_use_the_first_four_bounded_metrics_in_layout_order() {
        let metric = |value: f64| TrayMetric {
            value: format!("{value:.0}%"),
            detail: String::new(),
            gauge: Some(TrayGauge {
                display_fraction: value / 100.0,
                remaining_fraction: value / 100.0,
            }),
        };
        let groups = vec![
            TrayGroup {
                provider_id: "claude".into(),
                metrics: vec![
                    metric(10.0),
                    TrayMetric {
                        value: "$4".into(),
                        detail: String::new(),
                        gauge: None,
                    },
                    metric(20.0),
                ],
            },
            TrayGroup {
                provider_id: "codex".into(),
                metrics: vec![metric(30.0), metric(40.0), metric(50.0)],
            },
        ];

        assert_eq!(bar_fractions(&groups), vec![0.1, 0.2, 0.3, 0.4]);
    }

    fn codex_snapshot() -> ProviderSnapshot {
        ProviderSnapshot {
            provider_id: "codex".into(),
            plan: None,
            quotas: vec![
                QuotaWindow {
                    id: "session".into(),
                    label: "Session".into(),
                    used_percent: 25.0,
                    resets_at: None,
                    period_seconds: 18_000,
                    format: crate::models::QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
                QuotaWindow {
                    id: "weekly".into(),
                    label: "Weekly".into(),
                    used_percent: 60.0,
                    resets_at: None,
                    period_seconds: 604_800,
                    format: crate::models::QuotaFormat::Percent,
                    used_value: None,
                    limit_value: None,
                    unit: None,
                    estimated: false,
                    source_note: None,
                },
            ],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        }
    }

    #[test]
    fn cursor_merged_pool_replaces_only_the_default_pair_without_changing_saved_pins() {
        let mut snapshot = codex_snapshot();
        snapshot.provider_id = "cursor".into();
        snapshot.quotas.truncate(1);
        snapshot.quotas[0].id = "usage".into();
        let provider = ProviderViewState {
            snapshot: Some(snapshot),
            source: SnapshotSource::Live,
            ..ProviderViewState::default()
        };
        let state = UsageViewState {
            providers: [("cursor".into(), provider)].into_iter().collect(),
            ..Default::default()
        };
        let catalog = ProviderRegistry::from_definitions(vec![cursor::definition()]).unwrap();
        let mut settings = default_settings(&catalog, &HashSet::from(["cursor".to_owned()]));
        let groups = resolved_groups(&state, &settings, &catalog);
        assert_eq!(groups[0].metrics.len(), 1);
        assert_eq!(groups[0].metrics[0].value, "75%");
        assert!(!settings.providers[0].metrics[0].pinned);
        settings.providers[0].metrics[1].pinned = false;
        assert!(resolved_groups(&state, &settings, &catalog).is_empty());
    }

    #[test]
    fn pinned_quota_metrics_resolve_in_layout_order() {
        let provider_state = ProviderViewState {
            snapshot: Some(codex_snapshot()),
            source: SnapshotSource::Live,
            ..ProviderViewState::default()
        };
        let state = UsageViewState {
            providers: [("codex".into(), provider_state)].into_iter().collect(),
            ..Default::default()
        };
        let catalog = ProviderRegistry::from_definitions(vec![codex::definition()]).unwrap();
        let groups = resolved_groups(
            &state,
            &default_settings(&catalog, &HashSet::from(["codex".to_owned()])),
            &catalog,
        );
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].provider_id, "codex");
        assert_eq!(groups[0].metrics.len(), 2);
        assert_eq!(groups[0].metrics[0].value, "75%");
        assert_eq!(groups[0].metrics[1].value, "40%");
        assert_eq!(
            text_groups(&groups),
            vec![crate::menu_bar::TextGroup {
                account_badge: None,
                provider_id: "codex".into(),
                values: vec!["75%".into(), "40%".into()],
            }]
        );
        assert_eq!(
            groups[0].metrics[0].gauge,
            Some(TrayGauge {
                display_fraction: 0.75,
                remaining_fraction: 0.75,
            })
        );

        let mut dashboard_hidden = default_settings(&catalog, &HashSet::from(["codex".to_owned()]));
        dashboard_hidden.providers[0].metrics[0].enabled = false;
        let hidden_groups = resolved_groups(&state, &dashboard_hidden, &catalog);
        assert_eq!(hidden_groups[0].metrics[0].value, "75%");

        let mut used_settings = default_settings(&catalog, &HashSet::from(["codex".to_owned()]));
        used_settings.usage_display = crate::models::UsageDisplay::Used;
        let used_groups = resolved_groups(&state, &used_settings, &catalog);
        assert_eq!(
            used_groups[0].metrics[0].gauge,
            Some(TrayGauge {
                display_fraction: 0.25,
                remaining_fraction: 0.75,
            })
        );
        assert_eq!(used_groups[0].metrics[0].value, "25%");
        assert_eq!(bar_fractions(&groups), vec![0.75, 0.4]);
        assert_eq!(bar_fractions(&used_groups), vec![0.25, 0.6]);
    }

    const EXTRA: &str = "codex@1234abcd";

    fn combined_fixture() -> (ProviderRegistry, crate::models::AppSettings, UsageViewState) {
        let id = EXTRA;
        let mut other = codex::definition();
        other.id = id.into();
        other.fallback_enabled = false;
        for metric in &mut other.metrics {
            metric.id = metric.id.replace("codex.", &format!("{id}."));
        }
        let catalog = ProviderRegistry::from_definitions(vec![codex::definition(), other]).unwrap();
        let mut settings = default_settings(&catalog, &HashSet::from(["codex".into(), id.into()]));
        settings.providers[1].metrics[1].pinned = false;
        settings.provider_names.insert(id.into(), "Secret".into());
        let mut state = UsageViewState::default();
        for key in ["codex", id] {
            let mut snapshot = codex_snapshot();
            snapshot.provider_id = key.into();
            if key == id {
                snapshot.quotas[0].used_percent = 65.0;
                snapshot.quotas[1].used_percent = 20.0;
            }
            state.providers.insert(
                key.into(),
                ProviderViewState {
                    snapshot: Some(snapshot),
                    source: SnapshotSource::Live,
                    ..Default::default()
                },
            );
        }
        (catalog, settings, state)
    }

    #[test]
    fn shared_usage_pin_survives_grouping_without_borrowing_an_account_label() {
        let (catalog, mut settings, mut state) = combined_fixture();
        settings
            .provider_names
            .insert("codex".into(), "Personal".into());
        for m in &mut settings.providers[0].metrics {
            m.pinned = m.id == "codex.today" || m.id == "codex.session";
        }
        state.shared_usage.insert(
            "codex".into(),
            UsageHistory {
                today: Some(crate::models::UsagePeriod {
                    tokens: 123,
                    estimated_cost_usd: Some(4.25),
                    cost_estimated: true,
                    estimate_complete: true,
                    model_breakdown: None,
                    unknown_models: vec![],
                }),
                ..Default::default()
            },
        );
        for mode in 0..4 {
            settings.combined_accounts = if mode == 1 {
                vec!["codex".into()]
            } else {
                vec![]
            };
            state.providers.get_mut("codex").unwrap().covered = mode == 2;
            settings.providers[0].enabled = mode != 3;
            let groups = resolved_groups(&state, &settings, &catalog);
            let pins = groups
                .iter()
                .flat_map(|g| &g.metrics)
                .filter(|m| m.detail.contains("Today"))
                .collect::<Vec<_>>();
            if mode == 3 {
                assert!(pins.is_empty());
                continue;
            }
            assert_eq!(pins.len(), 1);
            assert_eq!(pins[0].detail, "Codex Today $4.25");
            assert!(pins[0].gauge.is_none());
        }
    }

    #[test]
    fn menu_bar_disambiguates_pinned_accounts_without_exposing_login_names() {
        let (registry, mut settings, mut state) = combined_fixture();
        settings.providers[1].metrics[0].pinned = true;
        settings
            .provider_names
            .insert("codex".into(), "Home Office".into());
        state.providers.get_mut(EXTRA).unwrap().account_label =
            Some("private@example.invalid".into());
        let badges = |settings: &crate::models::AppSettings| {
            let mut groups = text_groups(&resolved_groups(&state, settings, &registry));
            crate::menu_bar::label_accounts(&mut groups, settings, registry.snapshot().catalog());
            groups
                .into_iter()
                .map(|group| group.account_badge)
                .collect::<Vec<_>>()
        };
        assert_eq!(badges(&settings), [Some("HO".into()), Some("S".into())]);
        settings
            .provider_names
            .insert(EXTRA.into(), "Head Office".into());
        assert_eq!(badges(&settings), [Some("D".into()), Some("1".into())]);
        settings.providers.reverse();
        settings
            .provider_names
            .insert(EXTRA.into(), "Studio".into());
        settings.hide_account_names = true;
        assert_eq!(badges(&settings), [Some("1".into()), Some("D".into())]);
        settings.combined_accounts = vec!["codex".into()];
        assert_eq!(badges(&settings), [None]);
        settings.combined_accounts.clear();
        settings.providers[0].enabled = false;
        assert_eq!(badges(&settings), [None]);
    }

    #[test]
    fn automatic_pins_follow_only_the_matching_saved_account_without_changing_settings() {
        let (catalog, mut settings, mut state) = combined_fixture();
        let automatic = state.providers.get_mut("codex").unwrap();
        automatic.covered = true;
        automatic.snapshot = None;
        automatic.covered_identity = Some("current-workspace-member".into());
        let saved = state.providers.get_mut(EXTRA).unwrap();
        saved.snapshot_identity = Some("current-workspace-member".into());
        for metric in &mut settings.providers[1].metrics {
            metric.pinned = false;
        }
        let original = settings.clone();
        let groups = resolved_groups(&state, &settings, &catalog);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].provider_id, EXTRA);
        assert_eq!(text_groups(&groups)[0].values, ["35%", "80%"]);
        assert_eq!(primary_gauge(&groups).unwrap().display_fraction, 0.35);
        assert_eq!(groups[0].metrics[0].detail, "Secret Session 35% left");
        assert_eq!(settings, original);
        assert!(!serde_json::to_string(&state)
            .unwrap()
            .contains("current-workspace-member"));

        settings.hide_account_names = true;
        assert!(!resolved_groups(&state, &settings, &catalog)[0].metrics[0]
            .detail
            .contains("Secret"));
        settings.providers[1].metrics[1].pinned = true;
        assert_eq!(
            text_groups(&resolved_groups(&state, &settings, &catalog))[0].values,
            ["80%"]
        );
        settings.providers[1].metrics[1].pinned = false;
        settings.providers[0].enabled = false;
        assert!(resolved_groups(&state, &settings, &catalog).is_empty());
        settings.providers[0].enabled = true;
        settings.providers[1].enabled = false;
        assert!(resolved_groups(&state, &settings, &catalog).is_empty());
        settings.providers[1].enabled = true;
        for identity in [None, Some("other-member".to_string())] {
            state.providers.get_mut("codex").unwrap().covered_identity = identity;
            assert!(resolved_groups(&state, &settings, &catalog).is_empty());
        }
        // A new automatic login owns the original pins again.
        state.providers.insert(
            "codex".into(),
            ProviderViewState {
                snapshot: Some(codex_snapshot()),
                snapshot_identity: Some("another-account".into()),
                source: SnapshotSource::Live,
                ..Default::default()
            },
        );
        let restored = resolved_groups(&state, &settings, &catalog);
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].provider_id, "codex");
        assert_eq!(text_groups(&restored)[0].values, ["75%", "40%"]);
    }

    #[test]
    fn combined_tray_places_a_later_accounts_pin_before_the_next_shared_limit() {
        let (catalog, mut settings, state) = combined_fixture();
        settings.combined_accounts.push("codex".into());
        settings.providers[0].metrics[0].enabled = false;
        settings.providers[0].metrics[0].pinned = false;
        let before = settings.providers.clone();
        for order in [vec![], vec!["weekly".into()]] {
            settings.combined_limit_order.insert("codex".into(), order);
            let combined = resolved_groups(&state, &settings, &catalog);
            assert_eq!(text_groups(&combined)[0].values, ["35%", "60%"]);
            assert_eq!(bar_fractions(&combined), [0.35, 0.6]);
        }
        assert_eq!(settings.providers, before);
    }

    #[test]
    fn combined_order_follows_the_group_without_reordering_individual_pins() {
        let (catalog, mut settings, state) = combined_fixture();
        let separate = resolved_groups(&state, &settings, &catalog);
        settings.combined_accounts.push("codex".into());
        settings
            .combined_limit_order
            .insert("codex".into(), vec!["weekly".into(), "session".into()]);
        let combined = resolved_groups(&state, &settings, &catalog);
        assert_eq!(text_groups(&combined)[0].values, ["60%", "55%"]);
        assert_eq!(bar_fractions(&combined), [0.6, 0.55]);
        settings.combined_accounts.clear();
        assert_eq!(resolved_groups(&state, &settings, &catalog), separate);
    }

    #[test]
    fn combined_tray_keeps_pins_and_uses_every_visible_account_once() {
        let (catalog, mut settings, mut state) = combined_fixture();
        let id = EXTRA;
        let separate = resolved_groups(&state, &settings, &catalog);
        assert_eq!(separate.len(), 2);
        settings.combined_accounts.push("codex".into());
        let combined = resolved_groups(&state, &settings, &catalog);
        assert_eq!(combined.len(), 1);
        assert_eq!(text_groups(&combined)[0].values, ["55%", "60%"]);
        assert_eq!(combined[0].metrics[0].detail, "Codex Session 55% left");
        assert_eq!(bar_fractions(&combined), [0.55, 0.6]);
        settings.combined_accounts.clear();
        assert_eq!(resolved_groups(&state, &settings, &catalog), separate);
        settings.combined_accounts.push("codex".into());
        state.providers.get_mut(id).unwrap().snapshot = None;
        let partial = resolved_groups(&state, &settings, &catalog);
        assert_eq!(text_groups(&partial)[0].values, ["75%", "40%"]);
        assert!(partial[0].metrics[0].detail.contains("1/2"));
        state.providers.get_mut(id).unwrap().covered = true;
        assert_eq!(resolved_groups(&state, &settings, &catalog), separate[..1]);
    }

    #[test]
    fn combined_tray_preserves_hidden_pins_and_wraps_extra_text_values() {
        let (catalog, mut settings, mut state) = combined_fixture();
        settings.combined_accounts.push("codex".into());
        settings.providers[0].metrics[0].enabled = false;
        settings.providers[1].metrics[1].enabled = false;
        let credit = settings.providers[1]
            .metrics
            .iter_mut()
            .find(|m| m.id == format!("{EXTRA}.credits"))
            .unwrap();
        credit.pinned = true;
        for account in state.providers.values_mut() {
            account
                .snapshot
                .as_mut()
                .unwrap()
                .value_metrics
                .push(ValueMetric {
                    id: "credits".into(),
                    label: "Extra Usage".into(),
                    values: vec![
                        MetricValue {
                            currency: None,
                            number: 20.0,
                            kind: MetricValueKind::Dollars,
                            label: None,
                            estimated: false,
                        },
                        MetricValue {
                            currency: None,
                            number: 10.0,
                            kind: MetricValueKind::Count,
                            label: Some("credits".into()),
                            estimated: false,
                        },
                    ],
                    expiries_at: Vec::new(),
                });
        }
        let groups = resolved_groups(&state, &settings, &catalog);
        let text = text_groups(&groups);
        assert_eq!(text.len(), 2);
        assert_eq!(text[0].values, ["55%", "40%"]);
        assert_eq!(text[1].values, ["$40 · 20 credits"]);
        assert_eq!(text[1].provider_id, "codex");
        assert_eq!(bar_fractions(&groups), [0.55, 0.4]);
    }

    #[test]
    fn combined_tray_excludes_expired_readings_and_avoids_rounding_to_exhaustion() {
        let (catalog, mut settings, mut state) = combined_fixture();
        settings.combined_accounts.push("codex".into());
        for (id, account) in &mut state.providers {
            let quotas = &mut account.snapshot.as_mut().unwrap().quotas;
            quotas[0].used_percent = if id == EXTRA { 99.7 } else { 100.0 };
            quotas[1].resets_at = Some(Utc::now() - chrono::Duration::seconds(1));
        }
        let groups = resolved_groups(&state, &settings, &catalog);
        assert_eq!(text_groups(&groups)[0].values, ["<1%"]);
        settings.usage_display = crate::models::UsageDisplay::Used;
        assert_eq!(
            text_groups(&resolved_groups(&state, &settings, &catalog))[0].values,
            [">99%"]
        );
    }

    #[test]
    fn combined_tray_keeps_overage_and_unrelated_units_separate() {
        let (catalog, mut settings, mut state) = combined_fixture();
        settings.combined_accounts.push("codex".into());
        for (id, account) in &mut state.providers {
            let quotas = &mut account.snapshot.as_mut().unwrap().quotas;
            quotas[0].format = crate::models::QuotaFormat::Count;
            quotas[0].limit_value = Some(if id == EXTRA { 90.0 } else { 10.0 });
            quotas[0].used_value = Some(if id == EXTRA { 15.0 } else { 13.0 });
            quotas[1].period_seconds = if id == EXTRA { 18000 } else { 604800 };
        }
        let groups = resolved_groups(&state, &settings, &catalog);
        assert_eq!(bar_fractions(&groups), [0.75, 0.4, 0.8]);
        assert_eq!(groups[0].metrics[0].value, "75");
        settings.usage_display = crate::models::UsageDisplay::Used;
        assert_eq!(
            resolved_groups(&state, &settings, &catalog)[0].metrics[0].value,
            "28"
        );
    }

    #[test]
    fn count_quota_display_changes_text_and_fill_but_not_status_fraction() {
        let snapshot = ProviderSnapshot {
            provider_id: "cursor".into(),
            plan: None,
            quotas: vec![QuotaWindow {
                id: "requests".into(),
                label: "Requests".into(),
                used_percent: 25.0,
                resets_at: None,
                period_seconds: 2_592_000,
                format: crate::models::QuotaFormat::Count,
                used_value: Some(25.0),
                limit_value: Some(100.0),
                unit: Some("searches".into()),
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        };
        let catalog = ProviderRegistry::from_definitions(vec![cursor::definition()]).unwrap();
        let catalog = catalog.snapshot();
        let definition = catalog.metric("cursor.requests").unwrap();

        let left =
            super::tray_metric(definition, &snapshot, crate::models::UsageDisplay::Left).unwrap();
        let used =
            super::tray_metric(definition, &snapshot, crate::models::UsageDisplay::Used).unwrap();

        assert_eq!(left.value, "75");
        assert_eq!(left.detail, "Requests 75 searches left");
        assert_eq!(used.value, "25");
        assert_eq!(used.detail, "Requests 25 searches used");
        assert_eq!(
            left.gauge,
            Some(TrayGauge {
                display_fraction: 0.75,
                remaining_fraction: 0.75,
            })
        );
        assert_eq!(
            used.gauge,
            Some(TrayGauge {
                display_fraction: 0.25,
                remaining_fraction: 0.75,
            })
        );
    }

    #[test]
    fn pinned_metrics_without_a_snapshot_do_not_leave_placeholder_content() {
        let catalog = ProviderRegistry::from_definitions(vec![codex::definition()]).unwrap();
        let settings = default_settings(&catalog, &HashSet::from(["codex".to_owned()]));
        assert!(resolved_groups(&UsageViewState::default(), &settings, &catalog).is_empty());
    }

    #[test]
    fn token_fallback_stays_compact() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(12_340), "12.3K");
        assert_eq!(format_tokens(2_500_000), "2.5M");
    }

    #[test]
    fn gauge_uses_the_first_pinned_quota_metric() {
        let groups = vec![TrayGroup {
            provider_id: "codex".into(),
            metrics: vec![
                TrayMetric {
                    value: "10".into(),
                    detail: "Credits 10".into(),
                    gauge: None,
                },
                TrayMetric {
                    value: "40%".into(),
                    detail: "Session 40% left".into(),
                    gauge: Some(TrayGauge {
                        display_fraction: 0.4,
                        remaining_fraction: 0.4,
                    }),
                },
                TrayMetric {
                    value: "80%".into(),
                    detail: "Weekly 80% left".into(),
                    gauge: Some(TrayGauge {
                        display_fraction: 0.8,
                        remaining_fraction: 0.8,
                    }),
                },
            ],
        }];
        assert_eq!(
            primary_gauge(&groups),
            Some(TrayGauge {
                display_fraction: 0.4,
                remaining_fraction: 0.4,
            })
        );
    }

    #[test]
    fn pinned_value_metrics_keep_numeric_values_outside_quota_bars() {
        let snapshot = ProviderSnapshot {
            provider_id: "codex".into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: vec![ValueMetric {
                id: "credits".into(),
                label: "Extra Usage".into(),
                values: vec![
                    MetricValue {
                        currency: None,
                        number: 32.84,
                        kind: MetricValueKind::Dollars,
                        label: None,
                        estimated: true,
                    },
                    MetricValue {
                        currency: None,
                        number: 821.0,
                        kind: MetricValueKind::Count,
                        label: Some("credits".into()),
                        estimated: false,
                    },
                ],
                expiries_at: Vec::new(),
            }],
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        };
        let catalog = ProviderRegistry::from_definitions(vec![codex::definition()]).unwrap();
        let metric = super::tray_metric(
            catalog.snapshot().metric("codex.credits").unwrap(),
            &snapshot,
            crate::models::UsageDisplay::Left,
        )
        .unwrap();
        assert_eq!(metric.value, "$33 · 821 credits");
        assert_eq!(metric.detail, "Extra Usage $32.84 · 821 credits");
        assert_eq!(metric.gauge, None);
    }

    #[test]
    fn pinned_status_metrics_keep_text_and_never_create_a_gauge() {
        let snapshot = ProviderSnapshot {
            provider_id: "grok".into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: vec![StatusMetric {
                id: "payAsYouGo".into(),
                label: "Extra Usage".into(),
                text: "2500 cap".into(),
                tone: StatusTone::Positive,
                subtitle: None,
            }],
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        };
        let definition = MetricDefinition::status(
            "grok.payAsYouGo",
            "Extra Usage",
            "payAsYouGo",
            true,
            MetricSection::AlwaysVisible,
            true,
            "E",
        );

        let metric =
            super::tray_metric(&definition, &snapshot, crate::models::UsageDisplay::Left).unwrap();

        assert_eq!(metric.value, "2500 cap");
        assert_eq!(metric.detail, "Extra Usage 2500 cap");
        assert_eq!(metric.gauge, None);
        assert!(bar_fractions(&[TrayGroup {
            provider_id: "grok".into(),
            metrics: vec![metric],
        }])
        .is_empty());
    }
}
