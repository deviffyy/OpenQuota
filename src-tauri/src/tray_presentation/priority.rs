use crate::models::{
    AppSettings, MetricDefinition, MetricSource, ProviderSnapshot, ProviderViewState, QuotaFormat,
    SnapshotSource,
};
use crate::pacing::{self, PaceSeverity};
use chrono::{DateTime, Utc};

pub(super) fn current(row: &ProviderViewState, id: &str, now: DateTime<Utc>) -> bool {
    row.source == SnapshotSource::Live
        && !row.stale
        && row.error.is_none()
        && row.error_kind.is_none()
        && row.snapshot.as_ref().is_some_and(|snapshot| {
            snapshot.provider_id == id
                && snapshot.refreshed_at <= now
                && now - snapshot.refreshed_at < crate::policy::STALE_AFTER
        })
}

pub(super) fn matches(
    metric: &MetricDefinition,
    snapshot: &ProviderSnapshot,
    settings: &AppSettings,
    now: DateTime<Utc>,
) -> bool {
    let Some(source) = metric.source.source_id() else {
        return false;
    };
    if metric.balance.is_some() {
        let Some(value) = snapshot.value_metrics.iter().find(|item| item.id == source) else {
            return false;
        };
        let mut measured = value
            .values
            .iter()
            .filter(|item| !item.estimated)
            .peekable();
        return measured.peek().is_some() && measured.all(|reading| reading.number == 0.0);
    }
    if !matches!(
        metric.source,
        MetricSource::Quota { .. } | MetricSource::QuotaOrValue { .. }
    ) {
        return false;
    }
    let Some(q) = snapshot.quotas.iter().find(|q| q.id == source) else {
        return false;
    };
    if q.estimated
        || !q.used_percent.is_finite()
        || q.used_percent < 0.0
        || q.resets_at.is_some_and(|reset| reset <= now)
        || (q.format != QuotaFormat::Percent
            && (q.used_value.is_none() || !q.limit_value.is_some_and(|limit| limit > 0.0)))
    {
        return false;
    }
    let warning = settings
        .quota_thresholds
        .map_or(20, |levels| levels.warning);
    (100.0 - q.used_percent).round() <= f64::from(warning)
        || matches!(
            pacing::project(q, now).severity,
            PaceSeverity::RunningOut | PaceSeverity::Spent
        )
        || pacing::unused_near_reset(q, snapshot.refreshed_at, now) == Some(true)
}
