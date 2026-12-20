<script lang="ts">
  import { onDestroy } from 'svelte';
  import { flip } from 'svelte/animate';
  import type { ProviderCatalogIndex } from './metrics';
  import type {
    AppSettings,
    MetricLayout,
    MetricSection,
    ProviderLayout,
    ProviderViewState,
  } from './types';
  import Icon from './Icon.svelte';
  import ProviderApiKeySection from './ProviderApiKeySection.svelte';
  import ProviderNameSection from './ProviderNameSection.svelte';
  import AccountKeyForm from './AccountKeyForm.svelte';
  import ClaudeProfileLaunch from './ClaudeProfileLaunch.svelte';
  import { reorderFlip } from './motion';
  import { pointerReorder } from './pointerReorder';
  import { canRenameProvider } from './providerNames';

  interface Props {
    settings: AppSettings;
    providerId: string;
    accountView?: boolean;
    accountState?: ProviderViewState;
    suggestedName?: string;
    catalog: ProviderCatalogIndex;
    renamableProviderIds: string[];
    onChange: (settings: AppSettings) => void;
    onNameChange: (settings: AppSettings) => void;
    onRemove?: () => void;
    onReplaceKey?: (key: string) => Promise<boolean>;
    onConsole?: () => void;
    pending?: boolean;
    onReconnect?: () => void;
    onRelink?: () => void;
    onCode?: () => void;
    cancelSignIn?: () => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    reducedMotion: boolean;
  }
  let {
    settings,
    providerId,
    accountView = false,
    accountState,
    suggestedName,
    catalog,
    renamableProviderIds,
    onChange,
    onNameChange,
    onRemove,
    onReplaceKey,
    onConsole,
    pending = false,
    onReconnect,
    onRelink,
    onCode,
    cancelSignIn,
    onReorderStart,
    onReorderEnd,
    reducedMotion,
  }: Props = $props();
  const metricDefinition = (id: string) => catalog.metric(id);
  const defaultName = $derived(suggestedName ?? catalog.displayName(providerId));
  const organization = $derived(catalog.isOrganizationProfile(providerId));
  const keyProvider = $derived(
    catalog.isApiKeyProfile(providerId)
      ? catalog.displayName(catalog.groupId(providerId))
      : undefined,
  );
  const displayName = $derived(
    catalog.hideAccountNames
      ? defaultName
      : settings.providerNames[providerId]?.trim() || defaultName,
  );
  let message = $state('');
  let editingKey = $state(false);
  let messageKind = $state<'success' | 'denied'>('success');
  let messageTimer: ReturnType<typeof setTimeout> | undefined;
  onDestroy(() => {
    if (messageTimer) clearTimeout(messageTimer);
  });
  const provider = $derived(settings.providers.find((item) => item.id === providerId));
  const historyOwner = $derived(
    settings.providers.find((item) => item.id === catalog.groupId(providerId)),
  );
  const rows = $derived(provider ? catalog.customizableMetrics(provider, settings) : []);
  const accountGroup = $derived(`customize-metrics:${providerId}`);
  const historyGroup = $derived(`${accountGroup}:history`);
  const sharedNote = $derived(
    `Applies to all ${catalog.displayName(catalog.groupId(providerId))} accounts on this device.`,
  );

  // A section with only one kind of row is still a drop target for the other kind.
  function emptyGroup(metrics: MetricLayout[]) {
    if (!catalog.sharedFamilies.has(catalog.groupId(providerId))) return;
    if (!metrics.some((m) => catalog.isSharedMetric(m.id))) return historyGroup;
    if (metrics.every((m) => catalog.isSharedMetric(m.id))) return accountGroup;
  }

  function metricOwner(id: string) {
    return catalog.isSharedMetric(id) ? historyOwner : provider;
  }

  function updateProvider(next: ProviderLayout) {
    onChange({
      ...settings,
      providers: settings.providers.map((item) => (item.id === next.id ? next : item)),
    });
  }
  function updateMetric(metric: MetricLayout) {
    const owner = metricOwner(metric.id);
    if (!owner) return;
    updateProvider({
      ...owner,
      metrics: owner.metrics.map((item) => (item.id === metric.id ? metric : item)),
    });
  }
  function togglePin(metric: MetricLayout, button: HTMLButtonElement) {
    if (!provider || !metricDefinition(metric.id)?.pinnable) return;
    if (!metric.pinned && provider.metrics.filter((item) => item.pinned).length >= 2) {
      showMessage('Up to 2 stars per provider', 'denied');
      if (!reducedMotion) {
        button.animate?.(
          [
            { transform: 'translateX(0)' },
            { transform: 'translateX(5px)' },
            { transform: 'translateX(-5px)' },
            { transform: 'translateX(5px)' },
            { transform: 'translateX(-5px)' },
            { transform: 'translateX(5px)' },
            { transform: 'translateX(0)' },
          ],
          { duration: 400, delay: 100 },
        );
      }
      return;
    }
    showMessage(metric.pinned ? 'Removed from menu bar' : 'Starred for menu bar', 'success');
    updateMetric({ ...metric, pinned: !metric.pinned });
  }
  function showMessage(text: string, kind: 'success' | 'denied') {
    message = text;
    messageKind = kind;
    if (messageTimer) clearTimeout(messageTimer);
    messageTimer = setTimeout(() => (message = ''), 2500);
  }
  function reorder(source: MetricLayout, targetId: string) {
    const owner = metricOwner(source.id);
    if (!owner || source.id === targetId) return;
    const metrics = [...owner.metrics];
    const from = metrics.findIndex((metric) => metric.id === source.id);
    if (from < 0) return;
    let to = metrics.findIndex((metric) => metric.id === targetId);
    const section = targetId.startsWith('section:')
      ? (targetId.slice(8) as MetricSection)
      : metrics[to]?.section;
    if (!section) return;
    metrics.splice(from, 1);
    if (to < 0) to = section === 'alwaysVisible' ? 0 : metrics.length;
    metrics.splice(to, 0, { ...source, section });
    updateProvider({ ...owner, metrics });
  }
