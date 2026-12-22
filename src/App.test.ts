import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import * as shareCard from './lib/shareCard';
import type { PanelHeightMode } from './lib/backend';
import type {
  AppSettings,
  ProviderCatalog,
  ProviderViewState,
  SettingsViewState,
  UsageViewState,
} from './lib/types';
import {
  antigravityState,
  claudeState,
  codexState,
  liveState,
  providerCatalog,
  settingsState,
} from './test/appFixtures';

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  currentMonitor: vi.fn(),
  startDragging: vi.fn(),
  startResizeDragging: vi.fn(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: mocks.listen }));
vi.mock('@tauri-apps/api/window', () => ({
  currentMonitor: mocks.currentMonitor,
  getCurrentWindow: () => ({
    scaleFactor: () => Promise.resolve(1),
    innerSize: () => Promise.resolve({ width: 320, height: 600 }),
    startDragging: mocks.startDragging,
    startResizeDragging: mocks.startResizeDragging,
  }),
}));

type InvokeArgs = {
  kind?: string;
  open?: boolean;
  token?: string;
  settings?: SettingsViewState['settings'];
  key?: string;
  providerId?: string;
  linkIndex?: number;
  height?: number;
};
type InvokeImplementation = (command: string, args?: InvokeArgs) => unknown;

function mockInvoke(
  implementation: InvokeImplementation,
  catalog: ProviderCatalog = providerCatalog,
) {
  mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
    if (command === 'get_bootstrap_state') {
      return Promise.all([
        implementation('get_usage_state', args),
        implementation('get_app_settings', args),
      ]).then(([usage, settings]) => ({ usage, settings, catalog }));
    }
    return implementation(command, args);
  });
}

