import type { QuotaThresholds } from './types';

export const defaultThresholds: QuotaThresholds = { warning: 20, critical: 10 };

export function thresholdTone(usedPercent: number, limits: QuotaThresholds) {
  const left = Math.round(100 - usedPercent);
  if (left <= limits.critical) return 'critical';
  if (left <= limits.warning) return 'warning';
  return 'normal';
}
