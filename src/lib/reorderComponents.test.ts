import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { providerCatalog, providerCatalogIndex } from '../test/appFixtures';
import CustomizeProviderDetail from './CustomizeProviderDetail.svelte';
import CustomizeProviderList from './CustomizeProviderList.svelte';
import { ProviderCatalogIndex } from './metrics';
import type { AppSettings } from './types';

afterEach(cleanup);

const settings: AppSettings = {
  schemaVersion: 7,
  providerNames: {},
  knownProviderIds: ['codex', 'claude', 'antigravity'],
  showTotalSpend: false,
  hideAccountNames: false,
  theme: 'system',
  density: 'default',
  reduceAnimations: false,
  windowMode: 'popup',
  menuBarStyle: 'text',
  usageDisplay: 'left',
  resetDisplay: 'countdown',
  timeFormat: 'system',
  alwaysShowPacing: false,
  launchAtLogin: false,
  autoCheckUpdates: true,
  dismissedUpdateVersion: null,
  lastUpdateCheckAt: null,
  globalShortcut: null,
  logLevel: 'info',
  notifications: { almostOut: false, cuttingItClose: false, willRunOut: false },
  totalSpendMetric: 'cost',
  totalSpendPeriod: 'today',
  detectionNoticeDismissed: true,
  providers: [
    {
      id: 'codex',
      enabled: true,
      detected: true,
      expanded: true,
      metrics: [
        { id: 'codex.session', enabled: true, section: 'alwaysVisible', pinned: true },
        { id: 'codex.weekly', enabled: true, section: 'alwaysVisible', pinned: true },
        { id: 'codex.today', enabled: true, section: 'onDemand', pinned: false },
      ],
    },
    {
      id: 'antigravity',
      enabled: false,
      detected: true,
      expanded: false,
      metrics: [],
    },
    {
      id: 'claude',
      enabled: true,
      detected: true,
      expanded: false,
      metrics: [],
    },
  ],
};

function rect(top: number): DOMRect {
  return { top, right: 280, bottom: top + 40, left: 0, width: 280, height: 40 } as DOMRect;
}

async function drag(
  source: HTMLElement,
  handle: HTMLElement,
  target: HTMLElement,
  pointerType: 'mouse' | 'touch' = 'mouse',
) {
  source.getBoundingClientRect = () => rect(0);
  target.getBoundingClientRect = () => rect(40);
  await fireEvent.pointerDown(handle, {
    pointerId: 1,
    pointerType,
    button: 0,
    clientX: 20,
    clientY: 20,
  });
  await fireEvent.pointerMove(window, {
    pointerId: 1,
    pointerType,
    clientX: 20,
    clientY: 52,
  });
  await fireEvent.pointerUp(window, {
    pointerId: 1,
    pointerType,
    clientX: 20,
    clientY: 52,
  });
}

