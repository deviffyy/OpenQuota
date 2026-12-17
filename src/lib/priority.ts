import type { ProviderCatalogIndex } from './metrics';
import { projectPace } from './pacing';
import { defaultThresholds, thresholdTone } from './quotaThresholds';
import type { AppSettings, QuotaWindow, UsageViewState } from './types';

interface Account {
  providerId: string;
  name: string;
}

export interface PriorityEntry extends Account {
  id: string;
  label: string;
  quota: QuotaWindow | null;
  runOutAt: number | null;
  reset: number;
}

const day = 86_400_000;

function currentReset(quota: QuotaWindow, now: number) {
  if (!quota.resetsAt) return Infinity;
  const reset = Date.parse(quota.resetsAt);
  return reset > now ? reset : null;
}

export function priorityView(
  settings: AppSettings,
  view: UsageViewState,
  catalog: ProviderCatalogIndex,
  now: number,
) {
  const low: PriorityEntry[] = [];
  const depleted: PriorityEntry[] = [];
  const upcoming: PriorityEntry[] = [];
  const unavailable: (Account & { waiting: boolean })[] = [];
  const limits = settings.quotaThresholds ?? defaultThresholds;
  let checked = 0;

  for (const provider of settings.providers) {
    const providerId = provider.id;
    const state = view.providers[providerId];
    if (!provider.enabled || !catalog.provider(providerId) || state?.covered) continue;
    const metrics = provider.metrics.flatMap((layout) => {
      const metric = layout.enabled && catalog.metric(layout.id);
      return metric &&
        (metric.source.kind === 'quota' || metric.source.kind === 'quotaOrValue' || metric.balance)
        ? [metric]
        : [];
    });
    if (!metrics.length) continue;
    const { name } = catalog.accountTitle(providerId, view, settings.providerNames);
    const account = { providerId, name };
    const snapshot = state?.snapshot;
    if (
      !snapshot ||
      snapshot.providerId !== providerId ||
      state.error ||
      state.errorKind ||
      state.stale ||
      state.source !== 'live'
    ) {
      unavailable.push({ ...account, waiting: !!state?.refreshing });
      continue;
    }

    const observed = Date.parse(snapshot.refreshedAt);
    const reported = new Set<string>();
    for (const { id, label, source } of metrics) {
      if (source.kind !== 'quota' && source.kind !== 'quotaOrValue') continue;
      const quota = snapshot.quotas.find((item) => item.id === source.sourceId);
      if (!quota || quota.estimated || !Number.isFinite(quota.usedPercent) || quota.usedPercent < 0)
        continue;
      if (
        quota.format !== 'percent' &&
        !(quota.limitValue !== null && quota.limitValue > 0 && quota.usedValue !== null)
      )
        continue;
      const reset = currentReset(quota, now);
      if (reset === null) continue;
      checked++;
      reported.add(quota.id);
      const pace = projectPace(quota, now);
      const entry = { ...account, id, label, quota, reset, runOutAt: pace.runOutAt };
      if (pace.severity === 'spent') depleted.push(entry);
      else if (
        thresholdTone(quota.usedPercent, limits) !== 'normal' ||
        pace.severity === 'runningOut'
      )
        low.push(entry);
      else if (
        quota.format !== 'dollars' &&
        quota.periodSeconds > day / 1000 &&
        Math.round(100 - quota.usedPercent) > 50 &&
        observed <= now &&
        reset - observed <= day
      )
        upcoming.push(entry);
    }

    for (const { id, label, source, balance } of metrics) {
      if (!balance || source.kind !== 'value' || (balance.quotaId && reported.has(balance.quotaId)))
        continue;
      const metric = snapshot.valueMetrics.find((value) => value.id === source.sourceId);
      const values = metric?.values.filter((value) => !value.estimated);
      if (!values?.length) continue;
      checked++;
      if (values.every((value) => value.number === 0))
        depleted.push({ ...account, id, label, quota: null, reset: Infinity, runOutAt: null });
    }
  }
  low.sort(
    (a, b) =>
      (a.runOutAt ?? Infinity) - (b.runOutAt ?? Infinity) ||
      (b.quota?.usedPercent ?? 0) - (a.quota?.usedPercent ?? 0),
  );
  depleted.sort((a, b) => a.reset - b.reset);
  upcoming.sort((a, b) => a.reset - b.reset);
  return { low, depleted, upcoming, unavailable, checked };
}
