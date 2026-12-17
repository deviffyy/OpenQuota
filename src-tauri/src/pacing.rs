use std::{
    collections::{HashMap, HashSet},
    sync::Mutex,
};

use chrono::{DateTime, Duration, Utc};

use crate::models::{
    AppSettings, MetricSource, NotificationPreferences, ProviderSnapshot, QuotaFormat, QuotaWindow,
};
use crate::providers::ProviderRegistry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PaceSeverity {
    Untracked,
    Healthy,
    Close,
    RunningOut,
    Spent,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PaceProjection {
    pub severity: PaceSeverity,
    pub projected_used_percent: Option<f64>,
    pub even_pace_percent: Option<f64>,
    pub run_out_at: Option<DateTime<Utc>>,
}

pub fn project(window: &QuotaWindow, now: DateTime<Utc>) -> PaceProjection {
    let used = window.used_percent.clamp(0.0, 100.0);
    if is_visibly_spent(window, used) {
        return PaceProjection {
            severity: PaceSeverity::Spent,
            projected_used_percent: Some(100.0),
            even_pace_percent: None,
            run_out_at: Some(now),
        };
    }
    if used <= 0.0 {
        return level_projection(used);
    }
    let Some(resets_at) = window.resets_at else {
        return level_projection(used);
    };
    if window.period_seconds == 0 || resets_at <= now {
        return level_projection(used);
    }
    let period = Duration::seconds(window.period_seconds as i64);
    let starts_at = resets_at - period;
    let elapsed_seconds = now
        .signed_duration_since(starts_at)
        .num_milliseconds()
        .max(0) as f64
        / 1000.0;
    let progress = (elapsed_seconds / window.period_seconds as f64).clamp(0.0, 1.0);
    // Very young windows carry too little signal for a useful burn-rate projection.
    if elapsed_seconds < (window.period_seconds as f64 * 0.01).max(60.0) {
        return level_projection(used);
    }
    let projected = used / progress;
    if projected <= 90.0 {
        return PaceProjection {
            severity: PaceSeverity::Healthy,
            projected_used_percent: Some(projected),
            even_pace_percent: Some(progress * 100.0),
            run_out_at: None,
        };
    }
    if used < 5.0 {
        return level_projection(used);
    }
    if projected <= 100.0 {
        return PaceProjection {
            severity: if (100.0 - projected).round() >= 1.0 {
                PaceSeverity::Close
            } else {
                PaceSeverity::RunningOut
            },
            projected_used_percent: Some(projected),
            even_pace_percent: Some(progress * 100.0),
            run_out_at: None,
        };
    }
    let candidate =
        starts_at + Duration::milliseconds((elapsed_seconds * 1000.0 * 100.0 / used) as i64);
    let run_out_at = (candidate > now && candidate < resets_at).then_some(candidate);
    PaceProjection {
        severity: PaceSeverity::RunningOut,
        projected_used_percent: Some(projected),
        even_pace_percent: Some(progress * 100.0),
        run_out_at,
    }
}

fn is_visibly_spent(window: &QuotaWindow, used_percent: f64) -> bool {
    if window.format == QuotaFormat::Dollars {
        if let (Some(used), Some(limit)) = (window.used_value, window.limit_value) {
            if limit > 0.0 {
                return ((limit - used) * 100.0).round() / 100.0 <= 0.0;
            }
        }
    }
    (100.0 - used_percent).round() <= 0.0
}

fn level_projection(_used: f64) -> PaceProjection {
    PaceProjection {
        severity: PaceSeverity::Untracked,
        projected_used_percent: None,
        even_pace_percent: None,
        run_out_at: None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Milestone {
    UnusedQuota,
    AlmostOut,
    CuttingItClose,
    WillRunOut,
}

impl Milestone {
    pub fn title(self) -> &'static str {
        match self {
            Self::UnusedQuota => "Unused Quota",
            Self::AlmostOut => "Almost Out",
            Self::CuttingItClose => "Cutting It Close",
            Self::WillRunOut => "Will Run Out",
        }
    }

    pub fn body(self, critical: Option<u8>) -> String {
        match self {
            Self::UnusedQuota => {
                "More than half remains and this limit resets within 24 hours.".into()
            }
            Self::AlmostOut => match critical {
                Some(limit) => format!("{limit}% or less remains for this window."),
                None => "Under 10% usage remaining for this window.".into(),
            },
            Self::CuttingItClose => "Projected to finish close to your limit.".into(),
            Self::WillRunOut => "Projected to run out before the limit resets.".into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaceAlert {
    pub milestone: Milestone,
    pub provider: String,
    pub metric: String,
    metric_id: String,
    identity: Option<String>,
    period: u64,
    previous_severity: Option<PaceSeverity>,
    previous_was_low: bool,
}

#[derive(Debug, Clone, Default)]
struct NotificationState {
    critical: Option<u8>,
    reminder_primed: bool,
    identity: Option<String>,
    period: u64,
    resets_at: Option<DateTime<Utc>>,
    fired: HashSet<Milestone>,
    previous: Option<PaceSeverity>,
    was_low: bool,
    primed: bool,
}

impl NotificationState {
    fn low_quota(&self, remaining: f64) -> bool {
        self.critical.map_or(remaining < 10.0, |limit| {
            remaining.round() <= f64::from(limit)
        })
    }

    fn remind_if_due(
        &mut self,
        window: &QuotaWindow,
        observed: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> bool {
        let Some(due) = unused_near_reset(window, observed, now) else {
            return false;
        };
        let primed = std::mem::replace(&mut self.reminder_primed, true);
        if !due {
            return false;
        }
        self.fired.insert(Milestone::UnusedQuota) && primed
    }
}

// Use the reading's own timestamp. Another provider refreshing later
// cannot move an old observation into the final day.
pub(crate) fn unused_near_reset(
    window: &QuotaWindow,
    observed: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Option<bool> {
    if window.estimated
        || window.period_seconds <= 86_400
        || window.format == QuotaFormat::Dollars
        || !(0.0..=100.0).contains(&window.used_percent)
        || observed > now
    {
        return None;
    }

    let reset = window.resets_at.filter(|end| *end > now)?;
    Some(reset - observed <= Duration::hours(24) && (100.0 - window.used_percent).round() > 50.0)
}

#[derive(Default)]
pub struct NotificationEvaluator {
    states: Mutex<HashMap<String, NotificationState>>,
}

impl NotificationEvaluator {
    pub fn prune(&self, settings: &AppSettings) {
        let active = settings
            .providers
            .iter()
            .filter(|provider| provider.enabled)
            .flat_map(|provider| {
                provider
                    .metrics
                    .iter()
                    .filter(|metric| metric.enabled)
                    .map(|metric| metric.id.clone())
            })
            .collect::<HashSet<_>>();
        if let Ok(mut states) = self.states.lock() {
            states.retain(|metric_id, _| active.contains(metric_id));
        }
    }

    pub fn rollback(&self, alerts: &[PaceAlert]) {
        let Ok(mut states) = self.states.lock() else {
            return;
        };
        for alert in alerts {
            let Some(state) = states.get_mut(&alert.metric_id) else {
                continue;
            };
            if state.identity != alert.identity || state.period != alert.period {
                continue;
            }
            state.fired.remove(&alert.milestone);
            match alert.milestone {
                Milestone::AlmostOut => state.was_low = alert.previous_was_low,
                Milestone::UnusedQuota => {}
                _ => state.previous = alert.previous_severity,
            }
        }
    }

    pub fn evaluate(
        &self,
        snapshot: &ProviderSnapshot,
        identity: Option<&str>,
        live: bool,
        settings: &AppSettings,
        registry: &ProviderRegistry,
        now: DateTime<Utc>,
    ) -> Vec<PaceAlert> {
        let Some(provider) = settings
            .providers
            .iter()
            .find(|provider| provider.id == snapshot.provider_id && provider.enabled)
        else {
            return Vec::new();
        };
        let registry = registry.snapshot();
        let Some(provider_definition) = registry.definition(&snapshot.provider_id) else {
            return Vec::new();
        };
        let enabled = provider
            .metrics
            .iter()
            .filter(|metric| metric.enabled)
            .map(|metric| metric.id.as_str())
            .collect::<HashSet<_>>();
        let Ok(mut states) = self.states.lock() else {
            return Vec::new();
        };
        let mut alerts = Vec::new();
        for window in &snapshot.quotas {
            let Some(metric_definition) = provider_definition.metrics.iter().find(|metric| {
                matches!(
                    &metric.source,
                    MetricSource::Quota { source_id, .. }
                        | MetricSource::QuotaOrValue { source_id, .. }
                        if source_id == &window.id
                )
            }) else {
                continue;
            };
            if !enabled.contains(metric_definition.id.as_str()) {
                continue;
            }
            let metric_id = metric_definition.id.clone();
            let projection = project(window, now);
            let state = states.entry(metric_id.clone()).or_default();
            // The automatic card keeps its metric IDs when the CLI switches accounts.
            if state.identity.as_deref() != identity {
                *state = NotificationState {
                    identity: identity.map(str::to_owned),
                    ..Default::default()
                };
            }
            let critical = settings.quota_thresholds.map(|limits| limits.critical);
            let remaining = 100.0 - window.used_percent.clamp(0.0, 100.0);
            if state.critical != critical {
                // Changing a preference is not a quota crossing.
                state.critical = critical;
                state.was_low = state.low_quota(remaining);
                state.fired.remove(&Milestone::AlmostOut);
            }
            let mut new_alerts = transition(
                state,
                projection.severity,
                remaining,
                window.resets_at,
                now,
                &settings.notifications,
                &window.label,
            );
            if !settings.notifications.unused_quota {
                state.reminder_primed = false;
            } else if live && state.remind_if_due(window, snapshot.refreshed_at, now) {
                new_alerts.push(PaceAlert {
                    milestone: Milestone::UnusedQuota,
                    provider: String::new(),
                    metric: window.label.clone(),
                    metric_id: String::new(),
                    identity: state.identity.clone(),
                    period: state.period,
                    previous_severity: None,
                    previous_was_low: false,
                });
            }
            for alert in &mut new_alerts {
                alert.provider = settings
                    .provider_display_name(provider_definition, registry.catalog())
                    .to_owned();
                alert.metric_id.clone_from(&metric_id);
            }
            alerts.extend(new_alerts);
        }
        alerts
    }
}

fn transition(
    state: &mut NotificationState,
    severity: PaceSeverity,
    remaining_percent: f64,
    resets_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
    toggles: &NotificationPreferences,
    metric: &str,
) -> Vec<PaceAlert> {
    let severity = match severity {
        PaceSeverity::Spent => PaceSeverity::RunningOut,
        value => value,
    };
    if resets_at.is_some_and(|reset| reset <= now) {
        return Vec::new();
    }
    // Providers can revise a future reset with every poll. Only a boundary
    // that actually passed can start a new alert period.
    if let (Some(current), Some(previous)) = (resets_at, state.resets_at) {
        if previous <= now && current.signed_duration_since(previous).num_milliseconds() > 1_000 {
            state.period += 1;
            state.fired.clear();
            state.previous = None;
            state.was_low = false;
        }
    }
    state.resets_at = resets_at.or(state.resets_at);
    if !state.primed {
        state.primed = true;
        state.previous = (severity != PaceSeverity::Untracked).then_some(severity);
        state.was_low = state.low_quota(remaining_percent);
        return Vec::new();
    }

    let mut milestones = Vec::new();
    let previous = state.previous;
    let previous_was_low = state.was_low;
    if severity != PaceSeverity::Untracked {
        if severity == PaceSeverity::Close
            && previous.is_none_or(|value| value < PaceSeverity::Close)
            && toggles.cutting_it_close
            && !state.fired.contains(&Milestone::CuttingItClose)
        {
            milestones.push(Milestone::CuttingItClose);
        }
        if severity >= PaceSeverity::RunningOut
            && previous.is_none_or(|value| value < PaceSeverity::RunningOut)
            && toggles.will_run_out
            && !state.fired.contains(&Milestone::WillRunOut)
        {
            milestones.push(Milestone::WillRunOut);
        }
        if previous.is_some_and(|value| severity < value) {
            if severity <= PaceSeverity::Healthy {
                state.fired.remove(&Milestone::CuttingItClose);
            }
            if severity <= PaceSeverity::Close {
                state.fired.remove(&Milestone::WillRunOut);
            }
        }
        if previous.is_some_and(|value| severity <= value) || !milestones.is_empty() {
            state.previous = Some(severity);
        }
    }

    let low = state.low_quota(remaining_percent);
    if low && !state.was_low && toggles.almost_out && !state.fired.contains(&Milestone::AlmostOut) {
        milestones.push(Milestone::AlmostOut);
    }
    if !low {
        state.fired.remove(&Milestone::AlmostOut);
    }
    if !low || milestones.contains(&Milestone::AlmostOut) {
        state.was_low = low;
    }
    for milestone in &milestones {
        state.fired.insert(*milestone);
    }
    milestones
        .into_iter()
        .map(|milestone| PaceAlert {
            milestone,
            provider: String::new(),
            metric: metric.into(),
            metric_id: String::new(),
            identity: state.identity.clone(),
            period: state.period,
            previous_severity: previous,
            previous_was_low,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, TimeZone, Utc};

    use super::{
        project, transition, Milestone, NotificationEvaluator, NotificationState, PaceAlert,
        PaceSeverity,
    };
    use crate::models::{
        AppSettings, MetricDefinition, MetricLayout, MetricSection, MetricSource,
        NotificationPreferences, ProviderDefinition, ProviderLayout, ProviderSnapshot, QuotaWindow,
        UsageHistory,
    };
    use crate::providers::ProviderRegistry;

    fn window(used: f64, elapsed_fraction: f64) -> QuotaWindow {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let period = 10_000_u64;
        QuotaWindow {
            id: "session".into(),
            label: "Session".into(),
            used_percent: used,
            resets_at: Some(
                now + Duration::seconds(((1.0 - elapsed_fraction) * period as f64) as i64),
            ),
            period_seconds: period,
            format: crate::models::QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        }
    }

    #[test]
    fn projection_colors_by_expected_usage_at_reset() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        assert_eq!(
            project(&window(30.0, 0.5), now).severity,
            PaceSeverity::Healthy
        );
        assert_eq!(
            project(&window(46.0, 0.5), now).severity,
            PaceSeverity::Close
        );
        assert_eq!(
            project(&window(60.0, 0.5), now).severity,
            PaceSeverity::RunningOut
        );
    }

    #[test]
    fn projection_uses_reference_signal_and_low_usage_guards() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let ready = project(&window(1.0, 0.015), now);
        assert_eq!(ready.severity, PaceSeverity::Healthy);
        assert!((ready.projected_used_percent.unwrap() - 66.666).abs() < 0.01);
        assert_eq!(
            project(&window(1.0, 0.009), now).severity,
            PaceSeverity::Untracked
        );
        assert_eq!(
            project(&window(4.0, 0.02), now).severity,
            PaceSeverity::Untracked
        );
    }

    #[test]
    fn projection_preserves_subsecond_elapsed_precision() {
        let now = Utc.timestamp_millis_opt(1_800_000_000_500).unwrap();
        let mut value = window(1.0, 0.015);
        value.resets_at = Some(now + Duration::milliseconds(9_849_500));
        let projection = project(&value, now);
        assert_eq!(projection.severity, PaceSeverity::Healthy);
        assert!((projection.projected_used_percent.unwrap() - 66.445).abs() < 0.01);
    }

    #[test]
    fn exact_limit_and_zero_spare_have_no_run_out_time() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        for used in [50.0, 49.8] {
            let projection = project(&window(used, 0.5), now);
            assert_eq!(projection.severity, PaceSeverity::RunningOut);
            assert_eq!(projection.run_out_at, None);
        }
    }

    #[test]
    fn zero_usage_and_display_precision_match_the_visible_row() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        for used in [-0.1, 0.0] {
            let projection = project(&window(used, 0.5), now);
            assert_eq!(projection.severity, PaceSeverity::Untracked);
            assert_eq!(projection.projected_used_percent, None);
            assert_eq!(projection.even_pace_percent, None);
            assert_eq!(projection.run_out_at, None);
        }
        assert_ne!(
            project(&window(99.5, 0.5), now).severity,
            PaceSeverity::Spent
        );
        assert_eq!(
            project(&window(99.51, 0.5), now).severity,
            PaceSeverity::Spent
        );

        let mut dollars = window(99.0, 0.5);
        dollars.format = crate::models::QuotaFormat::Dollars;
        dollars.used_value = Some(9.996);
        dollars.limit_value = Some(10.0);
        assert_eq!(project(&dollars, now).severity, PaceSeverity::Spent);
    }

    #[test]
    fn unused_quota_ignores_paid_short_estimated_expired_and_missing_limits() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let mut weekly = window(10.0, 0.95);
        weekly.period_seconds = 7 * 86_400;
        weekly.resets_at = Some(now + Duration::hours(2));
        for invalid in [
            QuotaWindow {
                estimated: true,
                ..weekly.clone()
            },
            QuotaWindow {
                period_seconds: 86_400,
                ..weekly.clone()
            },
            QuotaWindow {
                period_seconds: 18_000,
                ..weekly.clone()
            },
            QuotaWindow {
                format: crate::models::QuotaFormat::Dollars,
                ..weekly.clone()
            },
            QuotaWindow {
                used_percent: 50.0,
                ..weekly.clone()
            },
            QuotaWindow {
                used_percent: 49.8,
                ..weekly.clone()
            },
            QuotaWindow {
                resets_at: None,
                ..weekly.clone()
            },
            QuotaWindow {
                resets_at: Some(now),
                ..weekly.clone()
            },
        ] {
            let mut state = NotificationState {
                reminder_primed: true,
                ..Default::default()
            };
            assert!(!state.remind_if_due(&invalid, now, now));
        }
        let mut state = NotificationState::default();
        assert!(!state.remind_if_due(&weekly, now, now));
        assert!(!state.remind_if_due(&weekly, now, now));
        assert!(!NotificationPreferences::default().unused_quota);
    }

    #[test]
    fn unused_quota_needs_a_new_reading_and_fires_once_until_reset() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let mut weekly = window(10.0, 0.8);
        weekly.period_seconds = 7 * 86_400;
        let reset = now + Duration::hours(25);
        weekly.resets_at = Some(reset);
        let mut state = NotificationState::default();
        let later = now + Duration::hours(1);
        assert!(!state.remind_if_due(&weekly, now, now));
        assert!(!state.remind_if_due(&weekly, now, later));
        assert!(state.remind_if_due(&weekly, later, later));
        assert!(!state.remind_if_due(&weekly, later, later));
        assert!(state.fired.contains(&Milestone::UnusedQuota));
    }

    #[test]
    fn notifications_prime_then_fire_once_on_worsening() {
        let toggles = NotificationPreferences {
            cutting_it_close: true,
            will_run_out: true,
            almost_out: true,
            ..Default::default()
        };
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let reset = Some(now + Duration::hours(1));
        let mut state = NotificationState::default();
        assert!(transition(
            &mut state,
            PaceSeverity::Healthy,
            50.0,
            reset,
            now,
            &toggles,
            "Weekly"
        )
        .is_empty());
        let first = transition(
            &mut state,
            PaceSeverity::Close,
            8.0,
            reset,
            now,
            &toggles,
            "Weekly",
        );
        assert_eq!(first.len(), 2);
        assert!(transition(
            &mut state,
            PaceSeverity::Close,
            8.0,
            reset,
            now,
            &toggles,
            "Weekly"
        )
        .is_empty());
    }

    #[test]
    fn sliding_reset_estimates_do_not_repeat_low_quota_or_pace_alerts() {
        let toggles = NotificationPreferences {
            almost_out: true,
            will_run_out: true,
            ..Default::default()
        };
        let reset = Utc.timestamp_opt(1_800_010_000, 0).unwrap();
        let mut state = NotificationState::default();
        let mut observe = |severity, left, end| {
            transition(
                &mut state,
                severity,
                left,
                end,
                reset - Duration::hours(2),
                &toggles,
                "Session",
            )
        };
        assert!(observe(PaceSeverity::Healthy, 40.0, None).is_empty());
        assert_eq!(observe(PaceSeverity::RunningOut, 9.0, None).len(), 2);
        assert!(observe(PaceSeverity::RunningOut, 9.0, Some(reset)).is_empty());
        for minutes in [1, 4, 7] {
            assert!(observe(
                PaceSeverity::RunningOut,
                8.0,
                Some(reset + Duration::minutes(minutes))
            )
            .is_empty());
        }
    }

    #[test]
    fn a_later_reset_window_rearms_notifications() {
        let toggles = NotificationPreferences {
            cutting_it_close: true,
            will_run_out: true,
            almost_out: false,
            ..Default::default()
        };
        let reset = Utc.timestamp_opt(1_800_010_000, 0).unwrap();
        let mut state = NotificationState::default();
        transition(
            &mut state,
            PaceSeverity::Healthy,
            50.0,
            Some(reset),
            reset - Duration::hours(1),
            &toggles,
            "Weekly",
        );
        assert_eq!(
            transition(
                &mut state,
                PaceSeverity::Close,
                8.0,
                Some(reset),
                reset - Duration::hours(1),
                &toggles,
                "Weekly"
            )
            .len(),
            1
        );
        assert!(transition(
            &mut state,
            PaceSeverity::Close,
            8.0,
            Some(reset),
            reset - Duration::hours(1),
            &toggles,
            "Weekly"
        )
        .is_empty());
        let next_reset = reset + Duration::hours(1);
        assert_eq!(
            transition(
                &mut state,
                PaceSeverity::Close,
                8.0,
                Some(next_reset),
                reset,
                &toggles,
                "Weekly"
            )
            .len(),
            1
        );
    }

    #[test]
    fn disabled_worsening_is_not_consumed_from_an_untracked_baseline() {
        let now = Utc.timestamp_opt(1_800_000_000, 0).unwrap();
        let reset = Some(now + Duration::hours(1));
        let mut state = NotificationState::default();
        let disabled = NotificationPreferences::default();
        transition(
            &mut state,
            PaceSeverity::Untracked,
            50.0,
            reset,
            now,
            &disabled,
            "Weekly",
        );
        assert!(transition(
            &mut state,
            PaceSeverity::Close,
            20.0,
            reset,
            now,
            &disabled,
            "Weekly",
        )
        .is_empty());
        assert_eq!(state.previous, None);

        let enabled = NotificationPreferences {
            cutting_it_close: true,
            ..NotificationPreferences::default()
        };
        assert_eq!(
            transition(
                &mut state,
                PaceSeverity::Close,
                20.0,
                reset,
                now,
                &enabled,
                "Weekly",
            )
            .len(),
            1
        );
    }

    #[test]
    fn expired_readings_and_late_delivery_failures_do_not_change_the_new_period() {
        let toggles = NotificationPreferences {
            almost_out: true,
            ..Default::default()
        };
        let reset = Utc.timestamp_opt(1_800_010_000, 0).unwrap();
        let before = reset - Duration::minutes(5);
        let mut state = NotificationState::default();
        let check = |state: &mut NotificationState, left, end, now| {
            transition(
                state,
                PaceSeverity::Healthy,
                left,
                Some(end),
                now,
                &toggles,
                "Weekly",
            )
        };
        assert!(check(&mut state, 20.0, reset, before).is_empty());
        let old = check(&mut state, 7.0, reset, before);
        assert_eq!(old.len(), 1);
        assert!(check(&mut state, 30.0, reset, reset).is_empty());
        let next = reset + Duration::days(7);
        let current = check(&mut state, 7.0, next, reset);
        assert_eq!(current.len(), 1);
        let evaluator = NotificationEvaluator::default();
        evaluator
            .states
            .lock()
            .unwrap()
            .insert(String::new(), state);
        evaluator.rollback(&old);
        {
            let mut states = evaluator.states.lock().unwrap();
            assert!(check(states.get_mut("").unwrap(), 7.0, next, reset).is_empty());
        }
        evaluator.rollback(&current);
        let mut states = evaluator.states.lock().unwrap();
        assert_eq!(
            check(states.get_mut("").unwrap(), 7.0, next, reset).len(),
            1
        );
    }

    #[test]
    fn failed_delivery_rolls_back_the_consumed_transition() {
        let evaluator = NotificationEvaluator::default();
        evaluator.states.lock().unwrap().insert(
            "codex.weekly".into(),
            NotificationState {
                fired: [Milestone::WillRunOut].into_iter().collect(),
                previous: Some(PaceSeverity::RunningOut),
                was_low: true,
                primed: true,
                ..NotificationState::default()
            },
        );
        evaluator.rollback(&[
            PaceAlert {
                milestone: Milestone::WillRunOut,
                provider: "Codex".into(),
                metric: "Weekly".into(),
                metric_id: "codex.weekly".into(),
                identity: None,
                period: 0,
                previous_severity: Some(PaceSeverity::Healthy),
                previous_was_low: false,
            },
            PaceAlert {
                milestone: Milestone::AlmostOut,
                provider: "Codex".into(),
                metric: "Weekly".into(),
                metric_id: "codex.weekly".into(),
                identity: None,
                period: 0,
                previous_severity: Some(PaceSeverity::Healthy),
                previous_was_low: false,
            },
        ]);

        let states = evaluator.states.lock().unwrap();
        let state = states.get("codex.weekly").unwrap();
        assert!(state.fired.is_empty());
        assert_eq!(state.previous, Some(PaceSeverity::Healthy));
        assert!(!state.was_low);
    }

    fn custom_window() -> (ProviderRegistry, AppSettings, ProviderSnapshot) {
        let registry = ProviderRegistry::from_definitions(vec![ProviderDefinition {
            id: "custom".into(),
            display_name: "Custom Provider".into(),
            short_name: "C".into(),
            fallback_enabled: true,
            local_usage_source_note: None,
            links: vec![],
            metrics: vec![MetricDefinition::new(
                "custom.rolling",
                "Rolling",
                MetricSource::Quota {
                    source_id: "bucket".into(),
                    session_window: true,
                },
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                Some("R"),
                None,
            )],
        }])
        .unwrap();
        let settings = AppSettings {
            providers: vec![ProviderLayout {
                id: "custom".into(),
                enabled: true,
                detected: true,
                expanded: false,
                metrics: vec![MetricLayout {
                    id: "custom.rolling".into(),
                    enabled: true,
                    section: MetricSection::AlwaysVisible,
                    pinned: true,
                }],
            }],
            ..AppSettings::default()
        };
        let snapshot = ProviderSnapshot {
            provider_id: "custom".into(),
            plan: None,
            quotas: vec![QuotaWindow {
                id: "bucket".into(),
                label: "Rolling".into(),
                used_percent: 25.0,
                resets_at: None,
                period_seconds: 18_000,
                format: crate::models::QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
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
        (registry, settings, snapshot)
    }

    #[test]
    fn custom_critical_threshold_only_alerts_on_a_new_crossing() {
        let (registry, mut settings, mut snapshot) = custom_window();
        settings.notifications.almost_out = true;
        let evaluator = NotificationEvaluator::default();
        let mut observe = |used, critical: Option<u8>| {
            snapshot.quotas[0].used_percent = used;
            settings.quota_thresholds = critical.map(|critical| crate::models::QuotaThresholds {
                warning: 30,
                critical,
            });
            evaluator.evaluate(
                &snapshot,
                Some("user"),
                true,
                &settings,
                &registry,
                Utc::now(),
            )
        };
        assert!(observe(70.0, None).is_empty());
        assert!(observe(90.0, None).is_empty());
        assert!(observe(90.0, Some(20)).is_empty());
        assert!(observe(74.0, Some(20)).is_empty());
        let alerts = observe(79.8, Some(20));
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].milestone, Milestone::AlmostOut);
        assert!(alerts[0].milestone.body(Some(20)).contains("20%"));
        assert!(observe(95.0, Some(20)).is_empty());
    }

    #[test]
    fn unused_quota_retries_only_the_failed_account_and_period() {
        let (registry, mut settings, mut snapshot) = custom_window();
        settings.notifications.unused_quota = true;
        let evaluator = NotificationEvaluator::default();
        let start = snapshot.refreshed_at;
        let mut observe = |login: &str, hour, live| {
            let now = start + Duration::hours(hour);
            snapshot.refreshed_at = now;
            snapshot.quotas[0].period_seconds = 7 * 86_400;
            snapshot.quotas[0].resets_at = Some(start + Duration::hours(26));
            evaluator.evaluate(&snapshot, Some(login), live, &settings, &registry, now)
        };
        assert!(observe("home", 0, true).is_empty());
        assert!(observe("home", 2, false).is_empty());
        let alerts = observe("home", 3, true);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].milestone, Milestone::UnusedQuota);
        assert!(observe("home", 4, true).is_empty());
        evaluator.rollback(&alerts);
        assert_eq!(observe("home", 5, true).len(), 1);
        assert!(observe("work", 6, true).is_empty());
        evaluator.rollback(&alerts);
        assert!(observe("work", 7, true).is_empty());
    }

    #[test]
    fn evaluator_resolves_metric_identity_from_registry_metadata() {
        let (registry, settings, snapshot) = custom_window();
        let evaluator = NotificationEvaluator::default();

        assert!(evaluator
            .evaluate(&snapshot, None, true, &settings, &registry, Utc::now())
            .is_empty());
        let states = evaluator.states.lock().unwrap();
        assert!(states.contains_key("custom.rolling"));
        assert!(!states.contains_key("custom.bucket"));
    }

    #[test]
    fn evaluator_preserves_quota_state_missing_from_a_successful_snapshot() {
        let quota_metric = |id: &str, source_id: &str, label: &str| {
            MetricDefinition::new(
                id,
                label,
                MetricSource::Quota {
                    source_id: source_id.into(),
                    session_window: false,
                },
                true,
                true,
                MetricSection::AlwaysVisible,
                false,
                Some(label),
                None,
            )
        };
        let registry = ProviderRegistry::from_definitions(vec![ProviderDefinition {
            id: "switching".into(),
            display_name: "Switching".into(),
            short_name: "Sw".into(),
            fallback_enabled: true,
            local_usage_source_note: None,
            links: vec![],
            metrics: vec![
                quota_metric("switching.session", "session", "S"),
                quota_metric("switching.weekly", "weekly", "W"),
            ],
        }])
        .unwrap();
        let settings = AppSettings {
            providers: vec![ProviderLayout {
                id: "switching".into(),
                enabled: true,
                detected: true,
                expanded: false,
                metrics: vec![
                    MetricLayout {
                        id: "switching.session".into(),
                        enabled: true,
                        section: MetricSection::AlwaysVisible,
                        pinned: false,
                    },
                    MetricLayout {
                        id: "switching.weekly".into(),
                        enabled: true,
                        section: MetricSection::AlwaysVisible,
                        pinned: false,
                    },
                ],
            }],
            notifications: NotificationPreferences {
                will_run_out: true,
                ..NotificationPreferences::default()
            },
            ..AppSettings::default()
        };
        let now = Utc::now();
        let resets_at = now + Duration::hours(4);
        let snapshot = |source_id: &str, label: &str, used_percent: f64| ProviderSnapshot {
            provider_id: "switching".into(),
            plan: None,
            quotas: vec![QuotaWindow {
                id: source_id.into(),
                label: label.into(),
                used_percent,
                resets_at: Some(resets_at),
                period_seconds: 18_000,
                format: crate::models::QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            }],
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: now,
        };
        let evaluator = NotificationEvaluator::default();

        evaluator.evaluate(
            &snapshot("session", "Session", 10.0),
            Some("personal"),
            true,
            &settings,
            &registry,
            now,
        );
        assert!(evaluator
            .states
            .lock()
            .unwrap()
            .contains_key("switching.session"));

        evaluator.evaluate(
            &snapshot("weekly", "Weekly", 20.0),
            Some("personal"),
            true,
            &settings,
            &registry,
            now,
        );
        let states = evaluator.states.lock().unwrap();
        assert!(states.contains_key("switching.session"));
        assert!(states.contains_key("switching.weekly"));
        drop(states);

        let alerts = evaluator.evaluate(
            &snapshot("session", "Session", 80.0),
            Some("personal"),
            true,
            &settings,
            &registry,
            now,
        );
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].milestone, Milestone::WillRunOut);

        // The other account's first reading must prime its own alert state.
        let work = |used| {
            evaluator.evaluate(
                &snapshot("weekly", "Weekly", used),
                Some("work"),
                true,
                &settings,
                &registry,
                now,
            )
        };
        assert!(work(90.0).is_empty());
        assert!(work(10.0).is_empty());
        let alerts = work(90.0);
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].identity.as_deref(), Some("work"));
        let mut late = alerts[0].clone();
        late.identity = Some("personal".into());
        evaluator.rollback(&[late]);
        assert!(work(90.0).is_empty());
    }

    #[test]
    fn pruning_drops_disabled_and_removed_metric_state() {
        let evaluator = NotificationEvaluator::default();
        let mut settings = AppSettings {
            providers: vec![ProviderLayout {
                id: "codex".into(),
                enabled: true,
                detected: true,
                expanded: false,
                metrics: vec![MetricLayout {
                    id: "codex.weekly".into(),
                    enabled: true,
                    section: MetricSection::AlwaysVisible,
                    pinned: false,
                }],
            }],
            ..AppSettings::default()
        };
        evaluator.states.lock().unwrap().extend([
            ("codex.weekly".into(), NotificationState::default()),
            ("codex.session".into(), NotificationState::default()),
        ]);

        evaluator.prune(&settings);
        assert_eq!(
            evaluator
                .states
                .lock()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            vec!["codex.weekly"]
        );

        settings.providers[0].enabled = false;
        evaluator.prune(&settings);
        assert!(evaluator.states.lock().unwrap().is_empty());
    }
}
