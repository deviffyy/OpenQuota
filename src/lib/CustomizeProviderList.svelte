<script lang="ts">
  import { flip } from 'svelte/animate';
  import type { AppSettings, ProviderLayout, UsageViewState } from './types';
  import type { ProviderCatalogIndex } from './metrics';
  import Icon from './Icon.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import { reorderFlip } from './motion';
  import { pointerReorder } from './pointerReorder';

  interface Props {
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    onOpen: (providerId: string) => void;
    onChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onSettings: () => void;
    reducedMotion: boolean;
    accounts?: {
      ids: string[];
      usage: UsageViewState;
      add: () => void;
      folder: () => void;
      cancel: () => void;
      signingIn: boolean;
      pending: boolean;
    };
  }
  let {
    settings,
    catalog,
    onOpen,
    onChange,
    onReorderStart,
    onReorderEnd,
    onSettings,
    reducedMotion,
    accounts,
  }: Props = $props();
  const visible = $derived(
    settings.providers.filter(
      ({ id }) =>
        catalog.provider(id) &&
        (!accounts || (accounts.ids.includes(id) && !accounts.usage.providers[id]?.covered)),
    ),
  );
  function connectionLabel(id: string) {
    const provider = accounts?.usage.providers[id];
    if (provider?.errorKind === 'authentication') return 'Sign-in required';
    if (provider?.error) return 'Needs attention';
    if (catalog.isBrowserProfile(id)) return 'ChatGPT sign-in';
    return catalog.isConnectedProfile(id) ? 'Connected profile' : 'Auto-detected';
  }
  const providerDisplayName = (id: string) => catalog.displayName(id, settings.providerNames);
  function updateProvider(provider: ProviderLayout) {
    onChange({
      ...settings,
      providers: settings.providers.map((item) => (item.id === provider.id ? provider : item)),
    });
  }
  function reorder(draggedId: string, targetId: string) {
    if (draggedId === targetId) return;
    const enabled = settings.providers.filter((provider) => provider.enabled);
    const from = enabled.findIndex((provider) => provider.id === draggedId);
    const to = enabled.findIndex((provider) => provider.id === targetId);
    if (from < 0 || to < 0) return;
    const [provider] = enabled.splice(from, 1);
    enabled.splice(to, 0, provider);
    onChange({
      ...settings,
      providers: [...enabled, ...settings.providers.filter((provider) => !provider.enabled)],
    });
  }
</script>

