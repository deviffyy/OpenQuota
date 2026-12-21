<script lang="ts">
  import { flip } from 'svelte/animate';
  import type { AppSettings, ProviderLayout, UsageViewState } from './types';
  import type { ProviderCatalogIndex } from './metrics';
  import Icon from './Icon.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import { reorderFlip } from './motion';
  import { pointerReorder } from './pointerReorder';
  import { withCombinedAccounts } from './combinedAccounts';

  interface Props {
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    viewState: UsageViewState;
    onOpen: (providerId: string) => void;
    onChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onSettings: () => void;
    reducedMotion: boolean;
    accounts?: string[];
  }
  let {
    settings,
    catalog,
    viewState,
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
      ({ id, detected }) =>
        catalog.provider(id) &&
        (!accounts ||
          ((accounts.includes(id) ||
            catalog.isConnectedProfile(id) ||
            (detected &&
              (catalog.usesGoogleSignIn(id) ||
                catalog.usesGitHubCli(id) ||
                catalog.usesCredentialFile(id) ||
                catalog.usesProfileFolder(id) ||
                catalog.supportsApiKeyConfiguration(id)))) &&
            !viewState.providers[id]?.covered)),
    ),
  );
  function updateProvider(provider: ProviderLayout) {
    onChange({
      ...settings,
      providers: settings.providers.map((item) => (item.id === provider.id ? provider : item)),
    });
  }
  function reorder(draggedId: string, targetId: string) {
    if (draggedId === targetId) return;
    const enabled = (accounts ? visible : settings.providers).filter(
      (provider) => provider.enabled,
    );
    const from = enabled.findIndex((provider) => provider.id === draggedId);
    const to = enabled.findIndex((provider) => provider.id === targetId);
    if (from < 0 || to < 0) return;
    const [provider] = enabled.splice(from, 1);
    enabled.splice(to, 0, provider);
    // The Accounts list is filtered. Move only its active rows through their original slots.
    let index = 0;
    onChange({
      ...settings,
      providers: accounts
        ? settings.providers.map((item) => (enabled.includes(item) ? enabled[index++] : item))
        : [...enabled, ...settings.providers.filter((item) => !item.enabled)],
    });
  }
</script>

<section class="screen customize-screen" aria-label={accounts ? 'Accounts' : 'Customize'}>
  {#if accounts}
    {#if !visible.length}
      <p class="empty-accounts">No accounts yet. Choose + to add one or sign in with your CLI.</p>
    {/if}
    {#each catalog.combinableFamilies as family (family)}
      {#if visible.filter((p) => catalog.groupId(p.id) === family).length > 1}
        <label class="combine-accounts">
          <Icon name="layers" size={15} />
          <span>Combine {catalog.displayName(family)} accounts</span>
          <input
            type="checkbox"
            checked={settings.combinedAccounts?.includes(family) ?? false}
            onchange={(event) =>
              onChange(withCombinedAccounts(settings, family, event.currentTarget.checked))}
          />
        </label>
      {/if}
    {/each}
  {/if}
  <div class="customize-list" role="list">
    {#each visible as provider (provider.id)}
      {@const name = catalog.accountTitle(provider.id, viewState, settings.providerNames).name}
      {@const controlName =
        accounts || catalog.isConnectedProfile(provider.id) ? name : provider.id}
      {@const metricCount = catalog.customizableMetrics(provider, settings).length}
      <div
        role="listitem"
        class:inactive={!provider.enabled && !accounts}
        class="provider-list-row"
        data-reorder-group={provider.enabled ? 'customize-providers' : undefined}
        data-reorder-id={provider.enabled ? provider.id : undefined}
        use:pointerReorder={{
          id: provider.id,
          group: 'customize-providers',
          label: name,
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
          aria-label={`Move ${name}`}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          ><Icon name="grip-lines" size={16} strokeWidth={2} /></span
        >
        <button
          class="provider-list-main"
          type="button"
          aria-label={accounts ? `Manage ${controlName}` : undefined}
          aria-describedby={accounts
            ? `connection-${provider.id}${provider.enabled ? '' : ` disabled-${provider.id}`}`
            : undefined}
          onclick={() => onOpen(provider.id)}
        >
          <ProviderIcon providerId={provider.id} />
          <span>
            <b title={name}>{name}</b>
            {#if accounts}
              <small id={`connection-${provider.id}`}
                >{catalog.connectionLabel(
                  provider.id,
                  provider.enabled ? viewState.providers[provider.id] : undefined,
                )}</small
              >
            {:else}
              <small>{metricCount} metrics</small>
            {/if}
          </span>
          {#if accounts}
            {#if !provider.enabled}<span id={`disabled-${provider.id}`} class="disabled-label"
                >Disabled</span
              >{/if}
            <Icon name="chevron-right" size={13} strokeWidth={2.2} />
          {/if}
        </button>
        {#if !accounts}
          <label class="switch"
            ><input
              aria-label={`Enable ${controlName}`}
              type="checkbox"
              checked={provider.enabled}
              onchange={(event) =>
                updateProvider({ ...provider, enabled: event.currentTarget.checked })}
            /><span></span></label
          >
          <button
            class="chevron"
            type="button"
            aria-label={`Customize ${controlName}`}
            onclick={() => onOpen(provider.id)}
            ><Icon name="chevron-right" size={13} strokeWidth={2.2} /></button
          >
        {/if}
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
  .combine-accounts {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 10px;
    font-size: 12px;
    cursor: pointer;
  }
  .combine-accounts > span,
  .provider-list-main > span:first-of-type {
    flex: 1;
  }
  .provider-list-main .disabled-label {
    flex: none;
    padding: 2px 6px;
    font-size: 10px;
    font-weight: 500;
    color: var(--secondary);
    background: color-mix(in srgb, var(--text) 8%, transparent);
    border-radius: 20px;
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