describe('OpenQuota dashboard', () => {
  beforeEach(() => {
    mocks.currentMonitor.mockResolvedValue({
      scaleFactor: 1,
      workArea: { size: { width: 1280, height: 700 } },
    });
    mocks.listen.mockReset().mockResolvedValue(vi.fn());
    mocks.startDragging.mockReset().mockResolvedValue(undefined);
    mocks.startResizeDragging.mockReset().mockResolvedValue(undefined);
    mocks.invoke.mockReset();
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (
        command === 'get_usage_state' ||
        command === 'refresh_usage' ||
        command === 'refresh_provider_usage'
      )
        return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      if (command === 'request_notification_permission')
        return Promise.resolve({ ...settingsState, notificationPermission: 'granted' });
      if (command === 'open_notification_settings') return Promise.resolve();
      if (command === 'open_provider_link') return Promise.resolve();
      if (command === 'reset_customization') return Promise.resolve(settingsState);
      if (command === 'reset_all_settings')
        return Promise.resolve({ ...settingsState, settingsRevision: 1 });
      if (command === 'reset_provider_customization') return Promise.resolve(settingsState);
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      if (command === 'set_panel_height_automatic') return Promise.resolve();
      if (command === 'set_panel_height_manual') return Promise.resolve();
      if (command === 'begin_panel_resize') return Promise.resolve('bottom');
      if (command === 'lock_panel_resize_axis') return Promise.resolve();
      if (command === 'get_log_path') return Promise.resolve('C:\\OpenQuota\\logs\\OpenQuota.log');
      if (command === 'open_log_folder') return Promise.resolve();
      if (command === 'dismiss_main_window') return Promise.resolve();
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.reject(new Error(`unexpected command ${command}`));
    });
  });
  afterEach(cleanup);

  it('hides saved names across the dashboard and account details without clearing the name', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const saved = structuredClone(settingsState);
    saved.settings.providerNames.codex = 'Personal';
    saved.renamableProviderIds = ['codex'];
    mockInvoke((command, args) => {
      if (command === 'get_app_settings') return Promise.resolve(saved);
      if (command === 'save_app_settings')
        return Promise.resolve({ ...saved, settings: args?.settings });
      return fallback(command, args);
    });
    render(App);
    expect(await screen.findByRole('heading', { name: 'Personal' })).toBeVisible();
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(screen.getByRole('checkbox', { name: /Hide Account Names/ }));
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(await screen.findByRole('heading', { name: 'Codex' })).toBeVisible();
    expect(screen.queryByText('Personal')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Manage Codex' }));
    expect(screen.queryByDisplayValue('Personal')).not.toBeInTheDocument();
    expect(screen.queryByRole('textbox', { name: /Name for/ })).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'OpenCode Go' }));
    expect(screen.getByLabelText('OpenCode Go API key')).toBeVisible();
    expect(screen.queryByLabelText('Account name')).not.toBeInTheDocument();
    expect(mocks.invoke).toHaveBeenCalledWith(
      'save_app_settings',
      expect.objectContaining({
        settings: expect.objectContaining({
          hideAccountNames: true,
          providerNames: { codex: 'Personal' },
        }),
      }),
    );
  });

  it('removes old keyboard announcements when account names are hidden', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const saved = structuredClone(settingsState);
    saved.settings.providerNames.codex = 'Personal';
    saved.settings.providers.push({
      id: 'claude',
      enabled: true,
      detected: true,
      expanded: false,
      metrics: [],
    });
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'save_app_settings')
        return Promise.resolve({
          ...saved,
          settings: args!.settings,
          settingsRevision: ++saved.settingsRevision,
        });
      return fallback(cmd, args);
    });
    render(App);
    await fireEvent.keyDown(await screen.findByLabelText('Move Personal'), {
      key: 'ArrowDown',
      altKey: true,
    });
    expect(await screen.findByText(/Personal moved to position/)).toHaveRole('status');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(screen.getByRole('checkbox', { name: /Hide Account Names/ }));
    expect(screen.queryByText(/Personal moved to position/)).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    await fireEvent.keyDown(await screen.findByLabelText('Move Codex'), {
      key: 'ArrowUp',
      altKey: true,
    });
    expect(await screen.findByText(/Codex moved to position 1/)).toHaveRole('status');
    expect(document.body).not.toHaveTextContent('Personal');
  });

  it('keeps a disabled account manageable and retains its pins when enabled again', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const saved = structuredClone(settingsState);
    const original = structuredClone(saved.settings.providers.find((p) => p.id === 'codex')!);
    mockInvoke((command, args) => {
      if (command === 'get_app_settings') return Promise.resolve(saved);
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: {
            codex: { ...codexState, errorKind: 'authentication', error: 'Renew this login.' },
          },
        });
      if (command === 'save_app_settings') {
        return Promise.resolve({
          ...saved,
          settings: args?.settings,
          settingsRevision: ++saved.settingsRevision,
        });
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    const open = () => fireEvent.click(screen.getByRole('button', { name: 'Manage Codex' }));
    await open();
    expect(screen.getByText('Renew this login.')).toBeVisible();
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Codex' }));
    expect(screen.queryByText('Renew this login.')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('button', { name: 'Manage Codex' })).toHaveAccessibleDescription(
      /Disabled/,
    );
    expect(screen.queryByText('Sign-in required')).not.toBeInTheDocument();
    await open();
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Enable Codex' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ providers: expect.arrayContaining([original]) }),
        }),
      ),
    );
  });

  it('chooses a provider and method before beginning a connection', async () => {
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    const codex = screen.getByRole('button', { name: 'Codex' });
    expect(codex).toHaveAccessibleDescription('ChatGPT, device code or folder');
    expect(screen.queryByRole('button', { name: 'Use device code' })).not.toBeInTheDocument();
    await fireEvent.click(codex);
    expect(screen.getByRole('button', { name: 'Sign in with ChatGPT' })).toBeVisible();
    expect(screen.queryByRole('button', { name: 'OpenCode Go' })).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('button', { name: 'OpenCode Go' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Codex' })).toHaveFocus();
    expect(mocks.invoke).not.toHaveBeenCalledWith('sign_in_codex', expect.anything());
  });

  function combinedCodexAccounts() {
    const saved = structuredClone(settingsState);
    const catalog = structuredClone(providerCatalog);
    const active = 'codex@1234abcd';
    const paused = 'codex@abcd1234';
    for (const id of [active, paused]) {
      const definition = structuredClone(catalog.providers.find((p) => p.id === 'codex')!);
      const layout = structuredClone(saved.settings.providers.find((p) => p.id === 'codex')!);
      for (const item of [definition, layout]) {
        item.id = id;
        for (const metric of item.metrics) metric.id = metric.id.replace('codex.', id + '.');
      }
      layout.enabled = id === active;
      layout.metrics[1].pinned = id === paused;
      catalog.providers.push(definition);
      saved.settings.providers.push(layout);
    }
    catalog.profileProviderIds = [active, paused];
    saved.settings.combinedAccounts = ['codex'];
    return { saved, catalog, active };
  }

  it.each([false, true])(
    'confirms a reset for just the selected live member of a combined limit (privacy %s)',
    async (hidden) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      catalog.accountAliases = { [active]: 'Codex Account 1' };
      saved.settings.hideAccountNames = hidden;
      const label = 'team@example.invalid';
      const name = hidden ? 'Account 1' : label;
      const work = structuredClone(codexState);
      work.accountLabel = label;
      work.snapshot!.providerId = active;
      const usage = { providers: { codex: { ...codexState, stale: true }, [active]: work } };
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage') return Promise.resolve(usage);
        if (cmd === 'claim_codex_reset_credit') return Promise.resolve('nothingToReset');
        return fallback(cmd, args);
      }, catalog);
      render(App);
      const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
      await fireEvent.click(summary.getByRole('button', { name: 'Show more' }));
      const title = 'Rate Limit Resets by account';
      expect(summary.getByText('4 available').closest('button')).toBeNull();
      await fireEvent.click(summary.getByRole('button', { name: title }));
      const rows = within(summary.getByRole('group', { name: title }));
      expect(rows.getAllByRole('button', { name: /2 available/ })).toHaveLength(1);
      await fireEvent.click(rows.getByRole('button', { name: name + ': 2 available' }));
      const select = () =>
        fireEvent.click(rows.getAllByRole('button', { name: /Use reset expiring/ })[0]);
      await select();
      const confirm = () => rows.getByRole('group', { name: 'Use this reset?' });
      expect(within(confirm()).getByText(name)).toBeVisible();
      if (hidden) expect(document.body.innerHTML).not.toContain(label);
      const update = mocks.listen.mock.calls.find(([event]) => event === 'usage-state')![1];
      const next = structuredClone(usage);
      const current = next.providers[active].snapshot!;
      current.refreshedAt = '2026-07-10T10:15:00Z';
      update({ payload: next });
      await waitFor(() => expect(rows.queryByText('Use this reset?')).not.toBeInTheDocument());
      expect(mocks.invoke).not.toHaveBeenCalledWith('claim_codex_reset_credit', expect.anything());
      await select();
      await fireEvent.click(within(confirm()).getByRole('button', { name: 'Use reset' }));
      expect(mocks.invoke).toHaveBeenCalledWith('claim_codex_reset_credit', {
        request: {
          providerId: active,
          refreshedAt: current.refreshedAt,
          expiresAt: current.valueMetrics[0].expiriesAt[0],
          redeemRequestId: expect.any(String),
        },
      });
    },
  );

  it.each([false, true])(
    'offers each combined account its own fix or retry and clears only the resolved issue (privacy %s)',
    async (hidden) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      catalog.browserProfileIds = [active];
      catalog.accountAliases = { [active]: 'Codex Account 1' };
      saved.settings.hideAccountNames = hidden;
      const label = 'private@example.invalid';
      const name = hidden ? 'Account 1' : label;
      const data = {
        providers: {
          codex: { ...codexState, stale: true },
          [active]: {
            ...codexState,
            snapshot: null,
            accountLabel: label,
            errorKind: 'authentication',
            error: 'Sign in for ' + label,
          },
        },
      };
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage') return Promise.resolve(data);
        if (cmd === 'refresh_provider_usage')
          return Promise.resolve({ providers: { ...data.providers, codex: codexState } });
        return fallback(cmd, args);
      }, catalog);
      render(App);
      const accounts = await screen.findByRole('button', { name: 'Show Codex accounts' });
      expect(accounts).toHaveAccessibleDescription('2 of 2 accounts need attention');
      expect(screen.queryByRole('button', { name: 'Retry Default' })).toBeNull();
      await fireEvent.click(accounts);
      const fix = await screen.findByRole('button', { name: 'Fix ' + name });
      const retry = screen.getByRole('button', { name: 'Retry Default' });
      if (hidden) expect(document.body).not.toHaveTextContent(label);
      await fireEvent.click(retry);
      await waitFor(() => expect(retry).not.toBeInTheDocument());
      expect(accounts).toHaveAccessibleDescription('1 of 2 accounts need attention');
      expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' });
      expect(fix).toBeVisible();
      await fireEvent.click(fix);
      expect(screen.getByRole('button', { name: 'Sign in again' })).toBeVisible();
      expect(screen.getByRole('button', { name: 'Use device code' })).toBeVisible();
      if (hidden) expect(document.body).not.toHaveTextContent(label);
      await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
      expect(screen.getByRole('region', { name: 'Combined Codex limits' })).toBeVisible();
      await fireEvent.click(screen.getByRole('button', { name: 'Show Codex accounts' }));
      if (hidden) {
        expect(document.body.innerHTML).not.toContain(label);
        expect(screen.getByRole('alert')).toHaveTextContent('Sign-in required');
      } else {
        expect(screen.getByRole('alert')).toHaveTextContent('Sign in for ' + label);
      }
      expect(mocks.invoke).not.toHaveBeenCalledWith('sign_in_codex', expect.anything());
    },
  );

  it.each([false, true])(
    'keeps a session above the weekly limit when only the second account reports it (saved order %s)',
    async (savedOrder) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      if (savedOrder) saved.settings.combinedLimitOrder = { codex: ['weekly'] };
      const first = structuredClone(codexState);
      first.snapshot!.quotas = first.snapshot!.quotas.filter((q) => q.id !== 'session');
      const second = structuredClone(codexState);
      second.snapshot!.providerId = active;
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({ providers: { codex: first, [active]: second } });
        return fallback(cmd, args);
      }, catalog);
      render(App);
      const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
      const buttons = summary.getAllByRole('button', { name: / by account$/ });
      expect(buttons[0]).toHaveAccessibleName('Session · 1/2 by account');
      expect(buttons[1]).toHaveAccessibleName('Weekly by account');
      await fireEvent.click(summary.getByRole('button', { name: 'Show Codex accounts' }));
      const personal = within(screen.getByRole('region', { name: 'Default usage' }));
      expect(personal.queryByRole('group', { name: 'Session options' })).toBeNull();
      expect(personal.getByRole('group', { name: 'Weekly options' })).toBeVisible();
      const update = mocks.listen.mock.calls.find(([event]) => event === 'usage-state')![1];
      update({ payload: { providers: { codex: codexState, [active]: second } } });
      expect(await personal.findByRole('group', { name: 'Session options' })).toBeVisible();
      expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
    },
  );

  it('shows the only reported readings on a linked card until its primary limit returns', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    saved.settings.combinedAccounts = [];
    saved.settings.providerNames = { [active]: 'Work' };
    const work = structuredClone(codexState);
    work.snapshot!.providerId = active;
    work.snapshot!.quotas = [];
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({ providers: { codex: codexState, [active]: work } });
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const card = within(await screen.findByRole('region', { name: 'Work usage' }));
    expect(card.getByText('Extra Usage')).toBeVisible();
    expect(card.getByText('Rate Limit Resets')).toBeVisible();
    expect(card.queryByText('No data')).toBeNull();
    expect(card.queryByRole('button', { name: 'Show usage' })).toBeNull();
    const update = mocks.listen.mock.calls.find(([event]) => event === 'usage-state')![1];
    const restored = {
      ...work,
      snapshot: { ...work.snapshot!, quotas: codexState.snapshot!.quotas },
    };
    update({ payload: { providers: { codex: codexState, [active]: restored } } });
    expect(await card.findByRole('group', { name: 'Session options' })).toBeVisible();
    expect(card.queryByText('Extra Usage')).toBeNull();
    expect(card.getByRole('button', { name: 'Show more' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
  });

  it('shows reported limits in an otherwise empty combined summary without duplicating them in details', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    const first = structuredClone(codexState);
    first.snapshot!.quotas = [];
    const work = structuredClone(first);
    work.snapshot!.providerId = active;
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({ providers: { codex: first, [active]: work } });
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const card = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
    expect(card.getByText('Extra Usage')).toBeVisible();
    expect(card.getByText('Rate Limit Resets')).toBeVisible();
    expect(card.queryByText('Today')).toBeNull();
    await fireEvent.click(card.getByRole('button', { name: 'Show more' }));
    expect(card.getAllByText('Extra Usage')).toHaveLength(1);
    expect(card.getByText('Today')).toBeVisible();
    await fireEvent.click(card.getByRole('button', { name: 'Show less' }));
    const update = mocks.listen.mock.calls.find(([event]) => event === 'usage-state')![1];
    update({ payload: { providers: { codex: codexState, [active]: work } } });
    expect(await card.findByRole('button', { name: 'Session · 1/2 by account' })).toBeVisible();
    await waitFor(() => expect(card.queryByText('Extra Usage')).toBeNull());
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
  });

  it.each([false, true])(
    'previews combined readings without expanding the card (privacy %s)',
    async (hidden) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      const work = structuredClone(codexState);
      work.snapshot!.providerId = active;
      work.accountLabel = 'work@example.invalid';
      saved.settings.hideAccountNames = hidden;
      catalog.accountAliases = { [active]: 'Codex Account 1' };
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({ providers: { codex: codexState, [active]: work } });
        return fallback(cmd, args);
      }, catalog);
      render(App);
      const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
      const button = summary.getByRole('button', { name: 'Session by account' });
      const preview = () => summary.queryByRole('tooltip', { name: 'Session by account' });
      vi.useFakeTimers();
      try {
        await fireEvent.pointerEnter(button, { pointerType: 'mouse' });
        await vi.advanceTimersByTimeAsync(399);
        expect(preview()).toBeNull();
        await fireEvent.pointerLeave(button);
        await vi.advanceTimersByTimeAsync(401);
        expect(preview()).toBeNull();
        const reveal = async () => {
          await fireEvent.pointerEnter(button, { pointerType: 'mouse' });
          await vi.advanceTimersByTimeAsync(400);
          expect(preview()).toBeVisible();
        };
        await reveal();
        expect(button).toHaveAttribute('aria-expanded', 'false');
        expect(preview()!.querySelectorAll('[role="progressbar"]')).toHaveLength(2);
        expect(preview()).toHaveTextContent(hidden ? 'Account 1' : work.accountLabel);
        if (hidden) expect(preview()!.outerHTML).not.toContain(work.accountLabel);
        await fireEvent.pointerLeave(button);
        await vi.advanceTimersByTimeAsync(150);
        await fireEvent.pointerEnter(preview()!);
        await vi.advanceTimersByTimeAsync(200);
        expect(preview()).toBeVisible();
        await fireEvent.pointerLeave(preview()!);
        await vi.advanceTimersByTimeAsync(180);
        expect(preview()).toBeNull();
        await reveal();
        await fireEvent.keyDown(document, { key: 'Escape' });
        expect(preview()).toBeNull();
        expect(mocks.invoke).not.toHaveBeenCalledWith('dismiss_main_window');
        await fireEvent.pointerEnter(button, { pointerType: 'mouse' });
        await fireEvent.scroll(document);
        await vi.advanceTimersByTimeAsync(400);
        expect(preview()).toBeVisible();
        await fireEvent.scroll(preview()!);
        expect(preview()).toBeVisible();
        await fireEvent.scroll(document);
        expect(preview()).toBeNull();
        await reveal();
        await fireEvent.blur(window);
        expect(preview()).toBeNull();
        await reveal();
        await fireEvent.click(button);
        await fireEvent.pointerLeave(button);
        await vi.advanceTimersByTimeAsync(400);
        expect(preview()).toBeNull();
        expect(button).toHaveAttribute('aria-expanded', 'true');
        const pinned = summary.getByRole('group', { name: 'Session by account' });
        expect(pinned).toHaveFocus();
        await fireEvent.keyDown(pinned, { key: 'Escape' });
        expect(pinned).not.toBeInTheDocument();
        expect(button).toHaveFocus();
        expect(mocks.invoke).not.toHaveBeenCalledWith('dismiss_main_window');
        await fireEvent.click(button);
        await fireEvent.pointerDown(document.body);
        expect(button).toHaveAttribute('aria-expanded', 'false');
        expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
      } finally {
        vi.useRealTimers();
      }
    },
  );

  it.each([
    { limits: true, periods: true },
    { limits: true, periods: false },
    { limits: false, periods: true },
    { limits: false, periods: false },
  ])(
    'uses one combined disclosure for limits ($limits) and periods ($periods)',
    async ({ limits, periods }) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      for (const provider of saved.settings.providers) {
        for (const metric of provider.metrics) {
          if (metric.section === 'onDemand')
            metric.enabled = /\.(today|yesterday|last30)$/.test(metric.id) ? periods : limits;
        }
      }
      const work = structuredClone(codexState);
      work.snapshot!.providerId = active;
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({
            providers: { codex: codexState, [active]: work },
            sharedUsage: { codex: work.snapshot!.usage },
          });
        return fallback(cmd, args);
      }, catalog);
      render(App);
      const card = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
      const trend = card.getByRole('region', { name: 'Usage Trend' });
      expect(screen.getAllByText('Usage Trend')).toHaveLength(1);
      expect(screen.queryByRole('button', { name: 'Show Codex usage details' })).toBeNull();
      expect(card.queryByText('Today')).toBeNull();
      expect(card.queryByText('Rate Limit Resets')).toBeNull();
      if (!limits && !periods) {
        expect(card.queryByRole('button', { name: 'Show more' })).toBeNull();
        return;
      }
      const toggle = card.getByRole('button', { name: 'Show more' });
      expect(trend.compareDocumentPosition(toggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      await fireEvent.click(toggle);
      expect(toggle).toHaveAccessibleName('Show less');
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
      expect(card.queryAllByText('Rate Limit Resets')).toHaveLength(limits ? 1 : 0);
      for (const label of ['Today', 'Yesterday', 'Last 30 Days'])
        expect(card.queryAllByText(label)).toHaveLength(periods ? 1 : 0);
      await fireEvent.click(toggle);
      await waitFor(() => expect(card.queryByText('Today')).toBeNull());
      await waitFor(() => expect(card.queryByText('Rate Limit Resets')).toBeNull());
      expect(trend).toBeVisible();
      expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
    },
  );

  it('moves a combined limit without changing the underlying account layouts', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    const work = structuredClone(codexState);
    work.snapshot!.providerId = active;
    const before = structuredClone(saved.settings.providers);
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({ providers: { codex: codexState, [active]: work } });
      if (cmd === 'save_app_settings')
        return Promise.resolve({
          ...saved,
          settings: args!.settings,
          settingsRevision: saved.settingsRevision + 1,
        });
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
    const handle = summary.getByRole('button', { name: 'Weekly by account' });
    expect(handle).toHaveAccessibleDescription(/Drag to reorder/);
    expect(handle).toHaveAttribute('aria-keyshortcuts', 'Alt+ArrowUp Alt+ArrowDown');
    expect(summary.queryByRole('button', { name: /^Move combined/ })).toBeNull();
    await fireEvent.contextMenu(within(handle).getByText('Weekly'));
    await fireEvent.keyDown(screen.getByRole('menuitem', { name: 'Hide for all accounts' }), {
      key: 'Escape',
    });
    expect(handle).toHaveFocus();
    await fireEvent.keyDown(handle, { key: 'ArrowUp', altKey: true });
    const buttons = summary.getAllByRole('button', { name: / by account$/ });
    expect(buttons[0]).toBe(handle);
    expect(handle).toHaveFocus();
    expect(handle).toHaveAttribute('aria-expanded', 'false');
    expect(await screen.findByText(/Weekly moved to position 1 of/)).toHaveRole('status');
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({
            providers: before,
            combinedLimitOrder: { codex: expect.any(Array) },
          }),
        }),
      ),
    );
    const savedOrder = mocks.invoke.mock.calls.find(([cmd]) => cmd === 'save_app_settings')![1]
      .settings.combinedLimitOrder.codex;
    expect(savedOrder.slice(0, 2)).toEqual(['weekly', 'session']);
    expect(Object.keys(saved.settings.combinedLimitOrder ?? {})).toHaveLength(0);
  });

  it('retries only the failed account from the combined card', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    saved.settings.providerNames[active] = 'Work';
    const work = structuredClone(codexState);
    work.snapshot!.providerId = active;
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({
          providers: {
            codex: codexState,
            [active]: { ...work, errorKind: 'network', error: 'Offline' },
          },
        });
      if (cmd === 'refresh_provider_usage')
        return Promise.resolve({ providers: { codex: codexState, [active]: work } });
      return fallback(cmd, args);
    }, catalog);
    render(App);
    await fireEvent.click(await screen.findByRole('button', { name: 'Show Codex accounts' }));
    const retry = await screen.findByRole('button', { name: 'Retry Work' });
    await fireEvent.click(retry);
    await waitFor(() => expect(retry).not.toBeInTheDocument());
    expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: active });
    expect(mocks.invoke).not.toHaveBeenCalledWith('refresh_provider_usage', {
      providerId: 'codex',
    });
  });

  it('applies combined limit actions together, including missing readings but not paused accounts', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    const changes: AppSettings[] = [];
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({ providers: { codex: codexState } });
      if (cmd === 'save_app_settings') {
        changes.push(args!.settings!);
        return Promise.resolve({
          ...saved,
          settings: args!.settings,
          settingsRevision: saved.settingsRevision + changes.length,
        });
      }
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
    const weekly = summary.getByRole('button', { name: 'Weekly · 1/2 by account' });
    const choose = async (name: string) => {
      const before = changes.length;
      await fireEvent.contextMenu(weekly);
      await fireEvent.click(screen.getByRole('menuitem', { name }));
      await waitFor(() => expect(changes).toHaveLength(before + 1));
      return changes[before].providers;
    };
    const expected = structuredClone(saved.settings.providers);
    const weeklyMetrics = expected
      .filter((p) => p.id === active || p.id === 'codex')
      .map((p) => p.metrics.find((m) => m.id === p.id + '.weekly')!);
    for (const metric of weeklyMetrics) metric.pinned = false;
    expect(await choose('Unstar for all accounts')).toEqual(expected);
    for (const metric of weeklyMetrics) metric.pinned = true;
    expect(await choose('Star for all accounts')).toEqual(expected);
    await fireEvent.click(summary.getByRole('button', { name: 'Show more' }));
    await fireEvent.contextMenu(summary.getByRole('button', { name: /Extra Usage.*by account/ }));
    expect(screen.getByRole('menuitem', { name: 'Star for all accounts' })).toBeDisabled();
    await fireEvent.keyDown(screen.getByRole('menuitem', { name: 'Hide for all accounts' }), {
      key: 'Escape',
    });
    for (const metric of weeklyMetrics) metric.enabled = false;
    expect(await choose('Hide for all accounts')).toEqual(expected);
    expect(weekly).not.toBeInTheDocument();
  });

  it('opts into a combined view while preserving account details and individual pins', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const id = 'codex@1234abcd';
    const saved = structuredClone(settingsState);
    const extra = structuredClone(providerCatalog.providers.find((p) => p.id === 'codex')!);
    const layout = structuredClone(saved.settings.providers.find((p) => p.id === 'codex')!);
    for (const item of [extra, layout]) {
      item.id = id;
      for (const metric of item.metrics) metric.id = metric.id.replace('codex.', id + '.');
    }
    for (const metric of layout.metrics) metric.pinned = false;
    saved.settings.providers.push(layout);
    saved.renamableProviderIds.push(id);
    const original = structuredClone(saved.settings.providers);
    const personal = structuredClone(codexState);
    personal.snapshot!.quotas[0].usedPercent = 100;
    const sharedExpiry = '2099-01-01T12:00:00Z';
    personal.snapshot!.valueMetrics.find((m) => m.id === 'rateLimitResets')!.expiriesAt = [
      sharedExpiry,
      sharedExpiry,
    ];
    const work = structuredClone(codexState);
    work.accountLabel = 'work@example.invalid';
    work.snapshot!.providerId = id;
    work.snapshot!.plan = 'Business';
    work.snapshot!.quotas = [{ ...work.snapshot!.quotas[0], usedPercent: 99.7 }];
    work.snapshot!.valueMetrics.find((m) => m.id === 'rateLimitResets')!.expiriesAt = [];
    mockInvoke(
      (cmd, args) => {
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({ providers: { codex: personal, [id]: work } });
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'save_app_settings')
          return Promise.resolve({
            ...saved,
            settings: args!.settings,
            settingsRevision: saved.settingsRevision + 1,
          });
        return fallback(cmd, args);
      },
      {
        ...providerCatalog,
        providers: [...providerCatalog.providers, extra],
        profileProviderIds: [id],
        browserProfileIds: [id],
      },
    );
    render(App);
    expect(await screen.findByRole('heading', { name: 'work@example.invalid' })).toBeVisible();
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    expect(
      screen.queryByRole('checkbox', { name: 'Combine Claude accounts' }),
    ).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('checkbox', { name: 'Combine Codex accounts' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ combinedAccounts: ['codex'], providers: original }),
        }),
      ),
    );
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    const summary = within(await screen.findByRole('region', { name: 'Combined Codex limits' }));
    expect(screen.getByText('Multiple plans')).toBeVisible();
    expect(summary.getByText('<1% left')).toBeVisible();
    expect(summary.getByRole('button', { name: 'Weekly · 1/2 by account' })).toHaveTextContent(
      '1/2',
    );
    expect(summary.queryByText('Limit reached')).not.toBeInTheDocument();
    expect(screen.queryByText('work@example.invalid')).not.toBeInTheDocument();
    const expandLimit = async (name: string) => {
      await fireEvent.click(summary.getByRole('button', { name }));
      return within(summary.getByRole('group', { name }));
    };
    const session = await expandLimit('Session by account');
    expect(session.getAllByRole('progressbar')).toHaveLength(2);
    expect(session.getByText('work@example.invalid')).toBeVisible();
    const weekly = await expandLimit('Weekly · 1/2 by account');
    expect(weekly.getAllByRole('progressbar')).toHaveLength(1);
    expect(screen.queryByText('work@example.invalid')).not.toBeInTheDocument();
    await fireEvent.click(summary.getByRole('button', { name: 'Show more' }));
    expect(summary.getByText('4 available')).not.toHaveAttribute('data-tooltip');
    const resets = await expandLimit('Rate Limit Resets by account');
    expect(resets.getAllByText('2 available')).toHaveLength(2);
    const dates = resets.getAllByText(/^Expires /);
    expect(dates).toHaveLength(2);
    for (const date of dates) expect(date).toHaveAttribute('datetime', sharedExpiry);
    expect(resets.getByText('Expiry times unavailable')).toBeVisible();
    expect(resets.getByText('work@example.invalid')).toBeVisible();
    expect(summary.queryByRole('button', { name: /reset.*credit|claim/i })).not.toBeInTheDocument();
    await fireEvent.click(summary.getByRole('button', { name: 'Show Codex accounts' }));
    expect(
      summary.queryByRole('group', { name: 'Rate Limit Resets by account' }),
    ).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'work@example.invalid' })).toBeVisible();
    expect(summary.queryByRole('button', { name: 'Session by account' })).toBeNull();
    await fireEvent.click(summary.getByRole('button', { name: 'Hide Codex accounts' }));
    expect(summary.getByRole('button', { name: 'Session by account' })).toBeVisible();
    expect(screen.queryByText('work@example.invalid')).not.toBeInTheDocument();
    const options = screen.getByRole('button', { name: 'Codex account options' });
    await fireEvent.click(options);
    const refresh = screen.getByRole('menuitem', { name: 'Refresh Codex accounts' });
    expect(refresh).toHaveFocus();
    await fireEvent.keyDown(refresh, { key: 'ArrowDown' });
    const manage = screen.getByRole('menuitem', { name: 'Manage accounts…' });
    expect(manage).toHaveFocus();
    await fireEvent.keyDown(manage, { key: 'ArrowDown' });
    const toggle = screen.getByRole('menuitemcheckbox', { name: 'Combine Codex accounts' });
    expect(toggle).toBeChecked();
    expect(toggle).toHaveFocus();
    await fireEvent.keyDown(toggle, { key: 'Escape' });
    expect(options).toHaveFocus();
    await fireEvent.click(options);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Refresh Codex accounts' }));
    expect(mocks.invoke).toHaveBeenCalledWith('refresh_usage', { family: 'codex' });
    expect(mocks.invoke).not.toHaveBeenCalledWith('refresh_provider_usage', expect.anything());
    await fireEvent.contextMenu(options);
    await fireEvent.click(screen.getByRole('menuitemcheckbox', { name: 'Combine Codex accounts' }));
    await waitFor(() =>
      expect(
        screen.queryByRole('region', { name: 'Combined Codex limits' }),
      ).not.toBeInTheDocument(),
    );
    expect(screen.getByRole('heading', { name: 'work@example.invalid' })).toBeVisible();
    await fireEvent.click(options);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Manage accounts…' }));
    expect(screen.getByRole('checkbox', { name: 'Combine Codex accounts' })).not.toBeChecked();
  });

  it('keeps expanded Codex cards scoped to their own UTC readings and reuses the report', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    saved.settings.combinedAccounts = [];
    for (const card of saved.settings.providers) card.expanded = true;
    catalog.browserProfileIds = [active];
    const work = structuredClone(codexState);
    work.snapshot!.providerId = active;
    const usage = { providers: { codex: codexState, [active]: work } };
    const day = (offset: number) =>
      new Date(Date.now() - offset * 86400000).toISOString().slice(0, 10);
    let finish!: () => void;
    const reports = vi.fn((args?: InvokeArgs) => {
      if (args?.providerId === active && args.kind === 'models')
        return Promise.resolve({
          group: 'model',
          start: day(29),
          end: day(0),
          days: {
            [day(0)]: { total: 1, textTokens: 7, values: { alpha: 1 }, tokens: { alpha: 7 } },
          },
        });
      if (args?.providerId === active)
        return Promise.resolve({
          lifetimeTokens: 9999,
          daily: { [day(0)]: 8, [day(1)]: 10, [day(30)]: 9000 },
        });
      return new Promise((resolve) => {
        finish = () =>
          resolve({
            group: 'model',
            start: day(29),
            end: day(0),
            days: {
              [day(0)]: { total: 2, textTokens: 0, values: {}, tokens: {} },
              [day(1)]: { total: 1, values: {}, tokens: {} },
              [day(29)]: { total: 4, textTokens: 315, values: {}, tokens: {} },
            },
          });
      });
    });
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage') return Promise.resolve(usage);
      if (cmd === 'codex_profile_activity') return reports(args);
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const [workspace, profile] = await screen.findAllByRole('group', {
      name: 'Workspace tokens (UTC)',
    });
    expect(profile.closest('[data-provider-id]')).toHaveAttribute('data-provider-id', active);
    expect(
      await within(profile).findByRole('button', { name: /^Last 30 Days: 7 tokens/ }),
    ).toBeVisible();
    expect(profile).not.toHaveTextContent(/Profile totals|UTC|workspaces/);
    expect(within(profile).queryByText('9,999')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Profile activity' })).toBeNull();
    finish();
    expect(workspace).not.toHaveTextContent(/Workspace tokens|UTC/);
    expect(workspace.closest('[data-provider-id]')).toHaveAttribute('data-provider-id', 'codex');
    expect(await within(workspace).findByText('0 tokens')).toBeVisible();
    expect(
      within(workspace).getByRole('button', { name: /^Yesterday: Not reported/ }),
    ).toHaveTextContent('—');
    expect(
      within(workspace).getByRole('button', { name: /^Last 30 Days: 315 tokens · 2 of 30 days/ }),
    ).toBeVisible();
    expect(reports).toHaveBeenCalledWith(
      expect.objectContaining({ providerId: 'codex', kind: 'models', summary: true }),
    );
    const trigger = within(profile).getByRole('button', { name: /^Last 30 Days:/ });
    await fireEvent.click(trigger);
    const popup = within(screen.getByRole('dialog', { name: 'Last 30 Days account usage' }));
    expect(popup.getByRole('heading')).toHaveTextContent(/^Last 30 Days$/);
    expect(popup.getByRole('button', { name: 'Models' })).toHaveAttribute('aria-pressed', 'true');
    expect(reports).toHaveBeenCalledWith(
      expect.objectContaining({ providerId: active, kind: 'models', summary: true }),
    );
    await fireEvent.click(popup.getByRole('button', { name: 'Profile' }));
    const info = popup.getByRole('img', { name: /Profile totals may include other workspaces/ });
    expect(info).toHaveAttribute('data-tooltip', expect.stringContaining('midnight UTC'));
    expect(await popup.findAllByRole('listitem')).toHaveLength(2);
    expect(popup.queryByText('9,999')).toBeNull();
    expect(trigger).toHaveAccessibleName(/^Last 30 Days: 7 tokens/);
    await fireEvent.keyDown(window, { key: 'Escape' });
    expect(trigger).toHaveFocus();
    expect(reports).toHaveBeenCalledTimes(3);
  });

  it.each([false, true])(
    'respects period visibility on browser-only accounts (show yesterday %s)',
    async (showYesterday) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      saved.settings.combinedAccounts = [];
      catalog.browserProfileIds = [active];
      const owner = saved.settings.providers.find((p) => p.id === 'codex')!;
      owner.enabled = false;
      for (const metric of owner.metrics)
        metric.enabled = showYesterday && metric.id === 'codex.yesterday';
      saved.settings.providers.find((p) => p.id === active)!.expanded = true;
      const work = structuredClone(codexState);
      work.snapshot!.providerId = active;
      const yesterday = new Date(Date.now() - 86_400_000).toISOString().slice(0, 10);
      const report = vi.fn(async () => ({ days: { [yesterday]: { textTokens: 42 } } }));
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({ providers: { [active]: work } });
        if (cmd === 'codex_profile_activity') return report();
        return fallback(cmd, args);
      }, catalog);
      render(App);
      await screen.findByText('Weekly');
      if (showYesterday) {
        const summary = within(
          await screen.findByRole('group', { name: 'Workspace tokens (UTC)' }),
        );
        expect(await summary.findByRole('button', { name: /Yesterday: 42 tokens/ })).toBeVisible();
        expect(summary.getAllByRole('button')).toHaveLength(1);
      } else expect(screen.queryByRole('group', { name: 'Workspace tokens (UTC)' })).toBeNull();
      expect(report).toHaveBeenCalledTimes(showYesterday ? 1 : 0);
    },
  );

  it('drops the previous workspace summary when a login changes during the read', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    saved.settings.combinedAccounts = [];
    saved.settings.providers.find((p) => p.id === 'codex')!.expanded = true;
    const work = structuredClone(codexState);
    work.snapshot!.providerId = active;
    const usage = { providers: { codex: codexState, [active]: work } };
    let finish!: () => void;
    const today = new Date().toISOString().slice(0, 10);
    const sample = (textTokens: number) => ({ days: { [today]: { textTokens } } });
    const pending = new Promise((resolve) => {
      finish = () => resolve(sample(753));
    });
    const load = vi.fn().mockReturnValueOnce(pending).mockResolvedValue(sample(418));
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage') return Promise.resolve(usage);
      if (cmd === 'codex_profile_activity') return load(args);
      return fallback(cmd, args);
    }, catalog);
    render(App);
    await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
    const update = mocks.listen.mock.calls.find(([event]) => event === 'usage-state')![1];
    const next = structuredClone(usage);
    next.providers.codex.snapshot!.refreshedAt = '2026-07-10T10:10:00Z';
    update({ payload: next });
    await screen.findByRole('button', { name: /^Today: 418 tokens/ });
    const summary = screen.getByRole('group', { name: 'Workspace tokens (UTC)' });
    finish();
    await pending;
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    expect(summary).not.toHaveTextContent('753');
    next.providers.codex.stale = true;
    update({ payload: structuredClone(next) });
    await waitFor(() => expect(summary).not.toBeInTheDocument());
  });

  it('keeps turns accessible without filling missing token readings with zeroes', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const { saved, catalog, active } = combinedCodexAccounts();
    saved.settings.combinedAccounts = [];
    for (const card of saved.settings.providers) card.expanded = card.id === 'codex';
    const other = structuredClone(codexState);
    other.snapshot!.providerId = active;
    const today = new Date().toISOString().slice(0, 10);
    const report = vi.fn(async () => ({
      group: 'model',
      days: { [today]: { total: 3, values: { alpha: 3 }, tokens: {} } },
    }));
    mockInvoke((cmd, args) => {
      if (cmd === 'get_app_settings') return Promise.resolve(saved);
      if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
        return Promise.resolve({ providers: { codex: codexState, [active]: other } });
      if (cmd === 'codex_profile_activity') return report();
      return fallback(cmd, args);
    }, catalog);
    render(App);
    const summary = within(await screen.findByRole('group', { name: 'Workspace tokens (UTC)' }));
    const button = await summary.findByRole('button', { name: /Last 30 Days: View details/ });
    expect(summary.getAllByRole('button')).toHaveLength(1);
    await fireEvent.click(button);
    await fireEvent.scroll(button.parentElement!);
    expect(await screen.findByText('3 turns')).toBeVisible();
    expect(screen.queryByText('0 tokens')).toBeNull();
    expect(report).toHaveBeenCalledTimes(1);
  });

  it('keeps model reports independent of token and credit failures and uses only reported UTC days', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const date = (offset: number) =>
      new Date(Date.now() - offset * 86400000).toISOString().slice(0, 10);
    const activity = vi.fn(async (args: { kind?: string }) => {
      if (args.kind === 'models')
        return {
          start: date(29),
          end: date(0),
          group: 'model',
          days: {
            [date(28)]: { total: 2, values: { alpha: 2 }, tokens: { alpha: 125 } },
            [date(0)]: { total: 4, values: { alpha: 1, beta: 2 }, tokens: {} },
          },
        };
      if (args.kind === 'credits') throw 'Credit report rate limited';
      throw 'Profile unavailable';
    });
    mockInvoke((cmd, args) =>
      cmd === 'codex_profile_activity' ? activity(args as { kind?: string }) : fallback(cmd, args),
    );
    render(App);
    await fireEvent.click(await screen.findByRole('button', { name: 'Show more' }));
    expect(screen.getAllByRole('button', { name: /View account usage/ })).toHaveLength(3);
    await fireEvent.click(
      screen.getByRole('button', { name: /^Last 30 Days: .*View account usage/ }),
    );
    expect(activity).toHaveBeenCalledTimes(1);
    const models = screen.getByRole('button', { name: 'Models' });
    const report = within(await screen.findByRole('region', { name: 'Model usage' }));
    expect(screen.getByRole('img', { name: /Model usage in this workspace.*UTC/ })).toBeVisible();
    expect(report.getByText('6 turns')).toBeVisible();
    expect(report.queryByText('125 tokens')).not.toBeInTheDocument();
    expect(report.getByText('alpha')).toBeVisible();
    expect(report.getByText('beta')).toBeVisible();
    expect(report.getByText(/Partial breakdown/)).toBeVisible();
    const period = report.getByRole('combobox', { name: 'Report period' });
    await fireEvent.click(period);
    const month = screen.getByRole('option', { name: '30 days' });
    await waitFor(() => expect(month).toHaveFocus());
    await fireEvent.keyDown(month, { key: 'Escape' });
    expect(period).toHaveFocus();
    expect(period).toHaveAttribute('aria-expanded', 'false');
    await fireEvent.click(period);
    expect(screen.getAllByRole('option')).toHaveLength(3);
    await fireEvent.click(screen.getByRole('option', { name: date(28) }));
    expect(report.getByText('2 turns')).toBeVisible();
    expect(report.getByText('125 tokens')).toBeVisible();
    expect(report.queryByText('beta')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Profile' }));
    expect(await screen.findByText('Profile unavailable')).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Credits' }));
    expect(await screen.findByText('Credit report rate limited')).toBeVisible();
    await fireEvent.click(models);
    expect(await screen.findByText('6 turns')).toBeVisible();
    expect(activity).toHaveBeenCalledTimes(3);
    await fireEvent.keyDown(window, { key: 'Escape' });
    await fireEvent.click(screen.getByRole('button', { name: /^Today: .*View account usage/ }));
    expect(await screen.findByText('4 turns')).toBeVisible();
    expect(screen.queryByRole('combobox', { name: 'Report period' })).toBeNull();
  });

  it('loads account usage on demand and discards a response after the account refreshes', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const today = new Date().toISOString().slice(0, 10);
    const sample = (total: number) => ({
      group: 'model',
      days: { [today]: { total, values: { alpha: total, beta: 0 }, tokens: {} } },
    });
    let complete!: () => void;
    const delayed = new Promise((resolve) => {
      complete = () => resolve(sample(999));
    });
    const activity = vi
      .fn()
      .mockReturnValueOnce(delayed)
      .mockRejectedValueOnce('Temporarily unavailable')
      .mockResolvedValue(sample(42));
    mockInvoke((cmd, args) =>
      cmd === 'codex_profile_activity' ? activity(args) : fallback(cmd, args),
    );
    render(App);
    await fireEvent.click(await screen.findByRole('button', { name: 'Show more' }));
    const button = () =>
      screen.getByRole('button', { name: /^Last 30 Days: .*View account usage/ });
    expect(activity).not.toHaveBeenCalled();
    await fireEvent.click(button());
    expect(activity).toHaveBeenCalledWith({
      providerId: 'codex',
      refreshedAt: codexState.snapshot!.refreshedAt,
      kind: 'models',
      summary: true,
    });
    const update = mocks.listen.mock.calls.find(([name]) => name === 'usage-state')![1];
    const next = structuredClone(liveState);
    update({ payload: { providers: { codex: { ...codexState, refreshing: true } } } });
    await waitFor(() => expect(screen.getByLabelText('Refreshing')).toBeInTheDocument());
    expect(button()).toHaveAttribute('aria-expanded', 'true');
    expect(activity).toHaveBeenCalledOnce();
    next.providers.codex.snapshot!.refreshedAt = '2026-07-10T10:10:00Z';
    update({ payload: next });
    expect(await screen.findByText('Temporarily unavailable')).toBeVisible();
    expect(button()).toHaveAttribute('aria-expanded', 'true');
    expect(screen.getByRole('heading', { name: 'Account usage' })).toBeVisible();
    expect(
      screen.getByRole('img', { name: /device days.*midnight UTC.*local time/ }),
    ).toBeVisible();
    complete();
    await delayed;
    expect(await screen.findByText('Temporarily unavailable')).toBeVisible();
    expect(screen.queryByText('999 turns')).not.toBeInTheDocument();
    await fireEvent.click(button());
    await fireEvent.click(button());
    const report = within(await screen.findByRole('region', { name: 'Model usage' }));
    expect(report.getByText('42 turns')).toBeVisible();
    expect(report.getAllByRole('listitem')).toHaveLength(2);
    expect(report.getAllByRole('listitem')[0]).toHaveTextContent('42');
    expect(report.getAllByRole('listitem')[1]).toHaveTextContent('0');
    await fireEvent.click(button());
    await fireEvent.click(button());
    expect(activity).toHaveBeenCalledTimes(3);
    update({ payload: { providers: { codex: { ...codexState, source: 'cache' } } } });
    await waitFor(() =>
      expect(screen.queryByRole('button', { name: /View account usage/ })).not.toBeInTheDocument(),
    );
  });

  it.each([false, true])(
    'copies only the selected account in a collapsed group (privacy %s)',
    async (hidden) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const { saved, catalog, active } = combinedCodexAccounts();
      saved.settings.hideAccountNames = hidden;
      catalog.accountAliases = { [active]: 'Codex Account 2' };
      const name = hidden ? 'Codex Account 2' : 'Work';
      saved.settings.providerNames[active] = 'Work';
      const work = structuredClone(codexState);
      work.accountLabel = 'private@example.invalid';
      work.snapshot!.providerId = active;
      work.snapshot!.plan = 'Business';
      work.snapshot!.quotas[0].usedPercent = 12;
      mockInvoke((cmd, args) => {
        if (cmd === 'get_app_settings') return Promise.resolve(saved);
        if (cmd === 'get_usage_state' || cmd === 'refresh_usage')
          return Promise.resolve({ providers: { codex: codexState, [active]: work } });
        return fallback(cmd, args);
      }, catalog);
      const writeText = vi.fn();
      const previous = Object.getOwnPropertyDescriptor(navigator, 'clipboard');
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
      const draw = vi.spyOn(shareCard, 'renderProviderShareCard').mockReturnValue({
        toBlob: (done: BlobCallback) => done(new Blob()),
      } as HTMLCanvasElement);
      try {
        render(App);
        await screen.findByRole('region', { name: 'Combined Codex limits' });
        expect(document.querySelector('[data-provider-id]')).toBeNull();
        await fireEvent.click(screen.getByLabelText('Open options'));
        await fireEvent.click(screen.getByText('Share Screenshot').closest('summary')!);
        await fireEvent.click(await screen.findByRole('button', { name }));
        expect(draw).toHaveBeenCalledTimes(1);
        expect(draw.mock.calls[0][1]).toMatchObject({ providerId: active, plan: 'Business' });
        await waitFor(() => expect(writeText).toHaveBeenCalledOnce());
        const text = writeText.mock.calls[0][0];
        expect(text).toContain(name);
        if (hidden) expect(text).not.toContain('Work');
        expect(text).toContain('88% left');
        expect(text).not.toMatch(/private@|Plus|68% left|78% left/);
      } finally {
        draw.mockRestore();
        if (previous) Object.defineProperty(navigator, 'clipboard', previous);
        else Reflect.deleteProperty(navigator, 'clipboard');
      }
    },
  );

  it('omits the covered CLI card from the share menu', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    mockInvoke((command, args) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          ...liveState,
          providers: {
            ...liveState.providers,
            codex: { ...codexState, covered: true, snapshot: null },
          },
        });
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    expect(screen.queryByText('Share Screenshot')).not.toBeInTheDocument();
  });

  it.each([
    ['antigravity', 'Antigravity', 'Google'],
    ['devin', 'Devin', 'Devin'],
    ['grok', 'Grok', 'Grok'],
    ['cursor', 'Cursor', 'Cursor'],
    ['copilot', 'Copilot', 'GitHub'],
  ])(
    'keeps %s sign-in, reconnect and removal on the selected account',
    async (family, name, login) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const id = family + '@1234abcd';
      const catalog = structuredClone(providerCatalog);
      catalog.cliSignInFamilies = [family];
      if (family !== 'antigravity') {
        const base = structuredClone(catalog.providers.find((p) => p.id === 'antigravity')!);
        base.id = family;
        base.displayName = name;
        for (const metric of base.metrics)
          metric.id = metric.id.replace('antigravity.', family + '.');
        catalog.providers.push(base);
        if (family === 'devin') catalog.credentialFileFamilies = ['devin'];
        else if (family === 'copilot') catalog.githubCliFamilies = [family];
        else catalog.profileFolderFamilies = [family];
      }
      const extra = structuredClone(catalog.providers.find((p) => p.id === family)!);
      extra.id = id;
      extra.displayName = name + ' Account';
      const settings = structuredClone(settingsState);
      settings.settings.providers.push({
        id,
        enabled: true,
        detected: true,
        expanded: true,
        metrics: extra.metrics.map((metric) => {
          metric.id = metric.id.replace(family + '.', id + '.');
          return { id: metric.id, section: 'alwaysVisible', enabled: true, pinned: false };
        }),
      });
      settings.settingsRevision++;
      settings.accountRevision++;
      const account = {
        ...structuredClone(antigravityState),
        accountLabel: 'team@example.invalid',
      };
      account.snapshot!.providerId = id;
      mockInvoke((command, args) => {
        if (command === 'list_copilot_logins') return Promise.resolve([]);
        if (command === 'sign_in_cli')
          return Promise.resolve({
            settings,
            usage: { providers: { ...liveState.providers, [id]: account } },
            catalog: {
              ...catalog,
              providers: [...catalog.providers, extra],
              profileProviderIds: catalog.profileFolderFamilies?.includes(family) ? [] : [id],
              localProfileIds: catalog.profileFolderFamilies?.includes(family) ? [id] : [],
              browserProfileIds: [id],
            },
          });
        if (command === 'remove_linked_account')
          return Promise.resolve({
            settings: settingsState,
            usage: liveState,
            catalog,
          });
        return fallback(command, args);
      }, catalog);
      render(App);
      const click = async (name: string | RegExp) =>
        fireEvent.click(await screen.findByRole('button', { name }));
      await fireEvent.click((await screen.findByText('Options')).closest('summary')!);
      await click('Accounts');
      await click('Add account');
      await click(name);
      if (family === 'devin') expect(screen.getByText('Choose credentials file…')).toBeVisible();
      if (catalog.profileFolderFamilies?.includes(family))
        expect(screen.getByText('Choose ' + name + ' folder…')).toBeVisible();
      await click('Sign in with ' + login);
      expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', { family, providerId: null });
      expect(
        await screen.findByRole('heading', { name: name + ' · team@example.invalid' }),
      ).toBeVisible();
      if (family === 'grok') {
        await click('Use device code');
        expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', {
          family,
          providerId: id,
          useCode: true,
        });
      } else {
        expect(screen.queryByText('Use device code')).not.toBeInTheDocument();
      }
      if (family === 'antigravity') {
        await click('Use a sign-in code');
        expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', {
          family,
          providerId: id,
          useCode: true,
        });
      } else {
        expect(screen.queryByText('Use a sign-in code')).not.toBeInTheDocument();
      }
      await click('Sign in again');
      expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', { family, providerId: id });
      await click('Remove account…');
      expect(screen.getByText(new RegExp('saved ' + name + ' session'))).toBeVisible();
      await click('Remove');
      expect(mocks.invoke).toHaveBeenCalledWith('remove_linked_account', { providerId: id });
      expect(mocks.invoke).not.toHaveBeenCalledWith('sign_in_codex', expect.anything());
    },
  );

  it.each(['browser', 'folder'])(
    'adds and removes a Codex card via %s without restarting the panel',
    async (source) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const id = 'codex@1234abcd';
      const extra = structuredClone(providerCatalog.providers.find((p) => p.id === 'codex')!);
      extra.id = id;
      extra.displayName = 'Codex Account';
      const email = 'work@example.invalid';
      const label = source === 'browser' ? `Codex · ${email}` : 'Work';
      for (const metric of extra.metrics) metric.id = metric.id.replace('codex.', `${id}.`);
      const saved = structuredClone(settingsState);
      const layout = structuredClone(saved.settings.providers.find((p) => p.id === 'codex')!);
      layout.id = id;
      layout.expanded = true;
      for (const metric of layout.metrics) metric.id = metric.id.replace('codex.', `${id}.`);
      saved.settings.providers.push(layout);
      if (source === 'folder') saved.settings.providerNames[id] = 'Work';
      saved.renamableProviderIds.push(id);
      saved.settingsRevision++;
      saved.accountRevision++;
      const state = { ...structuredClone(codexState), accountLabel: email };
      state.snapshot!.providerId = id;
      state.snapshot!.plan = 'Business';
      let finishLogin!: () => void;
      const login = new Promise<void>((resolve) => (finishLogin = resolve));
      mockInvoke((command, args) => {
        if (command === 'claim_codex_reset_credit') return Promise.resolve('nothingToReset');
        if (command === (source === 'browser' ? 'sign_in_codex' : 'add_codex_profile'))
          return login.then(() => ({
            settings: saved,
            usage: {
              providers: {
                ...liveState.providers,
                codex: { ...codexState, accountLabel: 'me@example.invalid' },
                [id]: state,
              },
              sharedUsage: { codex: state.snapshot!.usage },
            },
            catalog: {
              ...providerCatalog,
              providers: [...providerCatalog.providers, extra],
              profileProviderIds: [id],
              browserProfileIds: source === 'browser' ? [id] : [],
            },
          }));
        if (command === 'remove_codex_profile')
          return Promise.resolve({
            accountWarning: source === 'browser' ? 'Could not confirm sign-out.' : undefined,
            settings: {
              ...settingsState,
              settingsRevision: saved.settingsRevision + 1,
              accountRevision: saved.accountRevision + 1,
            },
            usage: liveState,
            catalog: providerCatalog,
          });
        return fallback(command, args);
      });
      render(App);
      const openAccounts = async () => {
        await fireEvent.click((await screen.findByText('Options')).closest('summary')!);
        await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
      };
      const back = () => fireEvent.click(screen.getByRole('button', { name: 'Back' }));
      await openAccounts();
      await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
      await fireEvent.click(screen.getByRole('button', { name: 'Codex' }));
      await fireEvent.click(
        screen.getByRole('button', {
          name: source === 'browser' ? 'Sign in with ChatGPT' : /Use existing folder/,
        }),
      );
      if (source === 'browser') {
        await fireEvent.blur(window);
        expect(mocks.invoke).not.toHaveBeenCalledWith('cancel_account_sign_in');
        const hidden = mocks.listen.mock.calls.find(([name]) => name === 'main-window-hidden')!;
        hidden[1]({ payload: undefined });
        expect(mocks.invoke).not.toHaveBeenCalledWith('cancel_account_sign_in');
      }
      finishLogin();
      expect(await screen.findByRole('heading', { name: label })).toBeVisible();
      expect(screen.getByPlaceholderText('Codex · work@example.invalid')).toBeVisible();
      expect(screen.queryByText('Local usage')).not.toBeInTheDocument();
      const always = within(screen.getByRole('group', { name: 'Always Visible metrics' }));
      const demand = within(screen.getByRole('group', { name: 'On Demand metrics' }));
      expect(always.getByRole('checkbox', { name: 'Show Usage Trend' })).toBeChecked();
      expect(demand.getByRole('checkbox', { name: 'Show Today' })).toBeChecked();
      expect(demand.getByRole('button', { name: 'Pin Today' })).toBeVisible();
      if (source === 'browser') {
        expect(mocks.invoke).toHaveBeenCalledWith('sign_in_codex', { providerId: null });
        await fireEvent.click(screen.getByRole('button', { name: 'Sign in again' }));
        expect(mocks.invoke).toHaveBeenCalledWith('sign_in_codex', { providerId: id });
      } else expect(screen.queryByText('Sign in again')).not.toBeInTheDocument();
      await back();
      expect(
        screen.getByText(source === 'browser' ? 'ChatGPT sign-in' : 'Connected profile'),
      ).toBeVisible();
      await back();
      expect(await screen.findByText('Business')).toBeVisible();
      expect(screen.getByText('Plus')).toBeVisible();
      expect(screen.getByRole('heading', { name: 'Codex' })).toBeVisible();
      expect(screen.getByText('2 accounts')).toBeVisible();
      expect(screen.getByRole('heading', { name: 'me@example.invalid' })).toBeVisible();
      expect(
        screen.getByRole('heading', { name: source === 'browser' ? email : label }),
      ).toBeVisible();
      const resets = screen.getByRole('button', { name: 'Rate Limit Resets: 2 available' });
      await fireEvent.click(resets);
      await fireEvent.click(screen.getAllByRole('button', { name: /Use reset expiring/ })[0]);
      const confirm = screen.getByRole('group', { name: 'Use this reset?' });
      expect(within(confirm).getByText(source === 'browser' ? email : label)).toBeVisible();
      expect(mocks.invoke).not.toHaveBeenCalledWith('claim_codex_reset_credit', expect.anything());
      await fireEvent.click(within(confirm).getByRole('button', { name: 'Use reset' }));
      expect(mocks.invoke).toHaveBeenCalledWith('claim_codex_reset_credit', {
        request: {
          providerId: id,
          refreshedAt: state.snapshot!.refreshedAt,
          expiresAt: state.snapshot!.valueMetrics[0].expiriesAt[0],
          redeemRequestId: expect.any(String),
        },
      });
      await fireEvent.click(resets);
      const spend = within(screen.getByRole('region', { name: 'Total Spend' }));
      expect(spend.getByText('Codex')).toBeVisible();
      expect(spend.queryByText(/Shared history|@example/)).not.toBeInTheDocument();
      expect(spend.getByRole('img', { name: /Codex totals use local logs/ })).toHaveAttribute(
        'data-tooltip',
        expect.stringContaining('multiple accounts'),
      );
      expect(screen.getAllByText('Usage Trend')).toHaveLength(1);
      const local = within(screen.getByRole('region', { name: 'Codex usage history' }));
      expect(local.getByText('Usage Trend')).toBeVisible();
      expect(local.getByRole('img', { name: /multiple accounts/ })).toHaveAttribute(
        'data-tooltip',
        expect.stringContaining('multiple accounts'),
      );
      expect(local.queryByText('Today')).not.toBeInTheDocument();
      const toggle = local.getByRole('button', { name: 'Show Codex usage details' });
      await fireEvent.click(toggle);
      expect(toggle).toHaveAttribute('aria-expanded', 'true');
      expect(local.getByText('Today')).toBeVisible();
      expect(local.getByText('Yesterday')).toBeVisible();
      expect(local.getByText('Last 30 Days')).toBeVisible();
      expect(local.queryByText(/@example/)).not.toBeInTheDocument();
      await fireEvent.click(toggle);
      expect(toggle).toHaveAttribute('aria-expanded', 'false');
      await fireEvent.click(screen.getByText('Options').closest('summary')!);
      await fireEvent.click(screen.getByRole('button', { name: 'Customize' }));
      expect(screen.getAllByText('10 metrics')).toHaveLength(2);
      await back();
      await openAccounts();
      await fireEvent.click(screen.getByRole('button', { name: `Manage ${label}` }));
      await fireEvent.click(screen.getByText('Remove account…'));
      await fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
      expect(mocks.invoke).not.toHaveBeenCalledWith('remove_codex_profile', expect.anything());
      await fireEvent.click(screen.getByText('Remove account…'));
      await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
      await waitFor(() => expect(screen.getByRole('heading', { name: 'Accounts' })).toBeVisible());
      expect(mocks.invoke).toHaveBeenCalledWith('remove_codex_profile', { providerId: id });
      if (source === 'browser')
        expect(screen.getByText('Could not confirm sign-out.')).toBeVisible();
      expect(screen.queryByText(label)).not.toBeInTheDocument();
      await back();
      expect(screen.getByText('Plus')).toBeVisible();
      expect(screen.queryByRole('region', { name: 'Codex usage history' })).not.toBeInTheDocument();
      const single = within(screen.getByRole('region', { name: 'Codex usage' }));
      expect(single.getByRole('region', { name: 'Usage Trend' })).toBeVisible();
      expect(screen.queryByText(/@example.invalid/)).not.toBeInTheDocument();
      expect(
        screen.queryByRole('img', { name: /Codex totals use local logs/ }),
      ).not.toBeInTheDocument();
      expect(screen.queryByText('Business')).not.toBeInTheDocument();
    },
  );

  it.each(['Devin', 'Grok', 'Cursor'])(
    'links %s, keeps the account on failed relink and removes only its link',
    async (name) => {
      const folder = name !== 'Devin';
      const family = name.toLowerCase();
      const connect = folder ? 'link_local_profile' : 'link_devin_profile';
      const remove = folder ? 'remove_local_profile' : 'remove_linked_account';
      const choose = folder ? `Choose ${name} folder…` : 'Choose credentials file…';
      const params = folder ? { family } : {};
      const fallback = mocks.invoke.getMockImplementation()!;
      const initial = structuredClone(providerCatalog);
      const base = { ...initial.providers[0], id: family, displayName: name, metrics: [] };
      initial.providers.push(base);
      initial.cliSignInFamilies = [family];
      if (folder) initial.profileFolderFamilies = [family];
      else initial.credentialFileFamilies = [family];
      const id = family + '@1234abcd';
      const saved = structuredClone(settingsState);
      saved.settings.providers.push({
        id,
        enabled: true,
        detected: true,
        expanded: false,
        metrics: [],
      });
      saved.renamableProviderIds.push(id);
      const linked = structuredClone(initial);
      linked.providers.push({ ...base, id, displayName: name + ' Account' });
      if (folder) linked.localProfileIds = [id];
      else linked.profileProviderIds = [id];
      let cancelled = true;
      mockInvoke((command, args) => {
        if (command === connect) {
          if (args?.providerId) return Promise.reject('Choose the same account and team.');
          if (cancelled) return Promise.resolve(null);
          return Promise.resolve({
            settings: saved,
            catalog: linked,
            usage: { providers: { [id]: { accountLabel: 'member@example.invalid' } } },
          });
        }
        if (command === remove)
          return Promise.resolve({ settings: settingsState, catalog: initial, usage: liveState });
        return fallback(command, args);
      }, initial);
      render(App);
      const click = async (name: string) =>
        fireEvent.click(await screen.findByRole('button', { name }));
      await fireEvent.click(await screen.findByLabelText('Open options'));
      await click('Accounts');
      await click('Add account');
      await click(name);
      if (name === 'Grok') expect(screen.getByText(/GROK_HOME/)).toBeVisible();
      if (name === 'Cursor') expect(screen.getByText(/--user-data-dir/)).toBeVisible();
      expect(screen.queryByRole('textbox')).not.toBeInTheDocument();
      await click(choose);
      expect(mocks.invoke).toHaveBeenCalledWith(connect, { ...params, providerId: null });
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      cancelled = false;
      await click(choose);
      expect(
        await screen.findByText(folder ? 'Profile folder' : 'CLI credentials file'),
      ).toBeVisible();
      await click(folder ? 'Relink folder…' : 'Relink file…');
      expect(mocks.invoke).toHaveBeenCalledWith(connect, { ...params, providerId: id });
      expect(await screen.findByRole('alert')).toHaveTextContent('same account and team');
      expect(
        screen.getByRole('heading', { name: name + ' · member@example.invalid' }),
      ).toBeVisible();
      await click('Remove account…');
      expect(await screen.findByRole('alertdialog')).toHaveTextContent(
        folder
          ? 'login and files will stay in place'
          : 'credentials file and CLI login will stay in place',
      );
      await click('Remove');
      await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith(remove, { providerId: id }));
      expect(await screen.findByRole('heading', { name: 'Accounts' })).toBeVisible();
      expect(mocks.invoke).not.toHaveBeenCalledWith('remove_codex_profile', expect.anything());
    },
  );

  it('keeps Copilot organization tokens separate from personal logins and workspace keys', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const initial = structuredClone(providerCatalog);
    const base = { ...initial.providers[0], id: 'copilot', displayName: 'Copilot', metrics: [] };
    initial.providers.push(base);
    initial.githubCliFamilies = ['copilot'];
    const id = 'copilot@1234abcd';
    const saved = structuredClone(settingsState);
    saved.settings.providers.push({
      id,
      enabled: true,
      detected: true,
      expanded: false,
      metrics: [],
    });
    saved.renamableProviderIds.push(id);
    const linked = structuredClone(initial);
    linked.providers.push({ ...base, id, displayName: 'Copilot Organization' });
    linked.profileProviderIds = linked.keyProfileIds = [id];
    mockInvoke((command, args) => {
      if (command === 'save_copilot_organization' && args?.token === 'rejected')
        return Promise.reject('Check the token.');
      if (command === 'save_copilot_organization')
        return Promise.resolve({
          settings: saved,
          catalog: linked,
          usage: { providers: { [id]: { accountLabel: 'example' } } },
        });
      if (command === 'remove_key_profile')
        return Promise.resolve({
          settings: settingsState,
          catalog: initial,
          usage: liveState,
        });
      return fallback(command, args);
    }, initial);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Copilot' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Organization billing' }));
    expect(screen.queryByLabelText('GitHub username')).not.toBeInTheDocument();
    await fireEvent.input(screen.getByLabelText('GitHub organization'), {
      target: { value: ' example ' },
    });
    const token = screen.getByLabelText('GitHub token');
    expect(token).toHaveAttribute('type', 'password');
    await fireEvent.input(token, { target: { value: ' first ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
    expect(mocks.invoke).toHaveBeenCalledWith('save_copilot_organization', {
      organization: 'example',
      token: 'first',
      providerId: null,
    });
    expect(await screen.findByText('Organization token')).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Replace token…' }));
    expect(screen.queryByText(/OpenCode/)).not.toBeInTheDocument();
    expect(screen.queryByLabelText('GitHub organization')).not.toBeInTheDocument();
    const replacement = screen.getByLabelText('GitHub token');
    await fireEvent.input(replacement, { target: { value: 'rejected' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Check the token.');
    expect(replacement).toHaveValue('');
    await fireEvent.input(replacement, { target: { value: 'second' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(mocks.invoke).toHaveBeenCalledWith('save_copilot_organization', {
      organization: null,
      token: 'second',
      providerId: id,
    });
    await fireEvent.click(await screen.findByRole('button', { name: 'Remove account…' }));
    expect(screen.getByText(/organization’s saved token/)).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('remove_key_profile', { providerId: id }),
    );
    expect(mocks.invoke).not.toHaveBeenCalledWith('remove_linked_account', expect.anything());
  });

  it.each([false, true])(
    'selects a GitHub CLI login only when names are visible, privacy %s',
    async (hidden) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const catalog = structuredClone(providerCatalog);
      catalog.providers.push({
        ...catalog.providers[0],
        id: 'copilot',
        displayName: 'Copilot',
        metrics: [],
      });
      catalog.githubCliFamilies = ['copilot'];
      const saved = structuredClone(settingsState);
      saved.settings.hideAccountNames = hidden;
      mockInvoke((command, args) => {
        if (command === 'get_app_settings') return Promise.resolve(saved);
        if (command === 'list_copilot_logins')
          return Promise.resolve(['alex', 'alex@work.ghe.com']);
        if (command === 'add_copilot_account') return Promise.reject('Check this account.');
        return fallback(command, args);
      }, catalog);
      render(App);
      await fireEvent.click(await screen.findByLabelText('Open options'));
      for (const name of ['Accounts', 'Add account', 'Copilot'])
        await fireEvent.click(await screen.findByRole('button', { name }));
      expect(screen.getByLabelText('GitHub username')).toBeVisible();
      if (hidden) {
        expect(mocks.invoke).not.toHaveBeenCalledWith('list_copilot_logins');
        expect(screen.queryByText('alex')).not.toBeInTheDocument();
      } else {
        await fireEvent.click(await screen.findByRole('button', { name: 'alex@work.ghe.com' }));
        expect(mocks.invoke).toHaveBeenCalledWith('add_copilot_account', {
          login: 'alex@work.ghe.com',
        });
        expect(await screen.findByRole('alert')).toHaveTextContent('Check this account.');
      }
    },
  );

  it('only shows a GitHub code during a requested enterprise login and clears it on cancel', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const catalog = structuredClone(providerCatalog);
    catalog.providers.push({
      ...catalog.providers[0],
      id: 'copilot',
      displayName: 'Copilot',
      metrics: [],
    });
    catalog.githubCliFamilies = ['copilot'];
    catalog.cliSignInFamilies = ['copilot'];
    let cancel: () => void;
    mockInvoke((command, args) => {
      if (command === 'list_copilot_logins') return Promise.resolve([]);
      if (command === 'sign_in_cli')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    }, catalog);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    for (const name of ['Accounts', 'Add account', 'Copilot'])
      await fireEvent.click(await screen.findByRole('button', { name }));
    await fireEvent.click(screen.getByText('Use GitHub Enterprise'));
    await fireEvent.input(screen.getByLabelText('Enterprise hostname'), {
      target: { value: 'company.ghe.com' },
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in with Enterprise' }));
    expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', {
      family: 'copilot',
      providerId: null,
      host: 'company.ghe.com',
    });
    const listener = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')!;
    listener[1]({ payload: { id: 'attempt', code: 'TEST-CODE', opened: true } });
    expect(await screen.findByText('TEST-CODE')).toBeVisible();
    expect(screen.getByText(/on the GitHub page/)).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel sign-in' }));
    await waitFor(() => expect(screen.queryByText('TEST-CODE')).not.toBeInTheDocument());
  });

  it('connects and removes a named Copilot login without a key or a Codex sign-in', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const initial = structuredClone(providerCatalog);
    const base = { ...initial.providers[0], id: 'copilot', displayName: 'Copilot', metrics: [] };
    initial.providers.push(base);
    initial.githubCliFamilies = ['copilot'];
    const id = 'copilot@1234abcd';
    const saved = structuredClone(settingsState);
    saved.settings.providers.push({
      id,
      enabled: true,
      detected: true,
      expanded: false,
      metrics: [],
    });
    saved.renamableProviderIds.push(id);
    const linked = structuredClone(initial);
    linked.providers.push({ ...base, id, displayName: 'Copilot Account' });
    linked.profileProviderIds = [id];
    mockInvoke((command, args) => {
      if (command === 'add_copilot_account')
        return Promise.resolve({
          settings: saved,
          catalog: linked,
          usage: { providers: { [id]: { accountLabel: 'tester' } } },
        });
      if (command === 'remove_linked_account')
        return Promise.resolve({
          settings: settingsState,
          catalog: initial,
          usage: liveState,
        });
      return fallback(command, args);
    }, initial);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Copilot' }));
    const login = screen.getByRole('textbox', { name: 'GitHub username' });
    await fireEvent.input(login, { target: { value: ' tester ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
    expect(mocks.invoke).toHaveBeenCalledWith('add_copilot_account', { login: 'tester' });
    expect(await screen.findByText('GitHub CLI')).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove account…' }));
    expect(screen.getByText(/GitHub CLI and your editor/)).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('remove_linked_account', { providerId: id }),
    );
    expect(mocks.invoke).not.toHaveBeenCalledWith('remove_codex_profile', expect.anything());
  });

  it('connects, verifies, replaces and removes an additional key without editing the default', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const initial = structuredClone(providerCatalog);
    const router = initial.providers.find((item) => item.id === 'openrouter')!;
    initial.providers.push({ ...router, id: 'kimi', displayName: 'Kimi', metrics: [] });
    initial.apiKeyProviderIds = ['openrouter', 'kimi'];
    const id = 'openrouter@abcdef01';
    const saved = structuredClone(settingsState);
    saved.settings.providers.push({
      id,
      enabled: true,
      expanded: false,
      detected: true,
      metrics: [],
    });
    saved.renamableProviderIds.push(id);
    const linked = structuredClone(initial);
    linked.providers.push({ ...router, id, displayName: 'OpenRouter Key', metrics: [] });
    linked.profileProviderIds = linked.keyProfileIds = [id];
    mockInvoke((command, args) => {
      if (command === 'save_key_profile') {
        if (args?.key === 'rejected') return Promise.reject('Invalid API key');
        return Promise.resolve({ settings: saved, usage: liveState, catalog: linked });
      }
      if (command === 'remove_key_profile')
        return Promise.resolve({ settings: settingsState, usage: liveState, catalog: initial });
      return fallback(command, args);
    }, initial);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Kimi' }));
    const draft = screen.getByLabelText('Kimi API key');
    expect(draft).toHaveAttribute('type', 'password');
    await fireEvent.input(draft, { target: { value: 'never-submit' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    await fireEvent.click(screen.getByRole('button', { name: 'OpenRouter' }));
    const field = screen.getByLabelText('OpenRouter API key');
    expect(field).toHaveValue('');
    await fireEvent.input(screen.getByLabelText('Account name'), { target: { value: '  Lab  ' } });
    await fireEvent.input(field, { target: { value: '  personal  ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
    expect(mocks.invoke).toHaveBeenCalledWith('save_key_profile', {
      family: 'openrouter',
      key: 'personal',
      name: 'Lab',
      providerId: null,
    });
    expect(await screen.findByRole('heading', { name: 'OpenRouter Key' })).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Replace API key…' }));
    expect(screen.queryByText(/OpenCode/)).not.toBeInTheDocument();
    const replacement = screen.getByLabelText('OpenRouter API key');
    expect(screen.queryByLabelText('Account name')).not.toBeInTheDocument();
    await fireEvent.input(replacement, { target: { value: 'rejected' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Invalid API key');
    expect(replacement).toHaveValue('');
    await fireEvent.input(replacement, { target: { value: 'rotated' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(mocks.invoke).toHaveBeenCalledWith('save_key_profile', {
      family: 'openrouter',
      key: 'rotated',
      providerId: id,
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Remove account…' }));
    expect(screen.getByText(/default key will stay/i)).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
    expect(mocks.invoke).toHaveBeenCalledWith('remove_key_profile', { providerId: id });
    expect(await screen.findByRole('heading', { name: 'Accounts' })).toBeVisible();
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_provider_api_key', expect.anything());
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
    expect(JSON.stringify(mocks.invoke.mock.calls)).not.toContain('never-submit');
  });

  it('sends a Google sign-in code only to the current attempt and clears the input', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let cancel!: () => void;
    mockInvoke((command, args) => {
      if (command === 'sign_in_cli')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'submit_sign_in_code') return Promise.resolve();
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole('button', { name }));
    for (const name of ['Accounts', 'Add account', 'Antigravity', 'Use a sign-in code'])
      await click(name);
    expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', {
      family: 'antigravity',
      providerId: null,
      useCode: true,
    });
    const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
    prompt({ payload: { id: 'attempt-1', code: null, opened: false } });
    await click('Open browser');
    expect(mocks.invoke).toHaveBeenCalledWith('account_sign_in_link', {
      id: 'attempt-1',
      open: true,
    });
    const input = await screen.findByLabelText('Google sign-in code');
    expect(input).toHaveAttribute('type', 'password');
    await fireEvent.input(input, { target: { value: '  test-code  ' } });
    await click('Continue');
    expect(mocks.invoke).toHaveBeenCalledWith('submit_sign_in_code', {
      id: 'attempt-1',
      code: 'test-code',
    });
    expect(input).toHaveValue('');
    expect(screen.queryByText('test-code')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Open browser' })).not.toBeInTheDocument();
    await click('Cancel sign-in');
    await click('Use a sign-in code');
    prompt({ payload: { id: 'attempt-2', code: null, opened: true } });
    expect(await screen.findByLabelText('Google sign-in code')).toHaveValue('');
    await click('Cancel sign-in');
    expect(screen.queryByLabelText('Google sign-in code')).not.toBeInTheDocument();
  });

  it.each(['Cancel sign-in', 'Back'])(
    'keeps the current code prompt when %s fails and lets the user retry',
    async (action) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      let finish!: () => void;
      let attempts = 0;
      mockInvoke((command, args) => {
        if (command === 'sign_in_cli')
          return new Promise((resolve) => (finish = () => resolve(null)));
        if (command === 'cancel_account_sign_in') {
          if (++attempts === 1) return Promise.reject(new Error('IPC unavailable'));
          finish();
          return Promise.resolve();
        }
        return fallback(command, args);
      });
      render(App);
      await fireEvent.click(await screen.findByLabelText('Open options'));
      const click = async (name: string) =>
        fireEvent.click(await screen.findByRole('button', { name }));
      for (const name of ['Accounts', 'Add account', 'Antigravity', 'Use a sign-in code'])
        await click(name);
      const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
      prompt({ payload: { id: 'current', code: null, opened: true } });
      const input = await screen.findByLabelText('Google sign-in code');
      await fireEvent.input(input, { target: { value: 'partially-entered' } });
      await click(action);
      expect(await screen.findByRole('alert')).toHaveTextContent('Could not cancel sign-in.');
      expect(screen.getByLabelText('Google sign-in code')).toHaveValue('partially-entered');
      expect(screen.getByRole('button', { name: 'Copy link' })).toBeEnabled();
      await click(action);
      expect(
        await screen.findByRole('button', {
          name: action === 'Back' ? 'Antigravity' : 'Use a sign-in code',
        }),
      ).toBeEnabled();
      expect(screen.queryByRole('alert')).not.toBeInTheDocument();
      expect(screen.queryByLabelText('Google sign-in code')).not.toBeInTheDocument();
    },
  );

  it('ignores a late cancellation failure after another sign-in starts', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let finish!: () => void;
    let rejectCancel!: (reason: Error) => void;
    mockInvoke((command, args) => {
      if (command === 'sign_in_codex')
        return new Promise((resolve) => (finish = () => resolve(null)));
      if (command === 'cancel_account_sign_in')
        return new Promise((_, reject) => (rejectCancel = reject));
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole('button', { name }));
    for (const name of ['Accounts', 'Add account', 'Codex', 'Use device code']) await click(name);
    await click('Cancel sign-in');
    await click('Cancel sign-in');
    expect(
      mocks.invoke.mock.calls.filter(([cmd]) => cmd === 'cancel_account_sign_in'),
    ).toHaveLength(1);
    finish();
    await click('Use device code');
    const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
    prompt({ payload: { id: 'current', code: 'NEW-CODE', opened: true } });
    rejectCancel(new Error('Late failure'));
    expect(await screen.findByText('NEW-CODE')).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    finish();
    await waitFor(() => expect(screen.queryByText('NEW-CODE')).not.toBeInTheDocument());
  });

  it('keeps Grok device approval separate from the CLI and clears the code on cancellation', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const catalog = structuredClone(providerCatalog);
    catalog.providers.push({
      ...catalog.providers[0],
      id: 'grok',
      displayName: 'Grok',
      metrics: [],
    });
    catalog.cliSignInFamilies = ['grok'];
    catalog.profileFolderFamilies = ['grok'];
    let cancel!: () => void;
    mockInvoke((command, args) => {
      if (command === 'sign_in_cli')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    }, catalog);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    for (const name of ['Accounts', 'Add account', 'Grok', 'Use device code']) {
      await fireEvent.click(await screen.findByRole('button', { name }));
    }
    expect(mocks.invoke).toHaveBeenCalledWith('sign_in_cli', {
      family: 'grok',
      providerId: null,
      useCode: true,
    });
    const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
    prompt({ payload: { id: 'grok-id', code: 'TEST-CODE', opened: false } });
    expect(await screen.findByText('TEST-CODE')).toBeVisible();
    expect(screen.getByText(/on the xAI page to authorize Grok CLI/)).toBeVisible();
    expect(screen.queryByText(/on the OpenAI page/)).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Open browser' }));
    expect(mocks.invoke).toHaveBeenCalledWith('account_sign_in_link', {
      id: 'grok-id',
      open: true,
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel sign-in' }));
    await waitFor(() => expect(screen.queryByText('TEST-CODE')).not.toBeInTheDocument());
    expect(screen.getByRole('button', { name: 'Sign in with Grok' })).toBeVisible();
    expect(screen.getByRole('button', { name: 'Choose Grok folder…' })).toBeVisible();
  });

  it('limits an OpenCode device prompt to the current sign-in and clears it on cancel', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let cancel: () => void;
    mockInvoke((command, args) => {
      if (command === 'add_opencode_workspace')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: /OpenCode Go/ }));
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in with OpenCode' }));
    expect(mocks.invoke).toHaveBeenCalledWith('add_opencode_workspace', {
      key: null,
      providerId: null,
    });
    const listener = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')!;
    listener[1]({ payload: { id: 'attempt', code: 'TEST-CODE', opened: true } });
    expect(await screen.findByText('TEST-CODE')).toBeVisible();
    expect(screen.getByText(/on the OpenCode page/)).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel sign-in' }));
    await waitFor(() => expect(screen.queryByText('TEST-CODE')).not.toBeInTheDocument());
    listener[1]({ payload: { id: 'attempt', code: 'LATE-CODE', opened: true } });
    await Promise.resolve();
    expect(screen.queryByText('LATE-CODE')).not.toBeInTheDocument();
  });

  it('clears an accepted OpenCode cancellation before a slow check finishes and allows a retry', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let rejectFirst!: (reason: string) => void;
    let finishSecond!: () => void;
    const signIn = vi
      .fn()
      .mockImplementationOnce(() => new Promise((_, reject) => (rejectFirst = reject)))
      .mockImplementationOnce(() => new Promise((resolve) => (finishSecond = () => resolve(null))));
    mockInvoke((command, args) => {
      if (command === 'add_opencode_workspace') return signIn();
      if (command === 'cancel_account_sign_in') return Promise.resolve(true);
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole('button', { name }));
    for (const name of ['Accounts', 'Add account', 'OpenCode Go', 'Sign in with OpenCode'])
      await click(name);
    const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
    prompt({ payload: { id: 'first', code: 'FIRST-CODE', opened: true } });
    expect(await screen.findByText('FIRST-CODE')).toBeVisible();
    await click('Cancel sign-in');
    expect(screen.queryByText('FIRST-CODE')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Copy link' })).not.toBeInTheDocument();
    await click('Sign in with OpenCode');
    prompt({ payload: { id: 'second', code: 'SECOND-CODE', opened: true } });
    rejectFirst('Previous verification failed');
    expect(await screen.findByText('SECOND-CODE')).toBeVisible();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    finishSecond();
    await waitFor(() => expect(screen.queryByText('SECOND-CODE')).not.toBeInTheDocument());
  });

  it('keeps the OpenCode result when saving has already started', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let failSave!: (reason: string) => void;
    mockInvoke((command, args) => {
      if (command === 'add_opencode_workspace')
        return new Promise((_, reject) => (failSave = reject));
      if (command === 'cancel_account_sign_in') return Promise.resolve(false);
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    for (const name of [
      'Accounts',
      'Add account',
      'OpenCode Go',
      'Sign in with OpenCode',
      'Cancel sign-in',
    ])
      await fireEvent.click(await screen.findByRole('button', { name }));
    expect(screen.queryByRole('button', { name: 'Sign in with OpenCode' })).not.toBeInTheDocument();
    failSave('Could not save the workspace.');
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not save the workspace.');
  });

  it('returns to the selected provider without showing a late sign-in error', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let fail!: (reason: string) => void;
    mockInvoke((command, args) => {
      if (command === 'add_opencode_workspace') return new Promise((_, reject) => (fail = reject));
      if (command === 'cancel_account_sign_in') return Promise.resolve(true);
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'OpenCode Go' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in with OpenCode' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(mocks.invoke).toHaveBeenCalledWith('cancel_account_sign_in');
    await waitFor(() => expect(screen.getByRole('button', { name: 'OpenCode Go' })).toHaveFocus());
    fail('Previous request failed');
    await Promise.resolve();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('clears a rejected workspace key without sending it to settings or changing the current account', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    mockInvoke((command, args) => {
      if (command === 'add_opencode_workspace') return Promise.reject('Invalid Go key');
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: /OpenCode Go/ }));
    const field = screen.getByLabelText('OpenCode Go API key');
    expect(field).toHaveAttribute('type', 'password');
    const name = screen.getByLabelText('Account name');
    await fireEvent.input(name, { target: { value: 'Sandbox' } });
    await fireEvent.input(field, { target: { value: 'fake-workspace-key' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Connect' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Invalid Go key');
    expect(field).toHaveValue('');
    expect(mocks.invoke).toHaveBeenCalledWith('add_opencode_workspace', {
      key: 'fake-workspace-key',
      name: 'Sandbox',
    });
    expect(name).toHaveValue('Sandbox');
    await fireEvent.input(field, { target: { value: 'try-again' } });
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('button', { name: 'Manage Codex' })).toBeEnabled();
  });

  it('keeps a workspace card when rotating a key and moving it to Console sign-in', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const id = 'opencode@1234abcd';
    const saved = structuredClone(settingsState);
    saved.settings.providers.push({
      id,
      enabled: true,
      expanded: false,
      detected: true,
      metrics: [],
    });
    saved.renamableProviderIds.push(id);
    saved.settings.providerNames[id] = 'Studio';
    const catalog = structuredClone(providerCatalog);
    catalog.providers.push({
      ...catalog.providers[0],
      id,
      displayName: 'OpenCode Workspace',
      metrics: [],
    });
    catalog.profileProviderIds = [id];
    catalog.keyProfileIds = [id];
    let attempts = 0;
    mockInvoke((command, args) => {
      if (command === 'get_app_settings') return Promise.resolve(saved);
      if (command === 'add_opencode_workspace') {
        if (++attempts === 1) return Promise.reject('Invalid Go key');
        if (attempts >= 3)
          return Promise.resolve({
            settings: saved,
            usage: liveState,
            catalog: { ...catalog, browserProfileIds: [id] },
          });
        return Promise.resolve({ settings: saved, usage: liveState, catalog });
      }
      return fallback(command, args);
    }, catalog);
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Manage Studio' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Replace Go key…' }));
    const field = screen.getByLabelText('OpenCode Go API key');
    expect(field).toHaveAttribute('type', 'password');
    await fireEvent.input(field, { target: { value: 'rejected' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Invalid Go key');
    expect(field).toHaveValue('');
    await fireEvent.input(field, { target: { value: ' replacement ' } });
    await fireEvent.click(screen.getByRole('button', { name: 'Replace' }));
    expect(await screen.findByText('Go key updated')).toBeVisible();
    expect(mocks.invoke).toHaveBeenCalledWith('add_opencode_workspace', {
      providerId: id,
      key: 'replacement',
    });
    expect(screen.queryByLabelText('OpenCode Go API key')).not.toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Studio' })).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Replace Go key…' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Switch to OpenCode sign-in' }));
    expect(mocks.invoke).toHaveBeenCalledWith('add_opencode_workspace', {
      providerId: id,
      key: null,
    });
    await fireEvent.click(await screen.findByRole('button', { name: 'Sign in again' }));
    expect(mocks.invoke).not.toHaveBeenCalledWith('sign_in_codex', expect.anything());
    expect(screen.getByRole('heading', { name: 'Studio' })).toBeVisible();
    expect(mocks.invoke).not.toHaveBeenCalledWith('save_app_settings', expect.anything());
  });

  it('keeps existing accounts after cancelling or failing to add a profile', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let attempt = 0;
    mockInvoke((command, args) => {
      if (command === 'sign_in_codex')
        return attempt++ === 0 ? Promise.resolve(null) : Promise.reject('Already connected');
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click((await screen.findByText('Options')).closest('summary')!);
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Codex' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in with ChatGPT' }));
    await fireEvent.click(await screen.findByRole('button', { name: 'Sign in with ChatGPT' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Already connected');
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('button', { name: 'Manage Codex' })).toBeEnabled();
  });

  it('only shows a device code during an explicitly requested sign-in', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let cancel: () => void;
    mockInvoke((command, args) => {
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, windowMode: 'floating' },
        });
      if (command === 'sign_in_codex')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    const listener = mocks.listen.mock.calls.find(([event]) => event === 'account-login-prompt')!;
    expect(listener[2]).toEqual({ target: 'main' });
    await fireEvent.click(screen.getByRole('button', { name: 'Codex' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Use device code' }));
    expect(mocks.invoke).toHaveBeenCalledWith('sign_in_codex', {
      providerId: null,
      deviceCode: true,
    });
    listener[1]({ payload: { id: 'attempt', code: 'EXAM-PLE1', opened: true } });
    const signIn = within(screen.getByRole('region', { name: 'Add account' }));
    expect(await signIn.findByText('EXAM-PLE1')).toBeVisible();
    expect(signIn.getByRole('heading', { name: 'Codex' })).toBeVisible();
    expect(signIn.queryByRole('button', { name: 'Use device code' })).not.toBeInTheDocument();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    await fireEvent.click(screen.getByRole('button', { name: 'Copy code' }));
    expect(writeText).toHaveBeenCalledWith('EXAM-PLE1');
    expect(mocks.invoke).not.toHaveBeenCalledWith('account_sign_in_link', expect.anything());
    await fireEvent.click(screen.getByRole('button', { name: 'Hide OpenQuota' }));
    expect(mocks.invoke).toHaveBeenCalledWith('dismiss_main_window');
    const hidden = mocks.listen.mock.calls.find(([name]) => name === 'main-window-hidden')!;
    hidden[1]({ payload: undefined });
    expect(mocks.invoke).not.toHaveBeenCalledWith('cancel_account_sign_in');
    expect(screen.getByText('EXAM-PLE1')).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel sign-in' }));
    await waitFor(() => expect(screen.queryByText('EXAM-PLE1')).not.toBeInTheDocument());
    listener[1]({ payload: { id: 'attempt', code: 'LATE-CODE', opened: true } });
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Codex' }));
    expect(screen.queryByText('LATE-CODE')).not.toBeInTheDocument();
  });

  it('recovers a blocked browser with the active sign-in link only on request', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const url = 'https://auth.openai.com/authorize?state=example';
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    let cancel: () => void;
    let attempts = 0;
    mockInvoke((command, args) => {
      if (command === 'sign_in_codex')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'account_sign_in_link') {
        if (!args?.open) return Promise.resolve(url);
        if (!attempts++) return Promise.reject('blocked');
        return Promise.resolve(null);
      }
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    for (const name of ['Accounts', 'Add account', 'Codex', 'Sign in with ChatGPT'])
      await fireEvent.click(await screen.findByRole('button', { name }));
    const listener = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')!;
    listener[1]({ payload: { id: 'browser-1', code: null, opened: false } });
    expect(await screen.findByText(/Your browser didn’t open/)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Copy code' })).not.toBeInTheDocument();
    expect(writeText).not.toHaveBeenCalled();
    expect(mocks.invoke).not.toHaveBeenCalledWith('account_sign_in_link', expect.anything());
    const open = screen.getByRole('button', { name: 'Open browser' });
    await fireEvent.click(open);
    expect(await screen.findByText(/Could not open your browser/)).toBeVisible();
    expect(mocks.invoke).toHaveBeenCalledWith('account_sign_in_link', {
      id: 'browser-1',
      open: true,
    });
    await fireEvent.click(screen.getByRole('button', { name: 'Copy link' }));
    expect(mocks.invoke).toHaveBeenCalledWith('account_sign_in_link', {
      id: 'browser-1',
      open: false,
    });
    expect(writeText).toHaveBeenCalledWith(url);
    expect(document.body.textContent).not.toContain(url);
    await fireEvent.click(open);
    expect(screen.queryByText(/Your browser didn’t open/)).not.toBeInTheDocument();
    expect(attempts).toBe(2);
    await fireEvent.click(screen.getByRole('button', { name: 'Cancel sign-in' }));
    expect(open).not.toBeInTheDocument();
  });

  it.each(['Cancel sign-in', 'Back'])('cancels a pending browser login with %s', async (action) => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let cancel: () => void;
    mockInvoke((command, args) => {
      if (command === 'sign_in_codex')
        return new Promise((resolve) => (cancel = () => resolve(null)));
      if (command === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(command, args);
    });
    render(App);
    await fireEvent.click((await screen.findByText('Options')).closest('summary')!);
    await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Codex' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Sign in with ChatGPT' }));
    expect(screen.getByText('Waiting for sign-in…')).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: action }));
    expect(mocks.invoke).toHaveBeenCalledWith('cancel_account_sign_in');
    if (action !== 'Back') {
      expect(await screen.findByRole('button', { name: 'Sign in with ChatGPT' })).toBeEnabled();
      await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    }
    expect(await screen.findByRole('group', { name: 'Providers' })).toBeVisible();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    expect(screen.getByRole('button', { name: 'Manage Codex' })).toBeEnabled();
  });

  it('renders quota, total spend, and the 30-day trend from backend data', async () => {
    const { container } = render(App);
    expect(await screen.findByText('Plus')).toBeInTheDocument();
    expect(screen.getByRole('progressbar', { name: 'Session used' })).toHaveAttribute(
      'aria-valuenow',
      '32',
    );
    expect(screen.getByRole('progressbar', { name: 'Weekly used' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Total Spend' })).toBeInTheDocument();
    expect(screen.getByRole('region', { name: 'Usage Trend' })).toBeInTheDocument();
    expect(container.querySelector('.spend-ring__label')).toHaveAttribute(
      'data-tooltip',
      '$3.84 · Estimated locally, so it may be off',
    );
    expect(screen.getByText(`OpenQuota ${import.meta.env.APP_VERSION}`)).toBeInTheDocument();
    expect(container.querySelector('.floating-chrome')).not.toBeInTheDocument();
  });

  it('toggles floating window mode from the footer pin when a tray is available', async () => {
    render(App);
    await screen.findByText('Plus');

    const pin = screen.getByRole('button', { name: 'Keep Window Open' });
    expect(pin).toHaveAttribute('aria-pressed', 'false');
    await fireEvent.click(pin);

    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ windowMode: 'floating' }),
        }),
      ),
    );
    expect(screen.getByRole('button', { name: 'Return to Tray Popup' })).toHaveAttribute(
      'aria-pressed',
      'true',
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Return to Tray Popup' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ windowMode: 'popup' }),
        }),
      ),
    );
  });

  it('provides a native drag surface and hide control in floating window mode', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const userAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
    });
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, windowMode: 'floating' as const },
        });
      if (command === 'get_panel_resize_edge') return new Promise(() => undefined);
      return defaultInvoke(command, args);
    });

    try {
      const { container } = render(App);
      await screen.findByText('Plus');
      const dragSurface = container.querySelector<HTMLElement>('.floating-chrome__drag');
      expect(dragSurface).toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'Hide OpenQuota' })).toBeInTheDocument();
      expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
        'panel-resize-dragger--bottom',
      );

      await fireEvent.pointerDown(dragSurface!, { button: 0 });
      expect(mocks.startDragging).toHaveBeenCalledOnce();
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
    }
  });

  it('refreshes the resize edge after switching from floating window to tray popup', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const userAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
    });
    let appliedMode: AppSettings['windowMode'] = 'floating';
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, windowMode: 'floating' as const },
        });
      if (command === 'save_app_settings') {
        appliedMode = args?.settings?.windowMode ?? appliedMode;
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      }
      if (command === 'get_panel_resize_edge')
        return Promise.resolve(appliedMode === 'floating' ? 'bottom' : 'top');
      return defaultInvoke(command, args);
    });

    try {
      render(App);
      await screen.findByText('Plus');
      expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
        'panel-resize-dragger--bottom',
      );
      await fireEvent.click(screen.getByLabelText('Open options'));
      await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
      await fireEvent.click(screen.getByRole('combobox', { name: 'Window Mode' }));
      await fireEvent.click(screen.getByRole('option', { name: 'Tray Popup' }));

      await waitFor(() =>
        expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
          'panel-resize-dragger--top',
        ),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
    }
  });

  it('renders Claude and Antigravity independently with provider-specific quota formats', async () => {
    const multiProviderSettings = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'claude.session',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
              {
                id: 'claude.extra',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: false,
              },
            ],
          },
          ...settingsState.settings.providers,
          {
            id: 'antigravity',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'antigravity.geminiPro',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
              {
                id: 'antigravity.geminiWeekly',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: { claude: claudeState, codex: codexState, antigravity: antigravityState },
        });
      if (command === 'get_app_settings') return Promise.resolve(multiProviderSettings);
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.resolve(multiProviderSettings);
    });

    render(App);
    expect(await screen.findByRole('heading', { name: 'Claude' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Antigravity' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '$37.50 left' })).toBeInTheDocument();
    expect(screen.getAllByRole('progressbar')).toHaveLength(6);
    expect(
      within(screen.getByRole('region', { name: 'Total Spend' })).getByRole('img', {
        name: 'Only includes Claude and Codex',
      }),
    ).toBeInTheDocument();
  });

  it('renames an observed Claude card from its context menu', async () => {
    const claudeSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              { id: 'claude.session', enabled: true, section: 'alwaysVisible', pinned: true },
            ],
          },
        ],
      },
    };
    const claudeUsage: UsageViewState = { providers: { claude: claudeState } };
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (
        command === 'get_usage_state' ||
        command === 'refresh_usage' ||
        command === 'refresh_provider_usage'
      )
        return Promise.resolve(claudeUsage);
      if (command === 'get_app_settings') return Promise.resolve(claudeSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...claudeSettings,
          settings: args?.settings ?? claudeSettings.settings,
        });
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Claude provider' });
    await fireEvent.contextMenu(provider);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Rename…' }));
    const dialog = screen.getByRole('dialog', { name: 'Rename Card' });
    const input = within(dialog).getByRole('textbox', { name: 'Name' });
    await fireEvent.input(input, { target: { value: 'Personal' } });
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Rename' }));

    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('save_app_settings', {
        expectedSettingsRevision: 0,
        expectedAccountRevision: 0,
        launchAtLoginChanged: false,
        settings: expect.objectContaining({ providerNames: { claude: 'Personal' } }),
      }),
    );
    expect(await screen.findByRole('heading', { name: 'Personal' })).toBeInTheDocument();
    await waitFor(() =>
      expect(screen.getByRole('button', { name: 'Move Personal' })).toHaveFocus(),
    );
    const savesAfterRename = mocks.invoke.mock.calls.filter(
      ([command]) => command === 'save_app_settings',
    ).length;
    await fireEvent.keyDown(document, { key: 'z', ctrlKey: true });
    await Promise.resolve();
    expect(
      mocks.invoke.mock.calls.filter(([command]) => command === 'save_app_settings'),
    ).toHaveLength(savesAfterRename);
  });

  it.each([undefined, 'chooseEmpty', 'signIn'])(
    'links, relinks and removes a Claude profile (setup %s)',
    async (setup) => {
      const fallback = mocks.invoke.getMockImplementation()!;
      const id = 'claude@1234abcd';
      const catalog = structuredClone(providerCatalog);
      const extra = structuredClone(catalog.providers.find((p) => p.id === 'claude')!);
      extra.id = id;
      extra.displayName = 'Claude — Work';
      catalog.providers.push(extra);
      catalog.localProfileIds = [id];
      const settings = structuredClone(settingsState);
      for (const m of extra.metrics) m.id = m.id.replace('claude.', id + '.');
      settings.renamableProviderIds.push(id);
      settings.settings.providers.push({
        id,
        enabled: true,
        detected: true,
        expanded: false,
        metrics: [{ id: id + '.session', enabled: true, section: 'alwaysVisible', pinned: true }],
      });
      settings.settingsRevision++;
      settings.accountRevision++;
      const state = structuredClone(claudeState);
      state.snapshot!.providerId = id;
      if (setup === 'signIn') {
        state.snapshot!.quotas = [];
        state.snapshot!.notices = [
          {
            id: 'waitingForLimits',
            title: 'Waiting for limits',
            message: 'Use Claude Code.',
            tone: 'info',
          },
        ];
      }
      state.source = 'cache';
      const writeText = vi.fn().mockResolvedValue(undefined);
      Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
      const snippet = JSON.stringify({
        statusLine: { type: 'command', command: "'/Apps/quota' claude-statusline" },
      });
      const link = vi
        .fn()
        .mockResolvedValueOnce(null)
        .mockResolvedValueOnce({
          catalog,
          settings,
          usage: { providers: { ...liveState.providers, [id]: state } },
        })
        .mockRejectedValueOnce('Select the same Claude account and organization to reconnect.');
      mockInvoke((cmd, args) => {
        if (cmd === 'claude_statusline_settings') return Promise.resolve(snippet);
        if (cmd === 'launch_claude_profile') return Promise.resolve('launch locally');
        if (cmd === 'link_local_profile') return link(args);
        if (cmd === 'remove_local_profile')
          return Promise.resolve({
            catalog: providerCatalog,
            usage: liveState,
            settings: settingsState,
          });
        return fallback(cmd, args);
      });
      render(App);
      await fireEvent.click((await screen.findByText('Options')).closest('summary')!);
      await fireEvent.click(screen.getByRole('button', { name: 'Accounts' }));
      await fireEvent.click(screen.getByRole('button', { name: 'Add account' }));
      await fireEvent.click(screen.getByRole('button', { name: 'Claude Code' }));
      expect(await screen.findByText(/Limits require Claude Code 2\.1\.80 or later/)).toBeVisible();
      expect(writeText).not.toHaveBeenCalled();
      await fireEvent.click(
        await screen.findByRole('button', { name: 'Copy status line settings' }),
      );
      expect(await screen.findByText('Settings copied')).toBeVisible();
      expect(writeText).toHaveBeenCalledWith(snippet);
      expect(screen.queryByText(/\/Apps\/quota/)).not.toBeInTheDocument();
      const start = () =>
        screen.getByRole('button', {
          name:
            setup === 'signIn'
              ? 'Sign in with Claude Code'
              : setup
                ? 'Choose empty folder…'
                : /Choose Claude Code folder/,
        });
      await fireEvent.click(start());
      expect(link).toHaveBeenCalledWith({
        family: 'claude',
        providerId: null,
        ...(setup ? { setup } : {}),
      });
      await waitFor(() => expect(start()).toBeEnabled());
      await fireEvent.click(start());
      expect(await screen.findByRole('heading', { name: 'Claude — Work' })).toBeVisible();
      if (setup === 'signIn') {
        expect(screen.getByText(/Run the launch command in your terminal/)).toBeVisible();
      }
      expect(link).toHaveBeenCalledTimes(2);
      expect(mocks.invoke).not.toHaveBeenCalledWith('cancel_account_sign_in');
      await fireEvent.click(screen.getByRole('button', { name: 'Copy launch command' }));
      expect(mocks.invoke).toHaveBeenCalledWith('launch_claude_profile', { id, open: false });
      expect(writeText).toHaveBeenLastCalledWith('launch locally');
      await fireEvent.click(screen.getByRole('button', { name: /Relink folder/ }));
      expect(await screen.findByText(/Select the same Claude account/)).toBeVisible();
      expect(link).toHaveBeenLastCalledWith({ family: 'claude', providerId: id });
      expect(screen.queryByText('Sign in again')).not.toBeInTheDocument();
      await fireEvent.click(screen.getByText('Remove account…'));
      expect(screen.getByText(/Claude Code will stay signed in/)).toBeVisible();
      await fireEvent.click(screen.getByRole('button', { name: 'Remove' }));
      expect(await screen.findByRole('heading', { name: 'Accounts' })).toBeVisible();
      expect(mocks.invoke).toHaveBeenCalledWith('remove_local_profile', { providerId: id });
      expect(mocks.invoke).not.toHaveBeenCalledWith('remove_codex_profile', expect.anything());
    },
  );

  it('keeps Claude sign-in active while hidden and allows cancellation and manual setup', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    let cancel!: () => void;
    const login = vi
      .fn()
      .mockImplementationOnce(() => new Promise((resolve) => (cancel = () => resolve(null))))
      .mockRejectedValueOnce('This account is already connected.');
    mockInvoke((cmd, args) => {
      if (cmd === 'claude_statusline_settings') return Promise.resolve('settings');
      if (cmd === 'link_local_profile') return login(args);
      if (cmd === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve(true);
      }
      return fallback(cmd, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole('button', { name }));
    for (const name of ['Accounts', 'Add account', 'Claude Code', 'Sign in with Claude Code'])
      await click(name);
    expect(login).toHaveBeenCalledWith({ family: 'claude', providerId: null, setup: 'signIn' });
    const hidden = mocks.listen.mock.calls.find(([name]) => name === 'main-window-hidden')![1];
    hidden({ payload: undefined });
    expect(await screen.findByText(/Finish signing in to Claude Code/)).toBeVisible();
    expect(screen.queryByRole('button', { name: 'Copy launch command' })).not.toBeInTheDocument();
    await click('Cancel sign-in');
    await click('Sign in with Claude Code');
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'This account is already connected.',
    );
    expect(screen.getByRole('button', { name: 'Choose Claude Code folder…' })).toBeEnabled();
  });

  it('prepares a separate Claude folder only on request and keeps the launch command private', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
    const command = "CLAUDE_CONFIG_DIR='/tmp/private' claude";
    let cancel!: () => void;
    const setup = vi
      .fn()
      .mockResolvedValueOnce(null)
      .mockRejectedValueOnce('Choose an empty folder.')
      .mockImplementation(() => new Promise((resolve) => (cancel = () => resolve(null))));
    mockInvoke((cmd, args) => {
      if (cmd === 'claude_statusline_settings') return Promise.resolve('settings');
      if (cmd === 'link_local_profile') return setup(args);
      if (cmd === 'launch_claude_profile') return Promise.resolve(args?.open ? null : command);
      if (cmd === 'cancel_account_sign_in') {
        cancel();
        return Promise.resolve();
      }
      return fallback(cmd, args);
    });
    render(App);
    await fireEvent.click(await screen.findByLabelText('Open options'));
    const click = async (name: string) =>
      fireEvent.click(await screen.findByRole('button', { name }));
    for (const name of ['Accounts', 'Add account', 'Claude Code']) await click(name);
    expect(setup).not.toHaveBeenCalled();
    await click('Choose empty folder…');
    await click('Choose empty folder…');
    expect(await screen.findByRole('alert')).toHaveTextContent('Choose an empty folder.');
    await click('Create separate profile');
    expect(setup).toHaveBeenLastCalledWith({ family: 'claude', providerId: null, setup: 'create' });
    const prompt = mocks.listen.mock.calls.find(([name]) => name === 'account-login-prompt')![1];
    const ready = { payload: { id: 'attempt', code: null, opened: false, canOpenClaude: true } };
    prompt(ready);
    expect(await screen.findByText(/OpenQuota will connect this profile/)).toBeVisible();
    expect(screen.queryByText(/tmp\/private/)).not.toBeInTheDocument();
    expect(writeText).not.toHaveBeenCalled();
    await click('Open Claude Code');
    expect(mocks.invoke).toHaveBeenCalledWith('launch_claude_profile', {
      id: 'attempt',
      open: true,
    });
    const hidden = mocks.listen.mock.calls.find(([name]) => name === 'main-window-hidden')![1];
    hidden({ payload: undefined });
    expect(await screen.findByText('Waiting for Claude Code…')).toBeVisible();
    await click('Copy launch command');
    expect(writeText).toHaveBeenCalledWith(command);
    expect(screen.queryByText(/tmp\/private/)).not.toBeInTheDocument();
    await click('Cancel setup');
    await screen.findByRole('button', { name: 'Create separate profile' });
    prompt(ready);
    expect(screen.queryByText(/OpenQuota will connect this profile/)).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Choose Claude Code folder…' })).toBeVisible();
  });

  it('renames an observed extra Claude account card', async () => {
    const providerId = 'claude@1234abcd';
    const extraCatalog = structuredClone(providerCatalog);
    const baseDefinition = extraCatalog.providers.find((provider) => provider.id === 'claude')!;
    extraCatalog.providers.push({
      ...baseDefinition,
      id: providerId,
      displayName: 'Claude — Work',
      fallbackEnabled: false,
      metrics: baseDefinition.metrics.map((metric) => ({
        ...metric,
        id: metric.id.replace('claude.', `${providerId}.`),
      })),
    });
    const extraSettings: SettingsViewState = {
      ...settingsState,
      renamableProviderIds: [providerId],
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: providerId,
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: `${providerId}.session`,
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    const extraState: ProviderViewState = {
      ...claudeState,
      snapshot: claudeState.snapshot
        ? { ...claudeState.snapshot, providerId }
        : claudeState.snapshot,
    };
    const usage: UsageViewState = { providers: { [providerId]: extraState } };
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(usage);
      if (command === 'get_app_settings') return Promise.resolve(extraSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...extraSettings,
          settings: args?.settings ?? extraSettings.settings,
        });
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      return Promise.resolve();
    }, extraCatalog);

    render(App);
    const provider = await screen.findByRole('group', { name: 'Claude — Work provider' });
    await fireEvent.contextMenu(provider);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Rename…' }));
    const dialog = screen.getByRole('dialog', { name: 'Rename Card' });
    await fireEvent.input(within(dialog).getByRole('textbox', { name: 'Name' }), {
      target: { value: 'Client' },
    });
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Rename' }));

    expect(await screen.findByRole('heading', { name: 'Client' })).toBeInTheDocument();
    expect(mocks.invoke).toHaveBeenCalledWith('save_app_settings', {
      expectedSettingsRevision: 0,
      expectedAccountRevision: 0,
      launchAtLoginChanged: false,
      settings: expect.objectContaining({ providerNames: { [providerId]: 'Client' } }),
    });
  });

  it('persists Total Spend metric and period choices', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('combobox', { name: 'Total Spend Metric' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Tokens' }));
    await fireEvent.click(screen.getByRole('button', { name: '30 Days' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ totalSpendPeriod: 'last30Days' }),
        }),
      ),
    );
  });

  it('explains unavailable cost and reveals measured tokens for the same period', async () => {
    mockInvoke((command: string, args?: { settings?: SettingsViewState['settings'] }) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: {
            codex: {
              ...codexState,
              snapshot: {
                ...codexState.snapshot!,
                usage: {
                  ...codexState.snapshot!.usage,
                  today: {
                    tokens: 2_100_000,
                    estimatedCostUsd: null,
                    costEstimated: true,
                    estimateComplete: false,
                  },
                },
              },
            },
          },
        });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      return Promise.resolve(liveState);
    });
    render(App);
    const totalSpend = await screen.findByRole('region', { name: 'Total Spend' });
    expect(within(totalSpend).getByText('No cost data for this period')).toBeInTheDocument();
    await fireEvent.click(within(totalSpend).getByRole('combobox', { name: 'Total Spend Metric' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Tokens' }));
    expect(within(totalSpend).getByText('Codex')).toBeInTheDocument();
    expect(within(totalSpend).getByText('2.1')).toBeInTheDocument();
    expect(within(totalSpend).getByText('million')).toBeInTheDocument();
    expect(within(totalSpend).getByText('2.1M')).toBeInTheDocument();
    expect(within(totalSpend).queryByText('No data')).not.toBeInTheDocument();
  });

  it('reveals On Demand metrics without losing their saved order', async () => {
    render(App);
    await screen.findByText('Plus');
    expect(screen.queryByText('$3.84 · 2.1M tokens')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Show more' }));
    expect(screen.getByText('$3.84 · 2.1M tokens')).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('save_app_settings', expect.any(Object)),
    );
  });

  it('keeps neighboring provider values mounted while Codex On Demand morphs', async () => {
    const multiUsage: UsageViewState = {
      providers: { claude: claudeState, codex: codexState },
    };
    const multiSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              { id: 'claude.session', enabled: true, section: 'alwaysVisible', pinned: true },
            ],
          },
          settingsState.settings.providers[0],
        ],
      },
    };
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(multiUsage);
      if (command === 'get_app_settings') return Promise.resolve(multiSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...multiSettings,
          settings: args?.settings ?? multiSettings.settings,
        });
      return Promise.resolve();
    });

    render(App);
    const claude = await screen.findByRole('group', { name: 'Claude provider' });
    const codex = screen.getByRole('group', { name: 'Codex provider' });
    const claudeReading = within(claude).getByText('80% left');

    await fireEvent.click(within(codex).getByRole('button', { name: 'Show more' }));

    expect(claudeReading.isConnected).toBe(true);
    expect(within(claude).getByText('80% left')).toBe(claudeReading);
    expect(claude.closest('.provider-reorder-shell')).toHaveClass(
      'provider-reorder-shell--content-morph',
    );
    expect(codex.closest('.provider-reorder-shell')).toHaveClass(
      'provider-reorder-shell--content-morph',
    );
    for (const metric of claude.querySelectorAll('.metric-context-target')) {
      expect(metric).toHaveClass('metric-context-target--content-morph');
    }
  });

  it('uses the compact caret instead of a labeled On Demand divider', async () => {
    render(App);
    const toggle = await screen.findByRole('button', { name: 'Show more' });
    const providerHeader = screen.getByRole('group', { name: 'Drag Codex to reorder' });
    expect(providerHeader).toHaveAttribute('data-reorder-handle');
    expect(providerHeader.closest('.provider-section')).toHaveAttribute(
      'data-reorder-group',
      'dashboard-providers',
    );
    expect(providerHeader).not.toHaveAttribute('draggable');
    expect(toggle).toHaveAttribute('aria-expanded', 'false');
    expect(toggle).not.toHaveTextContent('On Demand');
    expect(screen.queryByRole('button', { name: 'Status, opens in browser' })).toBeNull();
    await fireEvent.click(toggle);
    expect(screen.getByRole('button', { name: 'Show less' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    await fireEvent.click(screen.getByRole('button', { name: 'Status, opens in browser' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_provider_link', {
      providerId: 'codex',
      linkIndex: 0,
    });
    expect(screen.getByRole('button', { name: 'Dashboard, opens in browser' })).toBeInTheDocument();
  });

  it('shows a failed dashboard lookup without sending a workspace URL from the panel', async () => {
    const fallback = mocks.invoke.getMockImplementation()!;
    mockInvoke((command, args) =>
      command === 'open_provider_link'
        ? Promise.reject('Could not verify the workspace.')
        : fallback(command, args),
    );
    render(App);
    await fireEvent.click(await screen.findByRole('button', { name: 'Show more' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Dashboard, opens in browser' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not verify the workspace.');
    expect(mocks.invoke).toHaveBeenCalledWith('open_provider_link', {
      providerId: 'codex',
      linkIndex: 1,
    });
  });

  it('keeps the expander for a provider whose only expanded content is quick links', async () => {
    const linksOnlySettings = structuredClone(settingsState);
    linksOnlySettings.settings.providers[0].metrics =
      linksOnlySettings.settings.providers[0].metrics.map((metric) =>
        metric.section === 'onDemand' ? { ...metric, enabled: false } : metric,
      );
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(linksOnlySettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...linksOnlySettings,
          settings: args?.settings ?? linksOnlySettings.settings,
        });
      return Promise.resolve();
    });

    render(App);
    const toggle = await screen.findByRole('button', { name: 'Show more' });
    expect(screen.queryByRole('button', { name: 'Status, opens in browser' })).toBeNull();

    await fireEvent.click(toggle);

    expect(screen.getByRole('button', { name: 'Status, opens in browser' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Dashboard, opens in browser' })).toBeInTheDocument();
  });

  it('renders the Total Spend ring as separated rounded SVG sectors', async () => {
    render(App);
    expect(await screen.findByRole('region', { name: 'Total Spend' })).toBeInTheDocument();
    await waitFor(() => expect(document.querySelector('.spend-ring svg')).not.toBeNull());
    const segment = document.querySelector('.spend-ring__segment');
    expect(segment?.tagName).toBe('path');
    expect(segment?.getAttribute('d')).toMatch(/^M .* A .* Q .* Z$/);
    expect(document.querySelector('.spend-ring__track')).toBeNull();
    expect(document.querySelector('.period-switcher__selection')).not.toBeNull();
  });

  it('opens Customize and exposes the two-section metric layout', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Customize' }));
    expect(screen.getByRole('heading', { name: 'Customize' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Customize codex' }));
    expect(screen.getByRole('group', { name: 'Always Visible metrics' })).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'On Demand metrics' })).toBeInTheDocument();
  });

  it('resets one provider through the backend metric catalog', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Customize' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Customize codex' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Reset Codex' }));

    expect(mocks.invoke).toHaveBeenCalledWith('reset_provider_customization', {
      providerId: 'codex',
      expectedSettingsRevision: 0,
      expectedAccountRevision: 0,
    });
  });

  it('enforces the two-pinned-metrics limit in Customize', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Customize' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Customize codex' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Pin Today' }));
    expect(screen.getByText('Up to 2 stars per provider')).toBeInTheDocument();
  });

  it('persists Used/Left changes made directly from a quota row', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('button', { name: '68% left' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({ settings: expect.objectContaining({ usageDisplay: 'used' }) }),
      ),
    );
  });

  it('persists compact density from Settings', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(screen.getByRole('combobox', { name: 'Density' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Compact' }));
    await fireEvent.click(screen.getByRole('combobox', { name: 'Time Format' }));
    await fireEvent.click(screen.getByRole('option', { name: '24-hour' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({ settings: expect.objectContaining({ density: 'compact' }) }),
      ),
    );
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ timeFormat: 'twentyFourHour' }),
        }),
      ),
    );
  });

  it('persists the log level and exposes only the backend-owned log location', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText },
    });
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    await fireEvent.click(screen.getByRole('combobox', { name: 'Log Level' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Debug' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          launchAtLoginChanged: false,
          settings: expect.objectContaining({ logLevel: 'debug' }),
        }),
      ),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Copy Log Path' }));
    await waitFor(() =>
      expect(writeText).toHaveBeenCalledWith('C:\\OpenQuota\\logs\\OpenQuota.log'),
    );
    expect(mocks.invoke).toHaveBeenCalledWith('get_log_path');
    expect(screen.getByRole('status')).toHaveTextContent('Log path copied');

    const headings = screen
      .getAllByRole('heading', { level: 2 })
      .map((heading) => heading.textContent?.trim());
    expect(headings.indexOf('Advanced')).toBeLessThan(headings.indexOf('Updates'));
    expect(headings).not.toContain('Data');
    expect(screen.queryByText('Application Data')).not.toBeInTheDocument();

    await fireEvent.click(
      screen.getByRole('button', {
        name: /Reveal in Finder|Reveal in File Explorer|Open Containing Folder/,
      }),
    );
    expect(mocks.invoke).toHaveBeenCalledWith('open_log_folder');
  });

  it('shows log action failures inside the Advanced card', async () => {
    Object.defineProperty(navigator, 'clipboard', {
      configurable: true,
      value: { writeText: vi.fn().mockResolvedValue(undefined) },
    });
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));

    mocks.invoke.mockRejectedValueOnce(new Error('log path unavailable'));
    await fireEvent.click(screen.getByRole('button', { name: 'Copy Log Path' }));

    expect(await screen.findByRole('alert')).toHaveTextContent(
      "Couldn't copy the log path to the clipboard.",
    );
  });

  it('shows the detected Linux fallback mode in Settings', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          trayAvailable: false,
          platformSummary: 'GNOME · Wayland · standalone window',
        });
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.resolve();
    });
    render(App);
    await screen.findByText('Plus');
    expect(screen.getByRole('button', { name: 'Close OpenQuota' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Keep Window Open' })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Return to Tray Popup' })).not.toBeInTheDocument();
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    expect(screen.getByText('GNOME · Wayland · standalone window')).toBeInTheDocument();
    expect(screen.queryByRole('combobox', { name: 'Window Mode' })).not.toBeInTheDocument();
  });

  it('records a global shortcut and requests notification permission', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const recorder = screen.getByRole('button', { name: 'Record Shortcut' });
    await fireEvent.click(recorder);
    expect(recorder).toHaveAttribute('aria-pressed', 'true');
    await fireEvent.blur(recorder);
    expect(recorder).toHaveAttribute('aria-pressed', 'false');
    await fireEvent.click(recorder);
    expect(await fireEvent.keyDown(recorder, { key: 'Tab' })).toBe(true);
    expect(recorder).toHaveAttribute('aria-pressed', 'false');
    await fireEvent.click(recorder);
    await fireEvent.keyDown(recorder, { key: 'Q', code: 'KeyQ', ctrlKey: true, shiftKey: true });
    await fireEvent.click(screen.getByRole('checkbox', { name: /Almost Out/ }));
    await waitFor(() => {
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ globalShortcut: 'Ctrl+Shift+Q' }),
        }),
      );
      expect(mocks.invoke).toHaveBeenCalledWith('request_notification_permission');
    });
    expect(screen.getByRole('checkbox', { name: /Almost Out/ })).toBeChecked();
  });

  it('confirms a full settings reset without deleting credentials or usage data', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const trigger = screen.getByRole('button', { name: 'Reset All Settings…' });
    trigger.focus();
    await fireEvent.click(trigger);

    const dialog = screen.getByRole('alertdialog', { name: 'Reset All Settings?' });
    expect(dialog).toHaveTextContent(
      'Provider sign-ins, API keys, and usage history stay in place.',
    );
    expect(mocks.invoke).not.toHaveBeenCalledWith('reset_all_settings', expect.anything());
    const cancel = screen.getByRole('button', { name: 'Cancel' });
    await waitFor(() => expect(cancel).toHaveFocus());
    await fireEvent.click(cancel);
    await waitFor(() => expect(trigger).toHaveFocus());

    await fireEvent.click(trigger);
    await fireEvent.click(screen.getByRole('button', { name: 'Reset All' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('reset_all_settings', {
        expectedSettingsRevision: 0,
        expectedAccountRevision: 0,
      }),
    );
    expect(await screen.findByRole('status')).toHaveTextContent('All settings restored');
  });

  it('keeps the reset panel mode when an older mode read finishes late', async () => {
    let resolvePanelMode: ((mode: 'manual') => void) | undefined;
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'reset_all_settings')
        return Promise.resolve({ ...settingsState, settingsRevision: 1 });
      if (command === 'get_panel_height_mode')
        return new Promise<'manual'>((resolve) => (resolvePanelMode = resolve));
      if (command === 'get_panel_resize_edge') return Promise.resolve('top');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.resolve();
    });
    (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    try {
      render(App);
      await screen.findByText('Plus');
      await fireEvent.click(screen.getByLabelText('Open options'));
      await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
      await fireEvent.click(screen.getByRole('button', { name: 'Reset All Settings…' }));
      await fireEvent.click(screen.getByRole('button', { name: 'Reset All' }));
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith('reset_all_settings', {
          expectedSettingsRevision: 0,
          expectedAccountRevision: 0,
        }),
      );
      await screen.findByText('All settings restored');
      resolvePanelMode?.('manual');
      await Promise.resolve();
      expect(screen.getByRole('combobox', { name: 'Panel Height' })).toHaveTextContent('Automatic');
      await waitFor(() =>
        expect(
          mocks.invoke.mock.calls.filter(([command]) => command === 'get_panel_resize_edge').length,
        ).toBeGreaterThanOrEqual(2),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('offers system settings only when enabled notifications are blocked', async () => {
    mockInvoke((command: string, args?: { settings?: SettingsViewState['settings'] }) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          notificationPermission: 'denied',
          settings: {
            ...settingsState.settings,
            notifications: { ...settingsState.settings.notifications, almostOut: true },
          },
        });
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          notificationPermission: 'denied',
          settings: args?.settings ?? settingsState.settings,
        });
      if (command === 'open_notification_settings') return Promise.resolve();
      return Promise.reject(new Error(`unexpected command ${command}`));
    });

    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    expect(screen.getByText('Notifications are blocked')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Open Settings' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_notification_settings');
  });

  it('preserves cached values and exposes a retryable stale refresh error', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: {
            codex: {
              ...codexState,
              source: 'cache',
              stale: true,
              error: 'Could not connect to Codex.',
              errorKind: 'network',
            },
          },
        });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'refresh_provider_usage') return Promise.resolve(liveState);
      return Promise.resolve(liveState);
    });
    render(App);
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not connect to Codex.');
    const outdated = screen.getByText((_, element) =>
      Boolean(element?.classList.contains('status-badge')),
    );
    expect(outdated).toHaveAttribute('data-tooltip', expect.stringMatching(/^Last updated/));
    expect(outdated).toHaveTextContent(/^Outdated\. Last updated/);
    const retry = screen.getByRole('button', { name: 'Retry Codex' });
    retry.focus();
    await fireEvent.click(retry);
    expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' });
    await waitFor(() =>
      expect(screen.getByRole('group', { name: 'Codex provider' })).toHaveFocus(),
    );
  });

  it('supports manual refresh and popup close shortcuts', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh all provider usage' }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('refresh_usage'));
    await fireEvent.keyDown(document, { key: 'Escape' });
    expect(mocks.invoke).toHaveBeenCalledWith('dismiss_main_window');
  });

  it('lets reset details consume Escape before the popup shortcut', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('button', { name: 'Show more' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Rate Limit Resets: 2 available' }));
    await fireEvent.click(screen.getAllByRole('button', { name: /Use reset expiring/ })[0]);

    const cancel = screen.getByRole('button', { name: 'Cancel' });
    await waitFor(() => expect(cancel).toHaveFocus());
    await fireEvent.keyDown(cancel, { key: 'Escape' });

    expect(screen.queryByText('Use this reset?')).not.toBeInTheDocument();
    const dialog = screen.getByRole('dialog', { name: 'Rate Limit Resets details' });
    expect(dialog).toBeVisible();
    const restoredUse = screen.getAllByRole('button', { name: /Use reset expiring/ })[0];
    await waitFor(() => expect(restoredUse).toHaveFocus());
    expect(mocks.invoke).not.toHaveBeenCalledWith('dismiss_main_window');

    await fireEvent.keyDown(restoredUse, { key: 'Escape' });
    expect(
      screen.queryByRole('dialog', { name: 'Rate Limit Resets details' }),
    ).not.toBeInTheDocument();
    expect(mocks.invoke).not.toHaveBeenCalledWith('dismiss_main_window');
  });

  it('refreshes only the provider selected in a context menu', async () => {
    let finishRefresh: ((state: UsageViewState) => void) | undefined;
    const refreshResult = new Promise<UsageViewState>((resolve) => (finishRefresh = resolve));
    const multiProviderState: UsageViewState = {
      providers: { codex: codexState, claude: claudeState },
      lastFullRefreshAt: new Date(Date.now() - 240_000).toISOString(),
    };
    const multiProviderSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        showTotalSpend: false,
        providers: [
          ...settingsState.settings.providers,
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'claude.session',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(multiProviderState);
      if (command === 'get_app_settings') return Promise.resolve(multiProviderSettings);
      if (command === 'refresh_provider_usage') return refreshResult;
      return Promise.resolve();
    });

    render(App);
    await screen.findByRole('group', { name: 'Claude provider' });
    const codex = screen.getByRole('group', { name: 'Codex provider' });
    const claude = screen.getByRole('group', { name: 'Claude provider' });
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
    await fireEvent.contextMenu(codex, {
      clientX: 120,
      clientY: 180,
    });
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Refresh Codex' }));

    expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' });
    expect(within(codex).getByLabelText('Refreshing')).toBeInTheDocument();
    expect(within(claude).queryByLabelText('Refreshing')).not.toBeInTheDocument();
    expect(screen.getByText('Updating…')).toBeInTheDocument();

    finishRefresh?.(multiProviderState);
    await waitFor(() =>
      expect(within(codex).queryByLabelText('Refreshing')).not.toBeInTheDocument(),
    );
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
  });

  it('keeps the full-refresh schedule when a provider refresh fails to start', async () => {
    const state = {
      ...liveState,
      lastFullRefreshAt: new Date(Date.now() - 240_000).toISOString(),
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(state);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'refresh_provider_usage') return Promise.reject(new Error('offline'));
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Codex provider' });
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
    await fireEvent.contextMenu(provider, { clientX: 120, clientY: 180 });
    await fireEvent.click(await screen.findByRole('menuitem', { name: 'Refresh Codex' }));

    expect(await screen.findByText('Codex usage could not be refreshed.')).toBeInTheDocument();
    expect(within(provider).queryByLabelText('Refreshing')).not.toBeInTheDocument();
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
  });

  it('keeps the Claude card structure stable while optional quota data refreshes', async () => {
    let finishRefresh: ((state: UsageViewState) => void) | undefined;
    const refreshResult = new Promise<UsageViewState>((resolve) => (finishRefresh = resolve));
    const initialClaude: ProviderViewState = {
      ...claudeState,
      snapshot: {
        ...claudeState.snapshot!,
        quotas: claudeState.snapshot!.quotas.filter((quota) => quota.id !== 'extra'),
      },
    };
    const initialState: UsageViewState = { providers: { claude: initialClaude } };
    const refreshedState: UsageViewState = { providers: { claude: claudeState } };
    const claudeSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        showTotalSpend: false,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'claude.session',
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
              {
                id: 'claude.extra',
                enabled: true,
                section: 'alwaysVisible',
                pinned: false,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(initialState);
      if (command === 'get_app_settings') return Promise.resolve(claudeSettings);
      if (command === 'refresh_usage') return refreshResult;
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Claude provider' });
    const card = within(provider).getByRole('region', { name: 'Claude usage' });
    const extraRow = within(provider).getByRole('group', { name: 'Extra Usage options' });
    expect(within(extraRow).getByText('No data')).toBeInTheDocument();
    const statusSlot = provider.querySelector('.provider-status-slot');
    expect(statusSlot).toBeInTheDocument();
    expect(statusSlot).not.toHaveClass('active');

    await fireEvent.click(screen.getByRole('button', { name: 'Refresh all provider usage' }));
    expect(await within(provider).findByLabelText('Refreshing')).toBeInTheDocument();
    expect(statusSlot).toHaveClass('active');
    expect(within(provider).getByRole('region', { name: 'Claude usage' })).toBe(card);
    expect(within(provider).getByRole('group', { name: 'Extra Usage options' })).toBe(extraRow);

    finishRefresh?.(refreshedState);
    await waitFor(() => expect(within(extraRow).queryByText('No data')).not.toBeInTheDocument());
    expect(within(provider).getByRole('region', { name: 'Claude usage' })).toBe(card);
    expect(within(provider).getByRole('group', { name: 'Extra Usage options' })).toBe(extraRow);
    expect(statusSlot).not.toHaveClass('active');
  });

  it('keeps provider chrome and card alignment while initial Claude usage is loading', async () => {
    const pendingClaude: ProviderViewState = {
      source: 'none',
      refreshing: true,
      stale: false,
      error: null,
      errorKind: null,
      lastAttemptAt: null,
      snapshot: null,
    };
    const claudeSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        showTotalSpend: false,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'claude.session',
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
              {
                id: 'claude.weekly',
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({ providers: { claude: pendingClaude } });
      if (command === 'get_app_settings') return Promise.resolve(claudeSettings);
      return new Promise(() => undefined);
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Claude provider' });
    const card = within(provider).getByRole('region', { name: 'Claude usage' });

    expect(within(provider).getByRole('heading', { name: 'Claude' })).toBeInTheDocument();
    expect(within(provider).getByLabelText('Refreshing')).toBeInTheDocument();
    expect(card).toHaveClass('provider-card');
    expect(card).toHaveAttribute('aria-busy', 'true');
    const session = within(card).getByRole('group', { name: 'Session options' });
    const weekly = within(card).getByRole('group', { name: 'Weekly options' });
    expect(within(session).getByText('No data')).toBeInTheDocument();
    expect(within(weekly).getByText('No data')).toBeInTheDocument();
    expect(within(card).queryByText('Reading Claude usage…')).toBeNull();
    const toggle = within(card).getByRole('button', { name: 'Show more' });
    expect(within(card).queryByRole('button', { name: 'Status, opens in browser' })).toBeNull();

    await fireEvent.click(toggle);

    expect(
      within(card).getByRole('button', { name: 'Status, opens in browser' }),
    ).toBeInTheDocument();
  });

  it('shows configured metric rows before a provider has produced any state', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve({ providers: {} });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Codex provider' });
    const card = within(provider).getByRole('region', { name: 'Codex usage' });

    expect(within(provider).queryByLabelText('Refreshing')).toBeNull();
    expect(card).not.toHaveAttribute('aria-busy');
    expect(
      within(within(card).getByRole('group', { name: 'Session options' })).getByText('No data'),
    ).toBeInTheDocument();
    expect(
      within(within(card).getByRole('group', { name: 'Weekly options' })).getByText('No data'),
    ).toBeInTheDocument();
  });

  it('keeps a snapshot-less provider error visible alongside its no-data metric rows', async () => {
    const failedCodex: ProviderViewState = {
      source: 'none',
      refreshing: false,
      stale: false,
      error: 'Sign in to Codex to load usage.',
      errorKind: 'authentication',
      lastAttemptAt: new Date().toISOString(),
      snapshot: null,
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({ providers: { codex: failedCodex } });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Codex provider' });
    const card = within(provider).getByRole('region', { name: 'Codex usage' });

    expect(within(provider).getByRole('alert')).toHaveTextContent(
      'Sign in to Codex to load usage.',
    );
    expect(
      within(provider).queryByRole('button', { name: 'Configure Codex' }),
    ).not.toBeInTheDocument();
    expect(within(provider).getByRole('button', { name: 'Retry Codex' })).toBeInTheDocument();
    expect(provider.querySelector('.provider-status-slot')).toHaveClass('active');
    expect(
      within(within(card).getByRole('group', { name: 'Session options' })).getByText('No data'),
    ).toBeInTheDocument();
  });

  it('offers configuration when an API-key provider needs authentication', async () => {
    const definition = providerCatalog.providers.find((provider) => provider.id === 'openrouter')!;
    const failedOpenRouter: ProviderViewState = {
      source: 'none',
      refreshing: false,
      stale: false,
      error: 'Add an OpenRouter API key in Customize to view usage.',
      errorKind: 'authentication',
      lastAttemptAt: new Date().toISOString(),
      snapshot: null,
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({ providers: { openrouter: failedOpenRouter } });
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: {
            ...settingsState.settings,
            providers: [
              {
                id: 'openrouter',
                enabled: true,
                detected: false,
                expanded: false,
                metrics: definition.metrics.map((metric) => ({
                  id: metric.id,
                  enabled: metric.defaultEnabled,
                  section: metric.defaultSection,
                  pinned: metric.defaultPinned,
                })),
              },
            ],
          },
        });
      if (command === 'get_provider_api_key_state')
        return Promise.resolve({ providerId: 'openrouter', status: 'notSet' });
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'OpenRouter provider' });
    await fireEvent.click(within(provider).getByRole('button', { name: 'Configure OpenRouter' }));
    expect(await screen.findByRole('region', { name: 'OpenRouter API Key' })).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole('button', { name: 'Back' })).toHaveFocus());
  });

  it('restores stable provider chrome when a refresh request fails to start', async () => {
    const state = {
      ...liveState,
      lastFullRefreshAt: new Date(Date.now() - 240_000).toISOString(),
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(state);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'refresh_usage') return Promise.reject(new Error('offline'));
      return Promise.resolve();
    });
    render(App);
    const provider = await screen.findByRole('group', { name: 'Codex provider' });
    const card = within(provider).getByRole('region', { name: 'Codex usage' });
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh all provider usage' }));
    await waitFor(() =>
      expect(within(provider).queryByLabelText('Refreshing')).not.toBeInTheDocument(),
    );
    expect(within(provider).getByRole('region', { name: 'Codex usage' })).toBe(card);
    expect(provider.querySelector('.provider-status-slot')).not.toHaveClass('active');
    expect(screen.getByText('OpenQuota could not start a provider refresh.')).toBeInTheDocument();
    expect(screen.getByText('Next update in 1m')).toBeInTheDocument();
  });

  it('shows platform-correct Ctrl shortcuts and handles Ctrl+Q', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByText('Options').closest('summary')!);
    expect(screen.getByText('Ctrl+,')).toBeInTheDocument();
    expect(screen.getByText('Ctrl+Q')).toBeInTheDocument();

    await fireEvent.keyDown(document, { key: 'q', ctrlKey: true });
    expect(mocks.invoke).toHaveBeenCalledWith('quit_app');
  });

  it('closes the custom Options surface after a command like a native menu', async () => {
    render(App);
    await screen.findByText('Plus');
    const summary = screen.getByText('Options').closest('summary')!;
    const menu = summary.closest('details')!;
    await fireEvent.click(summary);
    expect(menu).toHaveAttribute('open');
    await fireEvent.click(screen.getByRole('button', { name: 'Check for Updates…' }));
    expect(menu).not.toHaveAttribute('open');
  });

  it('resets native Options and Share details when the popup is hidden', async () => {
    let emitMainWindowHidden: (() => void) | undefined;
    mocks.listen.mockImplementation(
      (eventName: string, handler: (event: { payload: unknown }) => void) => {
        if (eventName === 'main-window-hidden') {
          emitMainWindowHidden = () => handler({ payload: undefined });
        }
        return Promise.resolve(vi.fn());
      },
    );

    render(App);
    await screen.findByText('Plus');
    const optionsSummary = screen.getByLabelText('Open options');
    const optionsMenu = optionsSummary.closest('details')!;
    await fireEvent.click(optionsSummary);
    const shareSummary = screen.getByText('Share Screenshot').closest('summary')!;
    const shareMenu = shareSummary.closest('details')!;
    await fireEvent.click(shareSummary);
    expect(optionsMenu).toHaveAttribute('open');
    expect(shareMenu).toHaveAttribute('open');
    await waitFor(() =>
      expect(within(shareMenu).getByRole('button', { name: 'Codex' })).toBeInTheDocument(),
    );

    await waitFor(() => expect(emitMainWindowHidden).toBeTypeOf('function'));
    emitMainWindowHidden!();

    await waitFor(() => {
      expect(optionsMenu).not.toHaveAttribute('open');
      expect(shareMenu).not.toHaveAttribute('open');
      expect(within(shareMenu).queryByRole('button')).not.toBeInTheDocument();
    });

    await fireEvent.click(optionsSummary);
    expect(optionsMenu).toHaveAttribute('open');
    expect(shareMenu).not.toHaveAttribute('open');
    await fireEvent.click(shareSummary);
    expect(shareMenu).toHaveAttribute('open');
    await waitFor(() =>
      expect(within(shareMenu).getByRole('button', { name: 'Codex' })).toBeInTheDocument(),
    );
  });

  it('honors Reduce Motion without overriding a manually sized native panel', async () => {
    const originalMatchMedia = window.matchMedia;
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
      if (command === 'get_panel_height_mode') return Promise.resolve('manual');
      return defaultInvoke(command, args);
    });
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true,
      media: '(prefers-reduced-motion: reduce)',
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    });
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    try {
      render(App);
      await waitFor(() => expect(document.documentElement).toHaveAttribute('data-reduced-motion'));
      await screen.findByText('Plus');
      await fireEvent.click(screen.getByLabelText('Open options'));
      await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
      await waitFor(() =>
        expect(screen.getByRole('combobox', { name: 'Panel Height' })).toHaveTextContent('Manual'),
      );
      await fireEvent.click(screen.getByLabelText('Back'));
      mocks.invoke.mockClear();
      await fireEvent.click(screen.getByRole('button', { name: 'Show more' }));
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(mocks.invoke).not.toHaveBeenCalledWith('fit_panel_to_content', expect.anything());
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      window.matchMedia = originalMatchMedia;
    }
  });

  it('lets the app preference reduce animations independently of the system setting', async () => {
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockReturnValue({
      matches: false,
      media: '(prefers-reduced-motion: reduce)',
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    });
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, reduceAnimations: true },
        });
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          settingsRevision: 1,
          settings: args?.settings ?? settingsState.settings,
        });
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      return Promise.resolve();
    });
    try {
      render(App);
      await waitFor(() => expect(document.documentElement).toHaveAttribute('data-reduced-motion'));
      await screen.findByText('Plus');
      await fireEvent.click(screen.getByLabelText('Open options'));
      await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
      const toggle = screen.getByRole('checkbox', { name: 'Reduce Animations' });
      expect(toggle).toBeChecked();
      await fireEvent.click(toggle);
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith(
          'save_app_settings',
          expect.objectContaining({
            settings: expect.objectContaining({ reduceAnimations: false }),
          }),
        ),
      );
      await waitFor(() =>
        expect(document.documentElement).not.toHaveAttribute('data-reduced-motion'),
      );
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });

  it('honors the system motion preference even when bootstrap settings fail', async () => {
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true,
      media: '(prefers-reduced-motion: reduce)',
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    });
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.reject(new Error('settings unavailable'));
      return Promise.resolve();
    });
    try {
      render(App);
      await waitFor(() => expect(document.documentElement).toHaveAttribute('data-reduced-motion'));
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });

  it('suppresses the WebView context menu outside custom menu targets', async () => {
    render(App);
    await screen.findByText('Plus');
    const event = new MouseEvent('contextmenu', { bubbles: true, cancelable: true });
    screen.getByLabelText('OpenQuota usage dashboard').dispatchEvent(event);
    expect(event.defaultPrevented).toBe(true);
  });

  it('keeps native persistence active through synthetic pointer handoff events', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    try {
      render(App);
      const grip = await screen.findByRole('separator', { name: 'Resize panel height' });
      await waitFor(() => expect(grip).toHaveClass('panel-resize-dragger--bottom'));

      await fireEvent.pointerDown(grip, { button: 0 });
      expect(mocks.invoke).toHaveBeenCalledWith('begin_panel_resize');
      await waitFor(() => expect(mocks.startResizeDragging).toHaveBeenCalledWith('South'));
      await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('lock_panel_resize_axis'));
      expect(mocks.invoke).not.toHaveBeenCalledWith('finish_panel_resize');

      await fireEvent.pointerCancel(window);
      await fireEvent.pointerUp(window);
      expect(mocks.invoke).not.toHaveBeenCalledWith('finish_panel_resize');
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('changes panel height mode from Settings Appearance and keeps grip double-click available', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    let persistedHeightMode: PanelHeightMode = 'manual';
    mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
      if (command === 'get_panel_height_mode') return Promise.resolve(persistedHeightMode);
      if (command === 'set_panel_height_automatic') {
        persistedHeightMode = 'automatic';
        return Promise.resolve();
      }
      if (command === 'set_panel_height_manual') {
        persistedHeightMode = 'manual';
        return Promise.resolve();
      }
      return defaultInvoke(command, args);
    });
    try {
      render(App);
      await screen.findByText('Plus');
      await fireEvent.click(screen.getByLabelText('Open options'));
      await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
      const windowMode = screen.getByRole('combobox', { name: 'Window Mode' });
      await fireEvent.click(windowMode);
      await fireEvent.click(screen.getByRole('option', { name: 'Floating Window' }));
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith(
          'save_app_settings',
          expect.objectContaining({
            settings: expect.objectContaining({ windowMode: 'floating' }),
          }),
        ),
      );

      const heightMode = screen.getByRole('combobox', { name: 'Panel Height' });
      await waitFor(() => expect(heightMode).toHaveTextContent('Manual'));

      await fireEvent.click(heightMode);
      await fireEvent.click(screen.getByRole('option', { name: 'Automatic' }));
      expect(mocks.invoke).toHaveBeenCalledWith('set_panel_height_automatic');
      await waitFor(() => expect(heightMode).toHaveTextContent('Automatic'));

      await fireEvent.click(heightMode);
      await fireEvent.click(screen.getByRole('option', { name: 'Manual' }));
      expect(mocks.invoke).toHaveBeenCalledWith('set_panel_height_manual');
      await waitFor(() => expect(heightMode).toHaveTextContent('Manual'));

      await fireEvent.click(screen.getByLabelText('Back'));
      const grip = screen.getByRole('separator', { name: 'Resize panel height' });
      await fireEvent.pointerDown(grip, { button: 0, detail: 1 });
      await fireEvent.pointerDown(grip, { button: 0, detail: 2 });
      await waitFor(() =>
        expect(
          mocks.invoke.mock.calls.filter(([command]) => command === 'set_panel_height_automatic'),
        ).toHaveLength(2),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('opens and dismisses the About panel from Options', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    const trigger = screen.getByRole('button', { name: 'About OpenQuota' });
    await fireEvent.click(trigger);
    expect(screen.getByRole('dialog', { name: 'About OpenQuota' })).toBeInTheDocument();
    const close = screen.getByRole('button', { name: 'Close About' });
    await waitFor(() => expect(close).toHaveFocus());
    expect(close.querySelector('svg')).not.toBeNull();
    expect(close).not.toHaveTextContent('×');
    await fireEvent.keyDown(close, { key: 'Tab' });
    expect(close).toHaveFocus();
    await fireEvent.keyDown(close, { key: 'Escape' });
    expect(screen.queryByRole('dialog', { name: 'About OpenQuota' })).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByLabelText('Open options')).toHaveFocus());
  });

  it('matches provider context-menu and Customize to Settings navigation behavior', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Codex provider' }), {
      clientX: 120,
      clientY: 180,
    });
    expect(screen.getByRole('menuitem', { name: 'Share Screenshot' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Customize…' }));
    expect(screen.getByRole('heading', { name: 'Codex' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Back' }));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Customize' }));
    expect(screen.getByRole('heading', { name: 'Customize' })).toBeInTheDocument();
  });

  it('supports native-like keyboard navigation in dashboard context menus', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Codex provider' }), {
      clientX: 120,
      clientY: 180,
    });
    const hide = screen.getByRole('menuitem', { name: 'Hide Codex' });
    await waitFor(() => expect(hide).toHaveFocus());
    await fireEvent.keyDown(hide, { key: 'ArrowDown' });
    expect(screen.getByRole('menuitem', { name: 'Refresh Codex' })).toHaveFocus();
    await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(document.querySelector('.context-menu')).toBeNull();
  });

  it('does not preselect a context-menu item after a pointer invocation', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Codex provider' }), {
      button: 2,
      clientX: 120,
      clientY: 180,
    });
    const hide = screen.getByRole('menuitem', { name: 'Hide Codex' });
    const menu = hide.closest<HTMLElement>('[role="menu"]');
    if (!menu) throw new Error('Context menu was not rendered.');
    await waitFor(() => expect(menu).toHaveFocus());
    expect(hide).not.toHaveFocus();

    await fireEvent.keyDown(menu, { key: 'ArrowDown' });
    expect(hide).toHaveFocus();
  });

  it('hides a dashboard metric without removing its menu bar star', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Session options' }), {
      clientX: 120,
      clientY: 180,
    });
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Hide' }));

    await waitFor(() => {
      const save = [...mocks.invoke.mock.calls]
        .reverse()
        .find((call: unknown[]) => call[0] === 'save_app_settings');
      const settings = save?.[1]?.settings as AppSettings | undefined;
      const session = settings?.providers
        .find((provider) => provider.id === 'codex')
        ?.metrics.find((metric) => metric.id === 'codex.session');
      expect(session).toMatchObject({ enabled: false, pinned: true });
    });
  });

  it('lets a dropdown consume Escape without navigating away from Settings', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByLabelText('Open options'));
    await fireEvent.click(screen.getByRole('button', { name: 'Settings' }));
    const theme = screen.getByRole('combobox', { name: 'Theme' });

    await fireEvent.keyDown(theme, { key: 'ArrowDown' });
    const menu = screen.getByRole('listbox', { name: 'Theme' });
    await waitFor(() => expect(within(menu).getByRole('option', { selected: true })).toHaveFocus());
    await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });

    expect(screen.queryByRole('listbox', { name: 'Theme' })).not.toBeInTheDocument();
    expect(theme).toHaveFocus();
    expect(screen.getByRole('heading', { name: 'Settings' })).toBeInTheDocument();
  });
});
