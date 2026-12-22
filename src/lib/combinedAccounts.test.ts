import { describe, expect, it } from 'vitest';
import { codexState, providerCatalogIndex } from '../test/appFixtures';
import {
  combinedLimits,
  combinedPlan,
  mergeLimitOrder,
  moveCombinedLimit,
  type AccountReading,
} from './combinedAccounts';
import type { QuotaWindow } from './types';

const now = Date.parse('2026-08-10T09:00:00Z');
const limits = (...accounts: AccountReading[]) =>
  combinedLimits(accounts, providerCatalogIndex, now).rows;

function account(changes: Partial<QuotaWindow> = {}, id = 'codex.session'): AccountReading {
  const snapshot = structuredClone(codexState.snapshot!);
  snapshot.quotas = [{ ...snapshot.quotas[0], ...changes }];
  return {
    snapshot,
    alwaysMetrics: [{ id, enabled: true, pinned: false, section: 'alwaysVisible' }],
    demandMetrics: [],
  };
}

describe('combined account limits', () => {
  it('keeps manually collapsed rows separate from another account’s fallback limits', () => {
    const sparse = account();
    sparse.alwaysMetrics[0].section = 'onDemand';
    const collapsed = account();
    collapsed.alwaysMetrics = [];
    collapsed.demandMetrics = [
      { id: 'codex.credits', enabled: true, pinned: false, section: 'onDemand' },
    ];
    expect(limits(sparse, collapsed)).toMatchObject([
      { always: true, data: { id: 'session' } },
      { always: false, data: { id: 'credits' } },
    ]);
  });

  it('slots newly reported limits before their next shared row without reordering saved limits', () => {
    const saved = ['weekly', 'absent', 'session'];
    expect(mergeLimitOrder(saved, ['session', 'credits', 'extra', 'weekly', 'last'])).toEqual([
      'credits',
      'extra',
      'weekly',
      'absent',
      'session',
      'last',
    ]);
    expect(saved).toEqual(['weekly', 'absent', 'session']);
    expect(mergeLimitOrder([], ['session', 'weekly', 'weekly'])).toEqual(['session', 'weekly']);
  });

  it('reorders visible limits without moving absent ones', () => {
    const order = ['session', 'credits', 'weekly'];
    expect(moveCombinedLimit(order, ['session', 'weekly'], 'weekly', 'session')).toEqual([
      'weekly',
      'credits',
      'session',
    ]);
    expect(moveCombinedLimit(order, ['session'], 'session', 'weekly')).toBe(order);
  });

  it('weights percentage windows equally and uses the next reported reset, regardless of order', () => {
    const first = account({ usedPercent: 130 });
    const second = account({ usedPercent: 20, resetsAt: '2026-08-10T10:00:00Z', estimated: true });
    second.snapshot.plan = 'Business';
    expect(combinedPlan([first, second])).toBe('Multiple plans');
    expect(limits(first, second)).toMatchObject([
      { count: 2, data: { usedPercent: 60, resetsAt: '2026-08-10T10:00:00Z', estimated: true } },
    ]);
    const reversed = limits(second, first)[0];
    expect(reversed.data).toEqual(limits(first, second)[0].data);
    expect(reversed.members.map((m) => m.data)).toEqual([
      second.snapshot.quotas[0],
      first.snapshot.quotas[0],
    ]);
    expect(first.snapshot.quotas[0].usedPercent).toBe(130);
  });

  it('skips invalid, expired and absent readings without averaging in zero', () => {
    const missing = account();
    missing.snapshot.quotas = [];
    const expired = account({ resetsAt: '2026-08-10T08:00:00Z' });
    expect(limits(missing, expired, account({ usedPercent: NaN }))).toEqual([]);
    expect(limits(missing, expired, account({ resetsAt: null }))).toMatchObject([
      { count: 1, data: { usedPercent: 32, resetsAt: null } },
    ]);
  });

  it('does not offset one overdrawn account against another or assign an uncapped spend a limit', () => {
    const extra = (usedValue: number, limitValue: number | null) =>
      account(
        { id: 'extra', format: 'dollars', usedValue, limitValue, periodSeconds: 0, resetsAt: null },
        'claude.extra',
      );
    const uncapped = extra(3, null);
    uncapped.snapshot.quotas = [];
    uncapped.snapshot.valueMetrics = [
      {
        id: 'extra',
        label: 'Extra Usage',
        values: [{ kind: 'dollars', number: 3, label: 'spent', estimated: false }],
        expiriesAt: [],
      },
    ];
    expect(limits(extra(13, 10), extra(15, 90), extra(20, 0), uncapped)).toMatchObject([
      { kind: 'quota', count: 2, data: { usedValue: 28, limitValue: 100, usedPercent: 25 } },
      { kind: 'value', count: 1, data: { values: [{ number: 3 }] } },
    ]);
    const euro = extra(4, 20);
    euro.snapshot.quotas[0].unit = 'EUR';
    const yen = structuredClone(uncapped);
    yen.snapshot.valueMetrics[0].values[0].currency = 'JPY';
    expect(limits(extra(13, 10), euro, uncapped, yen)).toMatchObject([
      { kind: 'quota', count: 1, data: { limitValue: 10 } },
      { kind: 'quota', count: 1, data: { limitValue: 20, unit: 'EUR' } },
      { kind: 'value', data: { values: [{ number: 3 }, { number: 3, currency: 'JPY' }] } },
    ]);
  });

  it('keeps units, source IDs and durations separate and respects hidden rows', () => {
    const counted = account({ format: 'count', unit: 'requests', usedValue: 15, limitValue: 80 });
    const other = account({ format: 'count', unit: 'tokens', usedValue: 35, limitValue: 80 });
    const hidden = account();
    hidden.alwaysMetrics = [];
    expect(
      limits(account(), account({ periodSeconds: 604800 }), counted, other, hidden),
    ).toHaveLength(4);
  });

  it('pools each credit denomination once, preserves expiry order and ignores local spend', () => {
    const a = account(),
      b = account();
    for (const item of [a, b]) {
      item.alwaysMetrics = [];
      item.demandMetrics = ['credits', 'rateLimitResets', 'today', 'trend'].map((name) => ({
        id: 'codex.' + name,
        enabled: true,
        pinned: false,
        section: 'onDemand',
      }));
    }
    const before = structuredClone(a);
    expect(limits(a, b)).toMatchObject([
      {
        always: false,
        count: 2,
        data: {
          values: [
            { number: 65.68, kind: 'dollars' },
            { number: 1642, kind: 'count' },
          ],
        },
      },
      {
        always: false,
        count: 2,
        data: {
          values: [{ number: 4 }],
          expiriesAt: [
            '2099-01-02T00:00:00Z',
            '2099-01-02T00:00:00Z',
            '2099-01-03T00:00:00Z',
            '2099-01-03T00:00:00Z',
          ],
        },
      },
    ]);
    expect(a).toEqual(before);
  });
});