describe('pointer reorder integrations', () => {
  it('renames an observed Claude card from its dedicated Name section', async () => {
    const onChange = vi.fn();
    render(CustomizeProviderDetail, {
      settings,
      providerId: 'claude',
      catalog: providerCatalogIndex,
      renamableProviderIds: ['claude'],
      onChange,
      onNameChange: onChange,
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: false,
    });

    const input = screen.getByRole('textbox', { name: 'Name for Claude' });
    expect(input).toHaveAttribute('placeholder', 'Claude');
    await fireEvent.input(input, { target: { value: 'Personal' } });
    await fireEvent.blur(input);

    expect((onChange.mock.calls[0][0] as AppSettings).providerNames).toEqual({
      claude: 'Personal',
    });
  });

  it('cancels a card-name draft with Escape', async () => {
    const onNameChange = vi.fn();
    render(CustomizeProviderDetail, {
      settings: { ...settings, providerNames: { claude: 'Work' } },
      providerId: 'claude',
      catalog: providerCatalogIndex,
      renamableProviderIds: ['claude'],
      onChange: vi.fn(),
      onNameChange,
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: false,
    });

    const input = screen.getByRole('textbox', { name: 'Name for Claude' });
    await fireEvent.input(input, { target: { value: 'Discard me' } });
    await fireEvent.keyDown(input, { key: 'Escape' });

    expect(input).toHaveValue('Work');
    expect(onNameChange).not.toHaveBeenCalled();
  });

  it('keeps dashboard visibility and menu bar stars independent', async () => {
    const onChange = vi.fn();
    const independent = structuredClone(settings);
    const metrics = independent.providers.find((provider) => provider.id === 'codex')!.metrics;
    metrics.find((metric) => metric.id === 'codex.weekly')!.pinned = false;
    const today = metrics.find((metric) => metric.id === 'codex.today')!;
    today.enabled = false;

    const { rerender } = render(CustomizeProviderDetail, {
      settings: independent,
      providerId: 'codex',
      catalog: providerCatalogIndex,
      renamableProviderIds: [],
      onChange,
      onNameChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: false,
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Pin Today' }));
    const starred = onChange.mock.calls.at(-1)![0] as AppSettings;
    const starredToday = starred.providers
      .find((provider) => provider.id === 'codex')!
      .metrics.find((metric) => metric.id === 'codex.today')!;
    expect(starredToday).toMatchObject({ enabled: false, pinned: true });
    expect(screen.getByRole('status')).toHaveTextContent('Starred for menu bar');

    onChange.mockClear();
    await rerender({ settings: starred });
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Show Session' }));
    const hidden = onChange.mock.calls.at(-1)![0] as AppSettings;
    const hiddenSession = hidden.providers
      .find((provider) => provider.id === 'codex')!
      .metrics.find((metric) => metric.id === 'codex.session')!;
    expect(hiddenSession).toMatchObject({ enabled: false, pinned: true });
  });

  it('shakes the denied star control while preserving the two-star cap', async () => {
    const onChange = vi.fn();
    render(CustomizeProviderDetail, {
      settings,
      providerId: 'codex',
      catalog: providerCatalogIndex,
      renamableProviderIds: [],
      onChange,
      onNameChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: false,
    });

    const button = screen.getByRole('button', { name: 'Pin Today' });
    const animate = vi.fn();
    Object.defineProperty(button, 'animate', { configurable: true, value: animate });
    await fireEvent.click(button);

    expect(onChange).not.toHaveBeenCalled();
    expect(animate).toHaveBeenCalledOnce();
    expect(screen.getByRole('status')).toHaveTextContent('Up to 2 stars per provider');
  });

  it('reorders enabled providers from the grip and keeps disabled providers at the tail', async () => {
    const onChange = vi.fn();
    const onReorderStart = vi.fn();
    const onReorderEnd = vi.fn();
    render(CustomizeProviderList, {
      settings,
      viewState: { providers: {} },
      catalog: providerCatalogIndex,
      onOpen: vi.fn(),
      onChange,
      onReorderStart,
      onReorderEnd,
      onSettings: vi.fn(),
      reducedMotion: false,
    });

    const rows = screen.getAllByRole('listitem');
    const codex = rows.find((row) => row.textContent?.includes('Codex'))!;
    const claude = rows.find((row) => row.textContent?.includes('Claude'))!;
    await drag(codex, codex.querySelector('[data-reorder-handle]')!, claude);

    expect(onReorderStart).toHaveBeenCalledOnce();
    expect(onReorderEnd).toHaveBeenCalledWith(true, false);
    expect(
      onChange.mock.calls[0][0].providers.map((provider: { id: string }) => provider.id),
    ).toEqual(['claude', 'codex', 'antigravity']);
  });

  it('reorders only the visible enabled rows in Accounts', async () => {
    const onChange = vi.fn();
    const [codex, paused, claude] = settings.providers;
    const outside = { ...claude, id: 'openrouter', detected: false };
    render(CustomizeProviderList, {
      settings: { ...settings, providers: [codex, paused, outside, claude] },
      accounts: ['codex', 'claude', 'antigravity'],
      viewState: { providers: {} },
      catalog: providerCatalogIndex,
      onOpen: vi.fn(),
      onChange,
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      onSettings: vi.fn(),
      reducedMotion: true,
    });
    const grip = screen.getByRole('button', { name: 'Move Codex' });
    expect(screen.queryByRole('button', { name: 'Move OpenRouter' })).not.toBeInTheDocument();
    await fireEvent.keyDown(grip, { key: 'ArrowDown', altKey: true });
    expect(onChange.mock.calls[0][0].providers).toEqual([claude, paused, outside, codex]);
  });

  it('offers the same provider reorder through Alt+Arrow keyboard controls', async () => {
    const onChange = vi.fn();
    const onReorderStart = vi.fn();
    const onReorderEnd = vi.fn();
    render(CustomizeProviderList, {
      settings,
      viewState: { providers: {} },
      catalog: providerCatalogIndex,
      onOpen: vi.fn(),
      onChange,
      onReorderStart,
      onReorderEnd,
      onSettings: vi.fn(),
      reducedMotion: false,
    });

    const handle = screen.getByRole('button', { name: 'Move Codex' });
    handle.focus();
    await fireEvent.keyDown(handle, { key: 'ArrowDown', altKey: true });

    expect(onReorderStart).toHaveBeenCalledOnce();
    expect(onReorderEnd).toHaveBeenCalledWith(true);
    expect(
      onChange.mock.calls[0][0].providers.map((provider: { id: string }) => provider.id),
    ).toEqual(['claude', 'codex', 'antigravity']);
  });

  it('edits shared history from a profile without changing its account metrics', async () => {
    const id = 'codex@1234abcd';
    const base = settings.providers[0];
    const profile = {
      ...base,
      id,
      metrics: [{ ...base.metrics[0], id: `${id}.session` }],
    };
    const definition = providerCatalog.providers.find((provider) => provider.id === base.id)!;
    const catalog = new ProviderCatalogIndex({
      ...providerCatalog,
      providers: [
        definition,
        { ...definition, id, metrics: [{ ...definition.metrics[0], id: profile.metrics[0].id }] },
      ],
      profileProviderIds: [id],
      browserProfileIds: [id],
    });
    const onChange = vi.fn();
    render(CustomizeProviderDetail, {
      settings: { ...settings, providers: [base, profile] },
      providerId: id,
      catalog,
      renamableProviderIds: [],
      onChange,
      onNameChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: true,
    });
    await fireEvent.change(screen.getByRole('checkbox', { name: 'Show Today' }), {
      target: { checked: false },
    });
    const hidden: AppSettings = onChange.mock.calls[0][0];
    expect(hidden.providers[0].metrics.find((m) => m.id === 'codex.today')?.enabled).toBe(false);
    expect(hidden.providers[1]).toEqual(profile);

    await fireEvent.keyDown(screen.getByRole('button', { name: 'Move Today' }), {
      key: 'ArrowUp',
      altKey: true,
    });
    const moved: AppSettings = onChange.mock.calls[1][0];
    expect(moved.providers[0].metrics.find((m) => m.id === 'codex.today')?.section).toBe(
      'alwaysVisible',
    );
    expect(moved.providers[1]).toEqual(profile);
  });

  it('moves a metric across Customize sections through the same pointer engine', async () => {
    const onChange = vi.fn();
    render(CustomizeProviderDetail, {
      settings,
      providerId: 'codex',
      catalog: providerCatalogIndex,
      renamableProviderIds: [],
      onChange,
      onNameChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      reducedMotion: false,
    });

    const weekly = screen.getByText('Weekly').closest('.customize-metric-row') as HTMLElement;
    const today = screen.getByText('Today').closest('.customize-metric-row') as HTMLElement;
    await drag(weekly, weekly.querySelector('[data-reorder-handle]')!, today, 'touch');

    const changed = onChange.mock.calls[0][0] as AppSettings;
    const metrics = changed.providers.find((provider) => provider.id === 'codex')!.metrics;
    expect(metrics.find((metric) => metric.id === 'codex.weekly')?.section).toBe('onDemand');
    expect(metrics.map((metric) => metric.id)).toEqual([
      'codex.session',
      'codex.today',
      'codex.weekly',
    ]);
  });
});
