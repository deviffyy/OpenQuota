import type { ProviderCatalogIndex } from './metrics';
import type {
  AppSettings,
  MetricLayout,
  ProviderSnapshot,
  ProviderViewState,
  QuotaWindow,
  ValueMetric,
} from './types';

export function withCombinedAccounts(settings: AppSettings, family: string, checked: boolean) {
  const others = (settings.combinedAccounts ?? []).filter((id) => id !== family);
  return { ...settings, combinedAccounts: checked ? [...others, family] : others };
}

export interface AccountReading {
  state?: ProviderViewState;
  snapshot: ProviderSnapshot;
  alwaysMetrics: MetricLayout[];
  demandMetrics: MetricLayout[];
}

// Keep existing rows in place. Walk backwards so a new row can be inserted
// before the next shared limit, even when several consecutive rows are new.
export function mergeLimitOrder(existing: string[], incoming: string[]) {
  const order = [...existing];
  let before = order.length;
  for (let i = incoming.length - 1; i >= 0; i--) {
    const id = incoming[i];
    const index = order.indexOf(id);
    if (index < 0) order.splice(before, 0, id);
    else before = index;
  }
  return order;
}

export function moveCombinedLimit(
  order: string[],
  visible: string[],
  source: string,
  target: string,
) {
  const from = visible.indexOf(source);
  const to = visible.indexOf(target);
  if (from < 0 || to < 0 || from === to) return order;
  const moved = [...visible];
  moved.splice(from, 1);
  moved.splice(to, 0, source);
  let index = 0;
  // A hidden or temporarily missing limit keeps its place when it returns.
  return order.map((id) => (visible.includes(id) ? moved[index++] : id));
}

type Member<T> = { providerId: string; data: T };
type Group = { always: boolean } & (
  | { kind: 'quota'; members: Member<QuotaWindow>[] }
  | { kind: 'value'; members: Member<ValueMetric>[] }
);

export function combinedPlan(accounts: AccountReading[]) {
  const plans = new Set(accounts.map((a) => a.snapshot.plan).filter(Boolean));
  return plans.size > 1 ? 'Multiple plans' : ([...plans][0] ?? null);
}

function resetTime(iso: string | null) {
  const time = iso ? Date.parse(iso) : NaN;
  return Number.isFinite(time) ? time : Infinity;
}

function usable(q: QuotaWindow, now: number) {
  if (resetTime(q.resetsAt) <= now) return false;
  if (q.format === 'percent') return Number.isFinite(q.usedPercent);
  return (
    q.limitValue !== null &&
    Number.isFinite(q.limitValue) &&
    q.limitValue > 0 &&
    Number.isFinite(q.usedValue)
  );
}

// A percentage is an equal share. A measured allowance contributes its own
// capacity. Overage counts as spend but cannot consume another account's balance.
function combineQuotas(windows: QuotaWindow[]): QuotaWindow {
  const first = windows[0];
  const percent = first.format === 'percent';
  let used = 0,
    consumed = 0,
    limit = 0;
  let resetsAt: string | null = null;
  for (const q of windows) {
    const cap = percent ? 100 : q.limitValue!;
    const amount = Math.max(0, percent ? q.usedPercent : q.usedValue!);
    used += amount;
    consumed += Math.min(cap, amount);
    limit += cap;
    if (resetTime(q.resetsAt) < resetTime(resetsAt)) resetsAt = q.resetsAt;
  }
  return {
    ...first,
    usedPercent: (consumed / limit) * 100,
    usedValue: percent ? null : used,
    limitValue: percent ? null : limit,
    resetsAt,
    estimated: windows.some((q) => q.estimated),
    sourceNote: windows.find((q) => q.estimated)?.sourceNote,
  };
}

function combineValues(metrics: ValueMetric[]): ValueMetric {
  const values: ValueMetric['values'] = [];
  for (const metric of metrics) {
    for (const value of metric.values) {
      const same = values.find(
        (v) => v.kind === value.kind && v.label === value.label && v.currency === value.currency,
      );
      if (same) {
        same.number += value.number;
        same.estimated ||= value.estimated;
      } else values.push({ ...value });
    }
  }
  return {
    ...metrics[0],
    values,
    expiriesAt: metrics.flatMap((m) => m.expiriesAt).sort((a, b) => resetTime(a) - resetTime(b)),
  };
}

export function combinedLimits(
  accounts: AccountReading[],
  catalog: ProviderCatalogIndex,
  now: number,
  saved: string[] = [],
) {
  const groups = new Map<string, Group>();
  const fallbackKeys = new Set<string>();
  let order: string[] = [];
  for (const { snapshot, alwaysMetrics, demandMetrics } of accounts) {
    const reported: string[] = [];
    for (const layout of [...alwaysMetrics, ...demandMetrics]) {
      const source = catalog.metric(layout.id)?.source;
      if (!source || !('sourceId' in source) || source.kind === 'status') continue;
      const always = layout.section === 'alwaysVisible';
      const fallback = !always && alwaysMetrics.includes(layout);
      const quota =
        source.kind !== 'value' && snapshot.quotas.find((q) => q.id === source.sourceId);
      if (quota) {
        if (!usable(quota, now)) continue;
        reported.push(quota.id);
        // Never pool different periods, currencies or count units.
        const key = JSON.stringify([quota.id, quota.format, quota.unit, quota.periodSeconds]);
        if (fallback) fallbackKeys.add(key);
        const group = groups.get(key);
        const member = { providerId: snapshot.providerId, data: quota };
        if (group?.kind === 'quota') {
          group.always ||= always;
          group.members.push(member);
        } else groups.set(key, { kind: 'quota', always, members: [member] });
      } else if (source.kind !== 'quota') {
        const metric = snapshot.valueMetrics.find((m) => m.id === source.sourceId);
        if (!metric?.values.length) continue;
        reported.push(metric.id);
        const key = 'value:' + metric.id;
        if (fallback) fallbackKeys.add(key);
        const group = groups.get(key);
        const member = { providerId: snapshot.providerId, data: metric };
        if (group?.kind === 'value') {
          group.always ||= always;
          group.members.push(member);
        } else groups.set(key, { kind: 'value', always, members: [member] });
      }
    }
    order = mergeLimitOrder(order, reported);
  }
  const rows = [...groups].map(([key, group]) => {
    const common = { key, count: group.members.length };
    return group.kind === 'quota'
      ? { ...common, ...group, data: combineQuotas(group.members.map((m) => m.data)) }
      : { ...common, ...group, data: combineValues(group.members.map((m) => m.data)) };
  });
  // Only use the individual cards' fallbacks when the entire summary lacks a primary limit.
  if (!rows.some((row) => row.always)) {
    for (const row of rows) row.always = fallbackKeys.has(row.key);
  }
  return { rows, order: mergeLimitOrder(saved, order) };
}
