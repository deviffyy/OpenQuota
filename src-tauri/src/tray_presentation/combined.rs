use std::collections::BTreeMap;

use chrono::{DateTime, Utc};

use super::{quota_metric, render_value_metric, TrayMetric};
use crate::models::{
    MetricDefinition, MetricSection, MetricSource, ProviderSnapshot, QuotaFormat, QuotaWindow,
    UsageDisplay, ValueMetric,
};
use crate::{models::ProviderLayout, providers::RegistrySnapshot, service::UsageViewState};

pub(super) fn supports(source: &MetricSource) -> bool {
    matches!(
        source,
        MetricSource::Quota { .. } | MetricSource::Value { .. } | MetricSource::QuotaOrValue { .. }
    )
}

// Like the combined panel, fill gaps from right to left. A later account
// can add limits before a shared one without reversing an existing pair.
fn insert_missing<'a>(order: &mut Vec<&'a str>, incoming: &[&'a str]) {
    let mut before = order.len();
    for &id in incoming.iter().rev() {
        if let Some(index) = order.iter().position(|key| *key == id) {
            before = index;
        } else {
            order.insert(before, id);
        }
    }
}

enum Reading<'a> {
    Quota(&'a QuotaWindow),
    Value(&'a ValueMetric),
}

fn reading<'a>(
    source: &MetricSource,
    snapshot: &'a ProviderSnapshot,
    now: DateTime<Utc>,
) -> Option<Reading<'a>> {
    let id = source.source_id()?;
    if matches!(
        source,
        MetricSource::Quota { .. } | MetricSource::QuotaOrValue { .. }
    ) {
        if let Some(q) = snapshot.quotas.iter().find(|q| q.id == id) {
            return usable(q, now).then_some(Reading::Quota(q));
        }
    }
    if matches!(
        source,
        MetricSource::Value { .. } | MetricSource::QuotaOrValue { .. }
    ) {
        return snapshot
            .value_metrics
            .iter()
            .find(|v| v.id == id && !v.values.is_empty())
            .map(Reading::Value);
    }
    None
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
    let mut pins = BTreeMap::new();
    for metric in accounts
        .iter()
        .flat_map(|p| &p.metrics)
        .filter(|layout| layout.pinned)
        .filter_map(|layout| registry.metric(&layout.id))
        .filter(|metric| supports(&metric.source))
    {
        if let Some(key) = metric.source.source_id() {
            pins.entry(key).or_insert_with(|| (metric, Vec::new()));
        }
    }
    if pins.is_empty() {
        return Vec::new();
    }
    let mut reported = Vec::new();
    for account in accounts {
        let Some(snapshot) = state
            .providers
            .get(&account.id)
            .and_then(|s| s.snapshot.as_ref())
        else {
            continue;
        };
        let mut rows = Vec::new();
        for section in [MetricSection::AlwaysVisible, MetricSection::OnDemand] {
            for layout in account
                .metrics
                .iter()
                .filter(|m| m.section == section && (m.enabled || m.pinned))
            {
                let Some(metric) = registry.metric(&layout.id) else {
                    continue;
                };
                let Some(value) = reading(&metric.source, snapshot, now) else {
                    continue;
                };
                let key = match &value {
                    Reading::Quota(q) => q.id.as_str(),
                    Reading::Value(v) => v.id.as_str(),
                };
                // Unpinned rows still determine the order of surrounding pins.
                rows.push(key);
                if let Some((pin, readings)) = pins.get_mut(key) {
                    if pin.source == metric.source {
                        readings.push(value);
                    }
                }
            }
        }
        insert_missing(&mut reported, &rows);
    }
    let mut order: Vec<_> = settings
        .combined_limit_order
        .get(family)
        .into_iter()
        .flatten()
        .map(String::as_str)
        .collect();
    insert_missing(&mut order, &reported);
    let mut metrics = Vec::new();
    for id in order {
        if let Some((pin, readings)) = pins.remove(id) {
            metrics.extend(resolve(
                pin,
                readings,
                &base.display_name,
                accounts.len(),
                settings.usage_display,
            ));
        }
    }
    metrics
}

// Pool only the selected reading. Account snapshots and notification state stay independent.
fn resolve(
    definition: &MetricDefinition,
    readings: Vec<Reading<'_>>,
    family: &str,
    total: usize,
    display: UsageDisplay,
) -> Vec<TrayMetric> {
    let Some(tray) = &definition.tray else {
        return Vec::new();
    };
    let Some(source) = definition.source.source_id() else {
        return Vec::new();
    };
    let mut windows: Vec<Vec<&QuotaWindow>> = Vec::new();
    let mut values: Vec<&ValueMetric> = Vec::new();
    for value in readings {
        match value {
            Reading::Quota(q) => {
                if let Some(group) = windows.iter_mut().find(|group| {
                    let first = group[0];
                    first.format == q.format
                        && first.unit == q.unit
                        && first.period_seconds == q.period_seconds
                }) {
                    group.push(q);
                } else {
                    windows.push(vec![q]);
                }
            }
            Reading::Value(value) => values.push(value),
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
