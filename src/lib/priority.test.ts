import { describe, expect, it } from 'vitest';
import { liveState, settingsState, providerCatalog } from '../test/appFixtures';
import { ProviderCatalogIndex } from './metrics';
import { priorityView } from './priority';

const now = Date.parse('2026-10-09T11:00:00Z');
const hour = 3600000;
const at = (hours: number) => new Date(now + hours * hour).toISOString();

function setup() {
  const settings = structuredClone(settingsState.settings);
  const view = structuredClone(liveState);
  const catalog = structuredClone(providerCatalog);
  const state = view.providers.codex;
  const snapshot = state.snapshot!;
  snapshot.refreshedAt = at(0);
  const [session, weekly] = snapshot.quotas;
  session.resetsAt = at(1);
  weekly.resetsAt = at(24);
  return {
    settings,
    view,
    state,
    snapshot,
    catalog,
    session,
    weekly,
    read: () =>
      priorityView(
        settings,
        view,
        new ProviderCatalogIndex(catalog, settings.hideAccountNames),
        now,
      ),
  };
}

describe('priority view', () => {
  it('sorts projected outages first and gives each limit only one reason', () => {
    const { session, weekly, read } = setup();
    session.usedPercent = 88;
    weekly.usedPercent = 98;
    expect(read().low.map((row) => row.id)).toEqual(['codex.session', 'codex.weekly']);
    session.usedPercent = 100;
    weekly.usedPercent = 20;
    expect(read().low).toHaveLength(0);
    expect(read().depleted[0].id).toBe('codex.session');
    expect(read().upcoming[0].id).toBe('codex.weekly');
  });

  it('applies thresholds and includes fast burn with quota left', () => {
    const { session, settings, read } = setup();
    session.usedPercent = 69.6;
    expect(read().low).toHaveLength(0);
    settings.quotaThresholds = { warning: 30, critical: 15 };
    expect(read().low[0].id).toBe('codex.session');
    session.usedPercent = 40;
    session.resetsAt = at(4);
    expect(read().low[0].runOutAt).toBe(now + 1.5 * hour);
  });

  it('respects disabled, covered and stale sources including expired and estimated limits', () => {
    const { settings, state, session, weekly, read } = setup();
    session.usedPercent = 100;
    weekly.usedPercent = 10;
    for (const flag of [
      { estimated: true },
      { resetsAt: at(25) },
      { periodSeconds: 86400 },
      { usedPercent: 49.7 },
    ]) {
      const old = { ...weekly };
      Object.assign(weekly, flag);
      expect(read().upcoming).toHaveLength(0);
      Object.assign(weekly, old);
    }
    session.resetsAt = at(0);
    expect(read().depleted).toHaveLength(0);
    settings.providers[0].metrics.find((m) => m.id === 'codex.weekly')!.enabled = false;
    expect(read().upcoming).toHaveLength(0);
    session.resetsAt = at(1);
    state.stale = true;
    expect(read().depleted).toHaveLength(0);
    expect(read().unavailable).toHaveLength(1);
    state.covered = true;
    expect(read().unavailable).toHaveLength(0);
  });

  it('distinguishes missing or failed readings from an all-clear and never exposes raw errors', () => {
    const { state, read } = setup();
    state.source = 'cache';
    expect(read().checked).toBe(0);
    state.source = 'live';
    state.error = 'private account details';
    expect(JSON.stringify(read())).not.toContain('private account details');
    expect(read().unavailable).toHaveLength(1);
    state.snapshot = null;
    state.error = null;
    state.refreshing = true;
    expect(read().unavailable[0].waiting).toBe(true);
  });

  it('requires a fresh measurement during the final day before suggesting unused quota', () => {
    const { weekly, snapshot, read } = setup();
    weekly.usedPercent = 10;
    snapshot.refreshedAt = at(-1);
    expect(read().upcoming).toHaveLength(0);
    snapshot.refreshedAt = at(1);
    expect(read().upcoming).toHaveLength(0);
    snapshot.refreshedAt = at(0);
    expect(read().upcoming).toHaveLength(1);
  });

  it('lists an empty balance only once when it has a matching quota meter', () => {
    const { catalog, snapshot, settings, read, session } = setup();
    catalog.providers
      .find((p) => p.id === 'codex')!
      .metrics.find((m) => m.id === 'codex.credits')!.balance = { quotaId: session.id };
    session.usedPercent = 100;
    for (const value of snapshot.valueMetrics.find((m) => m.id === 'credits')!.values)
      value.number = 0;
    expect(read().depleted.map((row) => row.id)).toEqual(['codex.session']);
    settings.providers[0].metrics.find((m) => m.id === 'codex.session')!.enabled = false;
    expect(read().depleted.map((row) => row.id)).toEqual(['codex.credits']);
    settings.providers[0].enabled = false;
    expect(read().checked).toBe(0);
  });

  it('only treats confirmed empty balances as depleted, never counters or daily spending', () => {
    const { snapshot, read } = setup();
    for (const metric of snapshot.valueMetrics) for (const value of metric.values) value.number = 0;
    expect(read().depleted.map((row) => row.id)).toEqual(['codex.credits']);
    const credits = snapshot.valueMetrics.find((v) => v.id === 'credits')!;
    credits.values[1].number = 1;
    expect(read().depleted).toHaveLength(0);
    credits.values.pop();
    expect(read().depleted).toHaveLength(0);
  });

  it('keeps individual limits and private titles even for combined accounts', () => {
    const { state, settings, view, catalog, session, read } = setup();
    session.usedPercent = 97;
    state.accountLabel = 'one@example.invalid';
    const id = 'codex@1234abcd';
    const extra = structuredClone(catalog.providers.find((p) => p.id === 'codex')!);
    extra.displayName = 'Codex 2';
    const layout = structuredClone(settings.providers[0]);
    for (const item of [extra, layout]) {
      item.id = id;
      for (const metric of item.metrics) metric.id = metric.id.replace('codex.', id + '.');
    }
    catalog.providers.push(extra);
    settings.providers.push(layout);
    settings.combinedAccounts = ['codex'];
    settings.providerNames[id] = 'private name';
    settings.hideAccountNames = true;
    const work = structuredClone(state);
    work.snapshot!.providerId = id;
    work.snapshot!.quotas[0].usedPercent = 100;
    view.providers[id] = work;
    const board = read();
    expect(board.low[0].name).toBe('Codex');
    expect(board.depleted[0].name).toBe('Codex 2');
    expect(JSON.stringify(board)).not.toMatch(/private name|example.invalid/);
  });
});
