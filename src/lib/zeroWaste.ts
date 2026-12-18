import type { QuotaWindow } from './types';

export type ZeroWasteStatus = 'spent' | 'startNow' | 'scheduled' | 'unknown';

export interface ZeroWasteProjection {
  quota: QuotaWindow;
  remainingPercent: number;
  startBy: number | null;
  hoursNeeded: number | null;
  status: ZeroWasteStatus;
}

function clamp(value: number, min: number, max: number) {
  return Math.min(max, Math.max(min, value));
}

/**
 * Zero-Waste Calculator: finds the latest moment to start using the remaining quota in a window
 * so that the whole allowance is consumed before it resets.
 *
 * Burn rate uses the actual consumption pace observed in the current window (used % over elapsed
 * time). A fresh window with no usage falls back to an even pace across the window.
 */
export function projectZeroWaste(window: QuotaWindow, now: number): ZeroWasteProjection {
  const used = clamp(window.usedPercent, 0, 100);
  const remainingPercent = Math.max(0, 100 - used);
  if (remainingPercent <= 0.01) {
    return { quota: window, remainingPercent: 0, startBy: now, hoursNeeded: 0, status: 'spent' };
  }
  const reset = window.resetsAt ? new Date(window.resetsAt).getTime() : Number.NaN;
  if (!Number.isFinite(reset) || reset <= now || window.periodSeconds <= 0) {
    return { quota: window, remainingPercent, startBy: null, hoursNeeded: null, status: 'unknown' };
  }
  const periodMs = window.periodSeconds * 1000;
  const start = reset - periodMs;
  const elapsed = Math.max(0, now - start);
  const periodHours = periodMs / 3_600_000;
  const elapsedHours = elapsed / 3_600_000;
  const burnRatePercentPerHour =
    used > 0 && elapsedHours > 0 ? used / elapsedHours : 100 / periodHours;
  if (!Number.isFinite(burnRatePercentPerHour) || burnRatePercentPerHour <= 0) {
    return { quota: window, remainingPercent, startBy: null, hoursNeeded: null, status: 'unknown' };
  }
  const hoursNeeded = remainingPercent / burnRatePercentPerHour;
  const startBy = reset - hoursNeeded * 3_600_000;
  return {
    quota: window,
    remainingPercent,
    startBy,
    hoursNeeded,
    status: startBy <= now ? 'startNow' : 'scheduled',
  };
}

export interface SubscriptionDeadline {
  endsAt: number;
  daysLeft: number;
  tone: 'neutral' | 'positive' | 'warning' | 'danger';
}

export function subscriptionDeadline(
  value: string | undefined,
  now: number,
): SubscriptionDeadline | null {
  if (!value) return null;
  const trimmed = value.trim();
  if (!trimmed) return null;
  const parsed = /^\d{4}-\d{2}-\d{2}$/.test(trimmed)
    ? new Date(`${trimmed}T23:59:59`).getTime()
    : new Date(trimmed).getTime();
  if (!Number.isFinite(parsed)) return null;
  const daysLeft = Math.floor((parsed - now) / 86_400_000);
  return {
    endsAt: parsed,
    daysLeft,
    tone:
      daysLeft < 0 ? 'danger' : daysLeft <= 3 ? 'warning' : daysLeft <= 14 ? 'neutral' : 'positive',
  };
}