</script>

{#if provider}
  <section class="screen customize-detail" aria-label={`Customize ${displayName}`}>
    {#if accountView}
      <div class="account-state">
        <div>
          <b>Enabled</b>
          <small
            >{catalog.connectionLabel(
              provider.id,
              provider.enabled ? accountState : undefined,
            )}</small
          >
        </div>
        <label class="switch">
          <input
            type="checkbox"
            disabled={pending}
            aria-label={`Enable ${displayName}`}
            checked={provider.enabled}
            onchange={(event) =>
              updateProvider({ ...provider, enabled: event.currentTarget.checked })}
          /><span></span>
        </label>
      </div>
      {#if provider.enabled && accountState?.error && !catalog.hideAccountNames}
        <p class="account-error" role="status">{accountState.error}</p>
      {/if}
    {/if}
    {#if canRenameProvider(provider.id, renamableProviderIds)}
      <ProviderNameSection {settings} {provider} {defaultName} onChange={onNameChange} />
    {/if}
    {#if onRemove}
      <div class="profile-connection">
        {#if accountView && !provider.enabled}
          <span>Disabled</span>
        {:else if onRelink}
          <button class="reconnect" type="button" onclick={onRelink} disabled={pending}
            >{catalog.usesCredentialFile(provider.id) ? 'Relink file…' : 'Relink folder…'}</button
          >
        {:else if onReconnect}
          <button class="reconnect" type="button" onclick={cancelSignIn ?? onReconnect}
            >{cancelSignIn ? 'Cancel sign-in' : 'Sign in again'}</button
          >
          {#if onCode && !cancelSignIn}
            <button class="reconnect" type="button" onclick={onCode}
              >{catalog.usesGoogleSignIn(provider.id)
                ? 'Use a sign-in code'
                : 'Use device code'}</button
            >
          {/if}
        {:else if onConsole && (!onReplaceKey || cancelSignIn)}
          <button class="reconnect" type="button" onclick={cancelSignIn ?? onConsole}
            >{cancelSignIn ? 'Cancel sign-in' : 'Sign in again'}</button
          >
        {:else if onReplaceKey}
          <button
            class="reconnect"
            type="button"
            disabled={pending}
            aria-expanded={editingKey}
            onclick={() => (editingKey = !editingKey)}
          >
            {editingKey
              ? 'Cancel'
              : organization
                ? 'Replace token…'
                : keyProvider
                  ? 'Replace API key…'
                  : 'Replace Go key…'}
          </button>
        {:else}
          <span>Connected profile</span>
        {/if}
        <button type="button" disabled={pending || !!cancelSignIn} onclick={onRemove}
          >Remove account…</button
        >
      </div>
      {#if onRelink && (!accountView || provider.enabled)}
        <p class="local-help">
          {#if catalog.usesCredentialFile(provider.id)}
            Choose a credentials file for the same account and team.
          {:else if catalog.usesProfileFolder(provider.id)}
            To renew access, sign in again with this profile. Relink only the same account.
          {:else}
            Run this command to reopen the profile in Claude Code. Relink a folder only for the same
            account and organization.
            <ClaudeProfileLaunch id={provider.id} disabled={pending} />
          {/if}
        </p>
      {/if}
      {#if editingKey && onReplaceKey && !cancelSignIn && (!accountView || provider.enabled)}
        <AccountKeyForm
          provider={keyProvider}
          {organization}
          {pending}
          replace
          onSave={async (key) => {
            if (await onReplaceKey?.(key)) {
              editingKey = false;
              showMessage(
                organization ? 'Token updated' : keyProvider ? 'API key updated' : 'Go key updated',
                'success',
              );
            }
          }}
        />
        {#if onConsole}
          <button class="reconnect" type="button" disabled={pending} onclick={onConsole}
            >Switch to OpenCode sign-in</button
          >
          <small
            >Choose the same workspace. Signing in replaces the saved key and keeps your layout.</small
          >
        {/if}
      {/if}
    {/if}
    {#each ['alwaysVisible', 'onDemand'] as section (section)}
      {@const sectionMetrics = rows.filter((metric) => metric.section === section)}
      <div
        class="metric-section"
        role="group"
        aria-label={section === 'alwaysVisible' ? 'Always Visible metrics' : 'On Demand metrics'}
      >
        <h2>{section === 'alwaysVisible' ? 'Always Visible' : 'On Demand'}</h2>
        <div
          class="metric-list"
          role="list"
          data-reorder-group={emptyGroup(sectionMetrics)}
          data-reorder-id={`section:${section}`}
        >
          {#if sectionMetrics.length === 0}
            <div
              class="empty-drop-zone"
              role="listitem"
              data-reorder-group={accountGroup}
              data-reorder-id={`section:${section}`}
            >
              Drag metrics here
            </div>
          {/if}
          {#each sectionMetrics as metric (metric.id)}
            {@const group = catalog.isSharedMetric(metric.id) ? historyGroup : accountGroup}
            <div
              role="listitem"
              class:disabled={!metric.enabled}
              class="customize-metric-row"
              data-reorder-group={group}
              data-reorder-id={metric.id}
              use:pointerReorder={{
                id: metric.id,
                group,
                label: metricDefinition(metric.id)?.label ?? metric.id,
                gripOnly: true,
                touchGripOnly: true,
                onReorder: (targetId) => reorder(metric, targetId),
                onStart: onReorderStart,
                onEnd: onReorderEnd,
              }}
              animate:flip={reorderFlip(reducedMotion)}
            >
              <span
                class="reorder-grip"
                data-reorder-handle
                data-reorder-touch-handle
                role="button"
                tabindex="0"
                aria-label={`Move ${metricDefinition(metric.id)?.label ?? metric.id}`}
                aria-describedby="reorder-instructions"
                aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                ><Icon name="grip-lines" size={16} strokeWidth={2} /></span
              >
              <span class="customize-metric-name"
                >{metricDefinition(metric.id)?.label ?? metric.id}</span
              >
              <span class="customize-metric-pin-slot">
                {#if catalog.isSharedMetric(metric.id) && !metric.pinned}
                  <span
                    class="history-info"
                    role="img"
                    data-tooltip={sharedNote}
                    aria-label={sharedNote}
                  >
                    <Icon name="about" size={13} strokeWidth={1.9} />
                  </span>
                {:else if metricDefinition(metric.id)?.pinnable}<button
                    class:pinned={metric.pinned}
                    class="pin-button"
                    type="button"
                    aria-label={`${metric.pinned ? 'Unpin' : 'Pin'} ${metricDefinition(metric.id)?.label}`}
                    onclick={(event) => togglePin(metric, event.currentTarget)}
                    ><Icon
                      name={metric.pinned ? 'star-filled' : 'star'}
                      size={15}
                      strokeWidth={1.7}
                    /></button
                  >{/if}
              </span>
              <label class="switch"
                ><input
                  aria-label={`Show ${metricDefinition(metric.id)?.label ?? metric.id}`}
                  type="checkbox"
                  checked={metric.enabled}
                  onchange={(event) =>
                    updateMetric({
                      ...metric,
                      enabled: event.currentTarget.checked,
                    })}
                /><span></span></label
              >
            </div>
          {/each}
        </div>
      </div>
    {/each}
    {#if catalog.supportsApiKeyConfiguration(provider.id)}
      <ProviderApiKeySection providerId={provider.id} providerName={displayName} />
    {/if}
    {#if message}
      <div class:denied={messageKind === 'denied'} class="customization-pill" role="status">
        <Icon
          name={messageKind === 'denied' ? 'about' : 'check'}
          size={15}
          strokeWidth={2.2}
        />{message}
      </div>
    {/if}
  </section>
{/if}

<style>
  .account-state {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 12px;
    padding: 10px 12px;
    border-radius: 12px;
    background: var(--card);
    font-size: 13px;
  }
  .account-state small {
    display: block;
    margin-top: 2px;
    font-size: 11px;
    color: var(--secondary);
  }
  .account-error {
    margin: 0 8px 12px;
    overflow-wrap: anywhere;
    color: var(--warning);
    font-size: 12px;
  }
  .local-help {
    margin: 0 10px 10px;
    color: var(--secondary);
    font-size: 11px;
    line-height: 1.4;
  }
  .metric-list:has(.history-info) {
    overflow: visible;
  }
  .profile-connection {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    margin: 0 8px 16px;
    font-size: 12px;
    color: var(--secondary);
  }
  .profile-connection button {
    border: 0;
    padding: 4px 0;
    background: transparent;
    color: var(--error);
    font: inherit;
    font-weight: 500;
  }
  .profile-connection .reconnect {
    color: var(--meter-fill);
  }
  .profile-connection button:hover {
    text-decoration: underline;
  }
  :global {
    .customize-metric-row {
      display: flex;
      min-height: 42px;
      align-items: center;
      gap: 10px;
      padding: 9px 12px;
      border-top: 1px solid var(--separator);
    }

    .customize-metric-row:first-child {
      border-top: 0;
    }

    .customize-metric-row.disabled {
      opacity: 0.55;
    }

    .customize-metric-row > label {
      display: flex;
      min-width: 0;
      flex: 1;
      align-items: center;
      gap: 5px;
      font-size: 12px;
    }

    .pin-button.pinned {
      color: var(--meter-fill);
    }

    .metric-section {
      margin-top: 0;
      margin-bottom: 14px;
    }

    .customize-metric-name {
      min-width: 0;
      flex: 1;
      overflow: hidden;
      font-size: 13px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .customize-metric-pin-slot {
      display: grid;
      width: 25px;
      height: 25px;
      flex: 0 0 25px;
      place-items: center;
    }

    .customize-metric-row > .switch {
      display: block;
      flex: 0 0 28px;
    }

    .empty-drop-zone {
      display: grid;
      height: 30px;
      margin: 8px;
      border: 1px dashed var(--separator);
      border-radius: 8px;
      color: var(--tertiary);
      font-size: 10px;
      place-items: center;
    }

    .customization-pill {
      position: sticky;
      bottom: 8px;
      z-index: 20;
      display: flex;
      width: max-content;
      max-width: calc(100% - 16px);
      align-items: center;
      gap: 6px;
      margin: 8px auto 0;
      padding: 7px 10px;
      border: 1px solid var(--separator);
      border-radius: 999px;
      color: var(--text);
      background: color-mix(in srgb, var(--tray) 96%, transparent);
      box-shadow: 0 8px 22px rgba(0, 0, 0, 0.22);
      font-size: 10px;
      animation: detail-in var(--motion-spring) both;
    }

    .customization-pill .symbol-icon {
      color: #34c759;
    }

    .customization-pill.denied {
      color: var(--warning);
      animation: detail-in var(--motion-spring) both;
    }

    .customization-pill.denied .symbol-icon {
      color: var(--warning);
    }
  }
</style>
