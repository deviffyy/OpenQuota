use chrono::{DateTime, Utc};

use super::{quota_metric, render_value_metric, TrayMetric};
use crate::models::{
    MetricDefinition, MetricSource, ProviderSnapshot, QuotaFormat, QuotaWindow, UsageDisplay,
    ValueMetric,
};
use crate::{models::ProviderLayout, providers::RegistrySnapshot, service::UsageViewState};

pub(super) fn supports(source: &MetricSource) -> bool {
    matches!(
        source,
        MetricSource::Quota { .. } | MetricSource::Value { .. } | MetricSource::QuotaOrValue { .. }
    )
}

pub(super) fn pinned(
    family: &str,
    accounts: &[&ProviderLayout],
    state: &UsageViewState,
    registry: &RegistrySnapshot,
    settings: &crate::models::AppSettings,
) -> Vec<TrayMetric> {
    let Some(base) = registry.definition(family) else {
        return Vec::new();
    };
    let now = Utc::now();
    let mut seen = Vec::new();
    let mut metrics = Vec::new();
    let mut pins: Vec<_> = accounts
        .iter()
        .flat_map(|p| &p.metrics)
        .filter(|m| m.pinned)
        .filter_map(|m| registry.metric(&m.id))
        .filter(|metric| supports(&metric.source))
        .collect();
    if let Some(order) = settings.combined_limit_order.get(family) {
        pins.sort_by_key(|metric| {
            order
                .iter()
                .position(|id| metric.source.source_id() == Some(id.as_str()))
                .unwrap_or(usize::MAX)
        });
    }
    for metric in pins {
        if seen.contains(&&metric.source) {
            continue;
        }
        seen.push(&metric.source);
        // Dashboard visibility and tray pins are independent. An account
        // contributes when it shows the reading in either place.
        let readings = accounts.iter().filter_map(|p| {
            let snapshot = state.providers.get(&p.id)?.snapshot.as_ref()?;
            p.metrics
                .iter()
                .any(|m| {
                    (m.enabled || m.pinned)
                        && registry
                            .metric(&m.id)
                            .is_some_and(|d| d.source == metric.source)
                })
                .then_some(snapshot)
        });
        metrics.extend(resolve(
            metric,
            readings,
            &base.display_name,
            accounts.len(),
            settings.usage_display,
            now,
        ));
    }
    metrics
}

// Pool only the selected reading. Account snapshots and notification state stay independent.
fn resolve<'a>(
    definition: &MetricDefinition,
    snapshots: impl Iterator<Item = &'a ProviderSnapshot>,
    family: &str,
    total: usize,
    display: UsageDisplay,
    now: DateTime<Utc>,
) -> Vec<TrayMetric> {
    let Some(tray) = &definition.tray else {
        return Vec::new();
    };
    let Some(source) = definition.source.source_id() else {
        return Vec::new();
    };
    let mut windows: Vec<Vec<&QuotaWindow>> = Vec::new();
    let mut values: Vec<&ValueMetric> = Vec::new();
    for snapshot in snapshots {
        if !matches!(definition.source, MetricSource::Value { .. }) {
            if let Some(q) = snapshot.quotas.iter().find(|q| q.id == source) {
                if !usable(q, now) {
                    continue;
                }
                if let Some(group) = windows.iter_mut().find(|group| {
                    let first = group[0];
                    first.format == q.format
                        && first.unit == q.unit
                        && first.period_seconds == q.period_seconds
                }) {
                    group.push(q)
                } else {
                    windows.push(vec![q])
                }
                continue;
            }
        }
        if !matches!(definition.source, MetricSource::Quota { .. }) {
            if let Some(value) = snapshot
                .value_metrics
                .iter()
                .find(|v| v.id == source && !v.values.is_empty())
            {
                values.push(value);
            }
        }
    }
    let label = |mut metric: TrayMetric, count: usize| {
        metric.detail = if count == total {
            format!("{family} {}", metric.detail)
        } else {
            format!("{family} {} ({count}/{total})", metric.detail)
        };
        metric
    };
    let mut result = windows
        .iter()
        .map(|group| label(quota_metric(&pool(group), display, true), group.len()))
        .collect::<Vec<_>>();
    if let Some(first) = values.first() {
        let mut sum = ValueMetric {
            id: source.to_owned(),
            label: first.label.clone(),
            values: Vec::new(),
            expiries_at: Vec::new(),
        };
        for item in values.iter().flat_map(|v| &v.values) {
            if let Some(existing) = sum
                .values
                .iter_mut()
                .find(|v| v.kind == item.kind && v.label == item.label)
            {
                existing.number += item.number;
            } else {
                sum.values.push(item.clone());
            }
        }
        result.push(label(
            render_value_metric(&sum, tray.suffix.as_deref()),
            values.len(),
        ));
    }
    result
}

fn usable(q: &QuotaWindow, now: DateTime<Utc>) -> bool {
    if q.resets_at.is_some_and(|t| t <= now) {
        return false;
    }
    match q.format {
        QuotaFormat::Percent => q.used_percent.is_finite(),
        _ => {
            q.limit_value
                .is_some_and(|limit| limit > 0.0 && limit.is_finite())
                && q.used_value.is_some_and(f64::is_finite)
        }
    }
}

fn pool(group: &[&QuotaWindow]) -> QuotaWindow {
    let mut quota = group[0].clone();
    let percent = quota.format == QuotaFormat::Percent;
    let (mut used, mut consumed, mut capacity) = (0.0, 0.0, 0.0);
    for q in group {
        let (amount, limit) = if percent {
            (q.used_percent, 100.0)
        } else {
            (
                q.used_value.unwrap_or_default(),
                q.limit_value.unwrap_or_default(),
            )
        };
        used += amount.max(0.0);
        consumed += amount.clamp(0.0, limit);
        capacity += limit;
    }
    quota.used_percent = consumed / capacity * 100.0;
    quota.limit_value = (!percent).then_some(capacity);
    quota.used_value = (!percent).then_some(used);
    quota
}
