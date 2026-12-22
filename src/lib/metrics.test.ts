import { describe, expect, it } from 'vitest';
import { codexState, providerCatalog, settingsState } from '../test/appFixtures';
import { ProviderCatalogIndex, usageSourceNote } from './metrics';

describe('provider catalog index', () => {
  it('keeps families together while moving only the active slots', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);
    const [a, paused, c, b] = ['codex', 'other', 'claude', 'codex@1234abcd'].map((id) => ({
      ...settingsState.settings.providers[0],
      id,
    }));
    const all = [a, paused, c, b];
    const active = [a, c, b];
    expect(catalog.orderProviders(all, active)).toEqual([a, paused, b, c]);
    expect(catalog.orderProviders(all, active, b.id, c.id)).toEqual([c, paused, a, b]);
    expect(catalog.orderProviders(all, active, b.id, a.id)).toEqual([b, paused, a, c]);
    expect(catalog.orderProviders(all, [c, b], a.id, c.id)).toEqual([a, paused, b, c]);
    expect(all).toEqual([a, paused, c, b]);
  });

  it('uses reported limits in saved order instead of empty placeholders on a single account', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);
    const provider = structuredClone(settingsState.settings.providers[0]);
    provider.metrics = provider.metrics.filter((m) => m.id !== 'codex.trend');
    const before = structuredClone(provider);
    const snapshot = structuredClone(codexState.snapshot!);
    snapshot.quotas = ['sparkWeekly', 'spark'].map((id) => ({ ...snapshot.quotas[0], id }));
    snapshot.valueMetrics = [];

    const { alwaysMetrics, demandMetrics } = catalog.accountMetrics(provider, snapshot);
    expect(alwaysMetrics.map((m) => m.id)).toEqual(['codex.spark', 'codex.sparkWeekly']);
    expect(demandMetrics.map((m) => m.id)).toEqual([
      'codex.today',
      'codex.yesterday',
      'codex.last30',
    ]);
    expect(provider).toEqual(before);

    provider.metrics.find((m) => m.id === 'codex.spark')!.enabled = false;
    expect(catalog.accountMetrics(provider, snapshot).alwaysMetrics.map((m) => m.id)).toEqual([
      'codex.sparkWeekly',
    ]);
  });

  it('respects a deliberately collapsed layout and leaves a visible trend in place', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);
    const provider = structuredClone(settingsState.settings.providers[0]);
    provider.metrics = provider.metrics.filter((m) =>
      ['codex.trend', 'codex.credits'].includes(m.id),
    );
    const snapshot = { ...codexState.snapshot!, quotas: [] };
    const [trend, credits] = provider.metrics;
    expect(catalog.accountMetrics(provider, snapshot)).toEqual({
      alwaysMetrics: [trend],
      demandMetrics: [credits],
    });
    trend.enabled = false;
    expect(catalog.accountMetrics(provider, snapshot)).toEqual({
      alwaysMetrics: [],
      demandMetrics: [credits],
    });
  });

  describe('account titles', () => {
    const id = 'codex@1234abcd';
    const email = 'work@example.invalid';
    const main = providerCatalog.providers.find((p) => p.id === 'codex')!;
    const catalog = new ProviderCatalogIndex({
      providers: [
        main,
        {
          ...main,
          id,
          displayName: 'Codex Account',
          metrics: main.metrics.map((metric) => ({
            ...metric,
            id: metric.id.replace('codex.', `${id}.`),
          })),
        },
      ],
      profileProviderIds: [id],
      apiKeyProviderIds: [],
    });
    const work = { ...codexState, accountLabel: email };

    it.each(['browser', 'key', 'folder'])(
      'shares only active local history for a %s profile',
      (kind) => {
        const index = new ProviderCatalogIndex({
          providers: catalog.providers,
          profileProviderIds: [id],
          browserProfileIds: kind === 'browser' ? [id] : [],
          keyProfileIds: kind === 'key' ? [id] : [],
        });
        const settings = structuredClone(settingsState.settings);
        const owner = settings.providers.find((p) => p.id === 'codex')!;
        const extra = {
          ...owner,
          id,
          metrics: owner.metrics.map((m) => ({ ...m, id: m.id.replace('codex.', id + '.') })),
        };
        settings.providers.push(extra);
        owner.enabled = false;
        const trend = () =>
          index.customizableMetrics(extra, settings).filter((m) => index.isSharedMetric(m.id));
        expect(trend()).toHaveLength(kind === 'folder' ? 4 : 0);
        owner.enabled = true;
        expect(trend()).toEqual(owner.metrics.filter((m) => index.isSharedMetric(m.id)));
        owner.enabled = false;
        extra.enabled = false;
        expect(trend()).toHaveLength(0);
      },
    );

    it('uses non-identifying aliases for account titles and exports when names are hidden', () => {
      const hidden = new ProviderCatalogIndex(
        {
          providers: [main, { ...main, id, displayName: 'Internal workspace', metrics: [] }],
          profileProviderIds: [id],
          accountAliases: { [id]: 'Codex Account 1' },
        },
        true,
      );
      const names = { [id]: 'Client name', codex: 'My name' };
      const view = { providers: { [id]: work, codex: work } };
      expect(hidden.accountTitle(id, view, names, true).name).toBe('Account 1');
      expect(hidden.accountTitle('codex', view, names, true).name).toBe('Default');
      expect(hidden.displayName(id, names)).toBe('Codex Account 1');
      expect(hidden.displayName('codex', names)).toBe('Codex');
    });

    it('keeps group and account order without modifying the stored layout', () => {
      const items = [id, 'claude', 'codex'].map((id) => ({ id }));
      expect(catalog.groupAccounts(items)).toEqual([
        ['codex', [items[0], items[2]]],
        ['claude', [items[1]]],
      ]);
      expect(catalog.accountTitle(id, { providers: { [id]: work } }, {}, true).name).toBe(email);
    });

    it('keeps placeholders for a single login or a waiting profile and accepts both forms of extra usage', () => {
      const index = new ProviderCatalogIndex(providerCatalog);
      const waiting = {
        ...codexState.snapshot!,
        providerId: 'claude',
        quotas: [],
        valueMetrics: [],
      };
      const weekly = { ...waiting, quotas: [{ ...codexState.snapshot!.quotas[0], id: 'weekly' }] };
      expect(index.showsAccountMetric('claude.session', waiting, true)).toBe(true);
      expect(index.showsAccountMetric('claude.session', weekly)).toBe(true);
      expect(index.showsAccountMetric('claude.session', weekly, true)).toBe(false);
      expect(index.showsAccountMetric('claude.extra', weekly, true)).toBe(false);
      expect(
        index.showsAccountMetric(
          'claude.extra',
          {
            ...weekly,
            quotas: [{ ...weekly.quotas[0], id: 'extra' }],
          },
          true,
        ),
      ).toBe(true);
      expect(
        index.showsAccountMetric(
          'claude.extra',
          {
            ...weekly,
            valueMetrics: [{ ...codexState.snapshot!.valueMetrics[0], id: 'extra' }],
          },
          true,
        ),
      ).toBe(true);
    });

    it('hides missing credits for Codex accounts but keeps a measured zero', () => {
      const snapshot = { ...work.snapshot!, providerId: id, valueMetrics: [] };
      expect(catalog.showsAccountMetric(`${id}.credits`, snapshot)).toBe(false);
      expect(
        catalog.showsAccountMetric(`${id}.credits`, {
          ...snapshot,
          valueMetrics: [
            {
              id: 'credits',
              label: 'Extra Usage',
              values: [{ number: 0, kind: 'dollars', label: null, estimated: true }],
              expiriesAt: [],
            },
          ],
        }),
      ).toBe(true);
    });

    it('keeps detected emails out of exports, totals and single-account titles', () => {
      const view = { providers: { codex: codexState, [id]: work } };
      expect(catalog.accountTitle(id, view).name).toBe('Codex · work@example.invalid');
      expect(catalog.accountTitle(id, view, { [id]: 'Team' }).name).toBe('Team');
      expect(catalog.accountTitle(id, { providers: {} }).name).toBe('Codex Account');
      expect(catalog.displayName(id)).toBe('Codex Account');
      expect(catalog.displayName('codex@shared', { codex: 'Personal' })).toBe('Codex');
      const single = new ProviderCatalogIndex(providerCatalog);
      expect(single.accountTitle('codex', { providers: { codex: work } }).name).toBe('Codex');
    });

    it('keeps account numbers consistent with private labels when equal plans load in a different order', () => {
      const other = 'codex@9876abcd';
      const accountAliases: Record<string, string> = {
        [id]: 'Codex Account 1',
        [other]: 'Codex Account 2',
      };
      const view = { providers: { codex: work, [other]: work, [id]: work } };
      for (const ids of [
        [other, id],
        [id, other],
      ]) {
        const definitions = {
          providers: [
            main,
            ...ids.map((key) => ({
              ...main,
              id: key,
              displayName: accountAliases[key],
              metrics: [],
            })),
          ],
          profileProviderIds: ids,
          accountAliases,
        };
        const open = new ProviderCatalogIndex(definitions);
        const hidden = new ProviderCatalogIndex(definitions, true);
        expect(open.accountTitle('codex', view, {}, true).name).toBe('Default · ' + email);
        expect(open.accountTitle(id, view).name).toBe('Codex Account 1 · ' + email);
        expect(open.accountTitle(other, view, {}, true).name).toBe('Account 2 · ' + email);
        expect(hidden.accountTitle(other, view, {}, true).name).toBe('Account 2');
        expect(open.accountTitle(id, view, { [id]: 'Team' }, true).name).toBe('Team');
      }
    });

    it('distinguishes workspaces sharing an email without displaying a plan twice', () => {
      const personal = { ...work, accountLabel: 'Work@example.invalid' };
      const business = { ...work, snapshot: { ...work.snapshot!, plan: 'Business' } };
      const view = { providers: { codex: personal, [id]: business } };
      expect(catalog.accountTitle(id, view)).toEqual({
        name: 'Codex Business · work@example.invalid',
        plan: null,
      });
      expect(catalog.accountTitle('codex', view).name).toBe('Codex Plus · Work@example.invalid');
      expect(catalog.accountTitle(id, view, { [id]: 'Work' })).toEqual({
        name: 'Work',
        plan: 'Business',
      });
      expect(
        catalog.accountTitle(id, {
          providers: { codex: { ...personal, covered: true }, [id]: business },
        }).name,
      ).toBe('Codex · work@example.invalid');
      const samePlan = { providers: { codex: personal, [id]: work } };
      expect(catalog.accountTitle(id, samePlan).name).toBe(
        'Codex Account 2 · work@example.invalid',
      );
    });
  });

  it('indexes provider identity and metric metadata from bootstrap data', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);

    expect(catalog.displayName('codex')).toBe('Codex');
    expect(catalog.displayName('codex', { codex: '  Work Account  ' })).toBe('Work Account');
    expect(catalog.metric('claude.session')).toMatchObject({
      label: 'Session',
      source: { kind: 'quota', sourceId: 'session', sessionWindow: true },
    });
    expect(catalog.supportsSpend('claude')).toBe(true);
    expect(catalog.supportsSpend('antigravity')).toBe(false);
    expect(catalog.supportsApiKeyConfiguration('openrouter')).toBe(true);
    expect(catalog.supportsApiKeyConfiguration('codex')).toBe(false);
    expect(catalog.metric('openrouter.balance')).toMatchObject({
      label: 'Balance',
      source: { kind: 'value', sourceId: 'balance' },
    });
    expect(catalog.localUsageSourceNote('codex')).toBe('From your Codex logs (estimated)');
    expect(catalog.provider('codex')?.links).toEqual([
      { label: 'Status', url: 'https://status.openai.com/' },
      { label: 'Dashboard', url: 'https://chatgpt.com/codex/settings/usage' },
    ]);
  });

  it('uses safe unknown-provider fallbacks without borrowing another provider identity', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);

    expect(catalog.displayName('future-provider')).toBe('future-provider');
    expect(catalog.metric('future-provider.session')).toBeUndefined();
    expect(catalog.localUsageSourceNote('future-provider')).toBe(
      'From your future-provider usage history',
    );
  });

  it('prefers the snapshot usage source when an additional local source contributed', () => {
    const catalog = new ProviderCatalogIndex(providerCatalog);
    const snapshot = structuredClone(codexState.snapshot!);
    snapshot.usage.last30Days!.modelBreakdown = {
      models: [],
      sourceNote: 'From your Codex logs and pi (estimated)',
    };

    expect(usageSourceNote(catalog, snapshot)).toBe('From your Codex logs and pi (estimated)');
    snapshot.usage.last30Days!.modelBreakdown = null;
    snapshot.usage.today!.modelBreakdown = null;
    snapshot.usage.yesterday!.modelBreakdown = null;
    expect(usageSourceNote(catalog, snapshot)).toBe('From your Codex logs (estimated)');
  });

  it('rejects duplicate provider and metric ids at the frontend boundary', () => {
    const provider = structuredClone(providerCatalog.providers[1]);
    expect(
      () => new ProviderCatalogIndex({ providers: [provider, structuredClone(provider)] }),
    ).toThrow('Duplicate provider definition: codex');

    const duplicateMetric = structuredClone(provider);
    duplicateMetric.metrics.push(structuredClone(duplicateMetric.metrics[0]));
    expect(() => new ProviderCatalogIndex({ providers: [duplicateMetric] })).toThrow(
      'Duplicate metric definition: codex.session',
    );
  });
});