<section class="screen customize-screen" aria-label={accounts ? 'Accounts' : 'Customize'}>
  {#if accounts}
    <button
      class="screen-cross-link add-account"
      type="button"
      disabled={accounts.pending}
      onclick={accounts.add}
    >
      <Icon name="add" size={18} />
      <span
        ><b>{accounts.signingIn ? 'Waiting for sign-in…' : 'Add Codex account'}</b>
        <small>Sign in with ChatGPT in your browser</small></span
      >
      <Icon name="chevron-right" size={13} strokeWidth={2.2} />
    </button>
    {#if accounts.signingIn}
      <button class="profile-action" type="button" onclick={accounts.cancel}>Cancel sign-in</button>
    {:else}
      <button
        class="profile-action"
        type="button"
        disabled={accounts.pending}
        onclick={accounts.folder}>Use an existing profile folder…</button
      >
    {/if}
    {#if !visible.length}
      <p class="empty-accounts">
        No accounts detected. Sign in with Claude Code or Codex, or add a Codex profile.
      </p>
    {/if}
  {/if}
  <div class="customize-list" role="list">
    {#each visible as provider (provider.id)}
      {@const metricCount = provider.metrics.filter(
        (metric) => !catalog.isSharedMetric(metric.id),
      ).length}
      <div
        role="listitem"
        class:inactive={!provider.enabled}
        class="provider-list-row"
        data-reorder-group={provider.enabled ? 'customize-providers' : undefined}
        data-reorder-id={provider.enabled ? provider.id : undefined}
        use:pointerReorder={{
          id: provider.id,
          group: 'customize-providers',
          label: providerDisplayName(provider.id),
          disabled: !provider.enabled,
          gripOnly: true,
          touchGripOnly: true,
          onReorder: (targetId) => reorder(provider.id, targetId),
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
          tabindex={provider.enabled ? 0 : undefined}
          aria-label={`Move ${providerDisplayName(provider.id)}`}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          ><Icon name="grip-lines" size={16} strokeWidth={2} /></span
        >
        <button class="provider-list-main" type="button" onclick={() => onOpen(provider.id)}
          ><ProviderIcon providerId={provider.id} /><span
            ><b>{providerDisplayName(provider.id)}</b><small
              >{accounts ? connectionLabel(provider.id) : `${metricCount} metrics`}</small
            ></span
          ></button
        >
        <label class="switch"
          ><input
            aria-label={`Enable ${accounts ? providerDisplayName(provider.id) : provider.id}`}
            type="checkbox"
            checked={provider.enabled}
            onchange={(event) =>
              updateProvider({ ...provider, enabled: event.currentTarget.checked })}
          /><span></span></label
        >
        <button
          class="chevron"
          type="button"
          aria-label={accounts
            ? `Manage ${providerDisplayName(provider.id)}`
            : `Customize ${provider.id}`}
          onclick={() => onOpen(provider.id)}
          ><Icon name="chevron-right" size={13} strokeWidth={2.2} /></button
        >
      </div>
    {/each}
  </div>
  {#if !accounts}
    <button class="screen-cross-link" type="button" aria-label="Settings" onclick={onSettings}>
      <Icon name="gear" size={17} />
      <span><b>Settings</b><small>Notifications, appearance and more</small></span>
      <Icon name="chevron-right" size={13} strokeWidth={2.2} />
    </button>
  {/if}
</section>

<style>
  .add-account {
    margin: 0;
    color: var(--meter-fill);
  }
  .profile-action {
    display: block;
    background: transparent;
    color: var(--secondary);
    border: 0;
    font: inherit;
    font-size: 12px;
    padding: 8px 0;
    margin: 0 auto 6px;
  }
  .profile-action:hover {
    text-decoration: underline;
  }
  .add-account:disabled {
    opacity: 0.65;
  }
  .empty-accounts {
    color: var(--secondary);
    margin: 18px 12px;
    text-align: center;
    font-size: 13px;
  }
  .provider-list-main b {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  :global {
    .provider-list-row {
      display: flex;
      min-height: 52px;
      align-items: center;
      gap: 5px;
      padding: 5px 7px;
      border-top: 1px solid var(--separator);
    }

    .provider-list-row:first-child {
      border-top: 0;
    }

    .provider-list-row.inactive {
      opacity: 0.55;
    }

    .reorder-grip {
      position: relative;
      color: var(--tertiary);
      cursor: grab;
      font-size: 16px;
    }

    .reorder-grip::after {
      position: absolute;
      inset: -10px -8px;
      content: '';
    }

    .provider-list-main {
      display: flex;
      min-width: 0;
      flex: 1;
      align-items: center;
      flex-direction: row;
      gap: 10px;
      padding: 4px;
      border: 0;
      color: var(--text);
      background: none;
      text-align: left;
    }

    .provider-list-main > span {
      display: flex;
      min-width: 0;
      flex-direction: column;
    }

    .provider-list-main b {
      font-size: 13px;
    }

    .provider-list-main small {
      color: var(--secondary);
      font-size: 9px;
    }

    .provider-list-row {
      min-height: 42px;
      gap: 10px;
      padding: 9px 12px;
      border-top-color: var(--separator);
    }

    .provider-list-row > .provider-icon {
      color: var(--text);
    }

    .provider-list-main b {
      font-size: 14px;
      font-weight: 600;
    }

    .provider-list-main small {
      font-size: 11px;
    }

    .switch input {
      position: absolute;
    }

    .switch span {
      width: 28px;
      height: 16px;
    }

    .chevron {
      font-size: 18px;
    }
  }
</style>
