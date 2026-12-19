<script lang="ts">
  import { flip } from 'svelte/animate';
  import type { AppSettings, ProviderLayout, UsageViewState } from './types';
  import type { ProviderCatalogIndex } from './metrics';
  import Icon from './Icon.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import AccountKeyForm from './AccountKeyForm.svelte';
  import ClaudeProfileSetup from './ClaudeProfileSetup.svelte';
  import { reorderFlip } from './motion';
  import { pointerReorder } from './pointerReorder';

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
    accounts?: {
      ids: string[];
      add: () => void;
      device: () => void;
      folder: () => void;
      localProfile: () => void;
      workspace: (key: string) => void;
      apiKey: (family: string, key: string) => void;
      consoleLogin: () => void;
      waitingForConsole: boolean;
      cancel: () => void;
      signingIn: boolean;
      pending: boolean;
    };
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
  let adding = $state(false);
  let option = $state<'local' | 'workspace' | 'apiKey' | null>(null);
  let keyFamily = $state('');
  const keyProviders = $derived(
    catalog.providers.filter((p) => catalog.supportsApiKeyConfiguration(p.id)),
  );
  const visible = $derived(
    settings.providers.filter(
      ({ id, detected }) =>
        catalog.provider(id) &&
        (!accounts ||
          ((accounts.ids.includes(id) || (detected && catalog.supportsApiKeyConfiguration(id))) &&
            !viewState.providers[id]?.covered)),
    ),
  );
  function connectionLabel(id: string) {
    const provider = viewState.providers[id];
    const usesKey = catalog.isApiKeyProfile(id) || catalog.supportsApiKeyConfiguration(id);
    if (provider?.errorKind === 'authentication')
      return usesKey ? 'Check API key' : 'Sign-in required';
    if (provider?.error) return 'Needs attention';
    if (usesKey) return catalog.isApiKeyProfile(id) ? 'Saved API key' : 'Default API key';
    if (catalog.isLocalProfile(id)) return 'Claude Code status line';
    if (catalog.isKeyProfile(id))
      return catalog.isBrowserProfile(id) ? 'OpenCode Console' : 'Go API key';
    if (catalog.isBrowserProfile(id)) return 'ChatGPT sign-in';
    return catalog.isConnectedProfile(id) ? 'Connected profile' : 'Auto-detected';
  }
  function setCombined(family: string, checked: boolean) {
    const others = (settings.combinedAccounts ?? []).filter((id) => id !== family);
    onChange({ ...settings, combinedAccounts: checked ? [...others, family] : others });
  }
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
      aria-expanded={adding}
      disabled={accounts.pending}
      onclick={() => {
        adding = !adding;
        option = null;
        keyFamily = '';
      }}
    >
      <Icon name="add" size={18} />
      <span><b>Add account</b></span>
      <Icon name={adding ? 'chevron-up' : 'chevron-down'} size={13} />
    </button>
    {#if adding || accounts.signingIn}
      <button
        class="screen-cross-link account-option"
        type="button"
        disabled={accounts.pending}
        onclick={accounts.add}
      >
        <Icon name="chevron-right" size={13} />
        <span
          ><b>{accounts.signingIn ? 'Waiting for sign-in…' : 'Add Codex account'}</b>
          <small
            >{accounts.waitingForConsole
              ? 'Choose a workspace in OpenCode Console'
              : 'Sign in with ChatGPT in your browser'}</small
          ></span
        >
      </button>
      {#if accounts.signingIn}
        <button class="profile-action" type="button" onclick={accounts.cancel}
          >Cancel sign-in</button
        >
      {:else}
        <div class="sign-in-options">
          <button
            class="profile-action"
            type="button"
            disabled={accounts.pending}
            onclick={accounts.device}>Use device code</button
          >
          <button
            class="profile-action"
            type="button"
            disabled={accounts.pending}
            onclick={accounts.folder}>Use existing folder</button
          >
        </div>
        <button
          type="button"
          class="screen-cross-link account-option"
          disabled={accounts.pending}
          aria-expanded={option === 'local'}
          onclick={() => (option = option === 'local' ? null : 'local')}
        >
          <Icon name={option === 'local' ? 'chevron-down' : 'chevron-right'} size={13} />
          <span><b>Claude Code</b><small>Link a local status line</small></span>
        </button>
        {#if option === 'local'}
          <ClaudeProfileSetup pending={accounts.pending} onChoose={accounts.localProfile} />
        {/if}
        <button
          type="button"
          class="screen-cross-link account-option"
          disabled={accounts.pending}
          aria-expanded={option === 'workspace'}
          onclick={() => (option = option === 'workspace' ? null : 'workspace')}
        >
          <Icon name={option === 'workspace' ? 'chevron-down' : 'chevron-right'} size={13} />
          <span><b>OpenCode Go</b><small>Sign in or use a workspace API key</small></span>
        </button>
        {#if option === 'workspace'}
          <button
            type="button"
            class="profile-action"
            disabled={accounts.pending}
            onclick={accounts.consoleLogin}>Sign in with OpenCode CLI</button
          >
          <AccountKeyForm pending={accounts.pending} onSave={accounts.workspace} />
        {/if}
        {#if keyProviders.length}
          <button
            type="button"
            class="screen-cross-link account-option"
            aria-expanded={option === 'apiKey'}
            disabled={accounts.pending}
            onclick={() => {
              option = option === 'apiKey' ? null : 'apiKey';
              keyFamily = '';
            }}
          >
            <Icon name={option === 'apiKey' ? 'chevron-down' : 'chevron-right'} size={13} />
            <span
              ><b>API key</b><small>{keyProviders.map((p) => p.displayName).join(', ')}</small
              ></span
            >
          </button>
          {#if option === 'apiKey'}
            <div class="key-providers" role="group" aria-label="API key provider">
              {#each keyProviders as provider (provider.id)}
                <button
                  type="button"
                  disabled={accounts.pending}
                  aria-pressed={keyFamily === provider.id}
                  onclick={() => (keyFamily = provider.id)}
                >
                  <ProviderIcon providerId={provider.id} size={14} />
                  {provider.displayName}
                </button>
              {/each}
            </div>
            {#if keyFamily}
              {#key keyFamily}
                <AccountKeyForm
                  provider={catalog.displayName(keyFamily)}
                  pending={accounts.pending}
                  onSave={(value) => accounts?.apiKey(keyFamily, value)}
                />
              {/key}
            {/if}
          {/if}
        {/if}
      {/if}
    {/if}
    {#if !visible.length}
      <p class="empty-accounts">No accounts detected. Add an account or sign in with your CLI.</p>
    {/if}
    {#each catalog.combinableFamilies as family (family)}
      {#if visible.filter((p) => catalog.groupId(p.id) === family).length > 1}
        <label class="combine-accounts">
          <span>Combine {catalog.displayName(family)} accounts</span>
          <input
            type="checkbox"
            checked={settings.combinedAccounts?.includes(family) ?? false}
            onchange={(event) => setCombined(family, event.currentTarget.checked)}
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
        class:inactive={!provider.enabled}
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
        <button class="provider-list-main" type="button" onclick={() => onOpen(provider.id)}
          ><ProviderIcon providerId={provider.id} /><span
            ><b title={name}>{name}</b><small
              >{accounts ? connectionLabel(provider.id) : `${metricCount} metrics`}</small
            ></span
          ></button
        >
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
          aria-label={`${accounts ? 'Manage' : 'Customize'} ${controlName}`}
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
  .combine-accounts {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 10px;
    font-size: 12px;
    cursor: pointer;
  }
  .add-account {
    margin: 0 0 8px;
    color: var(--meter-fill);
  }
  .account-option {
    margin: 0 0 6px;
  }
  .key-providers {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 6px;
    margin: 0 6px 10px;
  }
  .key-providers button {
    display: flex;
    align-items: center;
    gap: 6px;
    border: 1px solid var(--separator);
    border-radius: 6px;
    background: var(--card);
    color: var(--text);
    padding: 7px;
    font-size: 12px;
  }
  .key-providers button:hover,
  .key-providers button[aria-pressed='true'] {
    border-color: var(--meter-fill);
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
  .sign-in-options {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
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
