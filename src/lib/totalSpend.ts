import type { AppSettings, UsageHistory, UsagePeriod } from './types';

export interface SpendProvider {
  id: string;
  usage: UsageHistory;
}

export interface SpendSlice {
  id: string;
  value: number;
  period: UsagePeriod;
}

export interface SpendProjection {
  slices: SpendSlice[];
  centerValue: number | null;
  costEstimated: boolean;
  estimateComplete: boolean;
}

export function selectedPeriod(
  history: UsageHistory,
  selection: AppSettings['totalSpendPeriod'],
): UsagePeriod | null {
  if (selection === 'today') return history.today;
  if (selection === 'yesterday') return history.yesterday;
  if (selection === 'last30Days') return history.last30Days;
  if (history.lastYear) return history.lastYear;
  return periodFromDaily(history.daily);
}

function periodFromDaily(daily: UsageHistory['daily']): UsagePeriod | null {
  if (daily.length === 0) return null;
  const cutoff = new Date();
  cutoff.setHours(23, 59, 59, 999);
  cutoff.setDate(cutoff.getDate() - 365);
  const cutoffKey = `${cutoff.getFullYear()}-${String(cutoff.getMonth() + 1).padStart(2, '0')}-${String(cutoff.getDate()).padStart(2, '0')}`;
  const relevant = daily.filter((day) => day.date >= cutoffKey);
  if (relevant.length === 0) return null;
  let tokens = 0;
  let cost = 0;
  let hasCost = false;
  let costEstimated = false;
  let estimateComplete = true;
  for (const day of relevant) {
    tokens += day.tokens;
    if (day.estimatedCostUsd !== null) {
      cost += day.estimatedCostUsd;
      hasCost = true;
      costEstimated = true;
    }
    if (!day.estimateComplete) estimateComplete = false;
  }
  if (tokens === 0 && !hasCost) return null;
  return {
    tokens,
    estimatedCostUsd: hasCost ? cost : null,
    costEstimated,
    estimateComplete,
    modelBreakdown: null,
    unknownModels: [],
  };
}

function valueFor(period: UsagePeriod, metric: AppSettings['totalSpendMetric']): number | null {
  if (metric === 'tokens') return period.tokens > 0 ? period.tokens : null;
  if (period.estimatedCostUsd === null || period.estimatedCostUsd <= 0) return null;
  if (metric === 'costPerMillion') {
    return period.tokens > 0 ? (period.estimatedCostUsd / period.tokens) * 1_000_000 : null;
  }
  return period.estimatedCostUsd;
}

export function projectSpend(
  providers: SpendProvider[],
  periodSelection: AppSettings['totalSpendPeriod'],
  metric: AppSettings['totalSpendMetric'],
): SpendProjection {
  const slices = providers
    .flatMap((provider) => {
      const period = selectedPeriod(provider.usage, periodSelection);
      if (!period) return [];
      const value = valueFor(period, metric);
      return value === null ? [] : [{ id: provider.id, value, period }];
    })
    .sort((left, right) => right.value - left.value || left.id.localeCompare(right.id));

  if (slices.length === 0) {
    return { slices, centerValue: null, costEstimated: false, estimateComplete: true };
  }

  const centerValue =
    metric === 'costPerMillion'
      ? (() => {
          const totalCost = slices.reduce(
            (sum, slice) => sum + (slice.period.estimatedCostUsd ?? 0),
            0,
          );
          const totalTokens = slices.reduce((sum, slice) => sum + slice.period.tokens, 0);
          return totalTokens > 0 ? (totalCost / totalTokens) * 1_000_000 : null;
        })()
      : slices.reduce((sum, slice) => sum + slice.value, 0);

  return {
    slices,
    centerValue,
    costEstimated: metric !== 'tokens' && slices.some((slice) => slice.period.costEstimated),
    estimateComplete: slices.every((slice) => slice.period.estimateComplete),
  };
}

export function emptySpendMessage(metric: AppSettings['totalSpendMetric']) {
  if (metric === 'tokens') return 'No token data for this period';
  if (metric === 'costPerMillion') return 'No cost-per-token data for this period';
  return 'No cost data for this period';
}
