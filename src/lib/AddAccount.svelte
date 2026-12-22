<script module lang="ts">
  export type AccountMethod =
    | 'cliLogin'
    | 'githubDevice'
    | 'grokDevice'
    | 'googleCode'
    | 'browser'
    | 'device'
    | 'folder'
    | 'localProfile'
    | 'claudeLogin'
    | 'claudeSetup'
    | 'claudeCreate'
    | 'credentialFile'
    | 'workspace'
    | 'apiKey'
    | 'console'
    | 'organization'
    | 'github';
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';
  import { listCopilotLogins, type LoginPrompt } from './backend';
  import type { ProviderCatalogIndex } from './metrics';
  import ProviderIcon from './ProviderIcon.svelte';
  import Icon from './Icon.svelte';
  import AccountKeyForm from './AccountKeyForm.svelte';
  import ClaudeProfileSetup from './ClaudeProfileSetup.svelte';

  let {
    catalog,
    providerId,
    onSelect,
    onConnect,
    onEdit,
    pending,
    signingIn,
    claudeSetup,
    loginInstructions,
    onCancel,
  }: {
    catalog: ProviderCatalogIndex;
    providerId: string | null;
    onSelect: (id: string) => void;
    onConnect: (method: AccountMethod, id?: string, key?: string, name?: string) => void;
    onEdit: () => void;
    pending: boolean;
    signingIn: boolean;
    claudeSetup: { prompt: LoginPrompt | null } | null;
    loginInstructions: Snippet;
    onCancel: () => void;
  } = $props();

  let organization = $state(false);
  const choices = $derived([
    { id: 'codex', name: 'Codex', hint: 'ChatGPT, device code or folder' },
    { id: 'claude', name: 'Claude Code', hint: 'Browser sign-in or local profile' },
    { id: 'opencode', name: 'OpenCode Go', hint: 'Console or workspace API key' },
    ...catalog.googleSignInFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: 'Google sign-in',
    })),
    ...catalog.profileFolderFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: catalog.usesCliSignIn(id)
        ? catalog.supportsDeviceCode(id)
          ? 'Browser, device code or folder'
          : 'Browser or profile folder'
        : 'Profile folder',
    })),
    ...catalog.githubCliFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: catalog.usesCliSignIn(id)
        ? 'GitHub, CLI or organization billing'
        : 'GitHub CLI or organization billing',
    })),
    ...catalog.credentialFileFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: 'Browser or CLI credentials file',
    })),
    ...catalog.providers
      .filter((p) => catalog.supportsApiKeyConfiguration(p.id))
      .map((p) => ({ id: p.id, name: p.displayName, hint: 'API key' })),
  ]);
  const selected = $derived(choices.find((choice) => choice.id === providerId));
</script>

{#snippet method(label: string, connect: () => void, browser = false)}
  <button
    class="account-action"
    class:primary={browser}
    type="button"
    disabled={pending}
    onclick={connect}
  >
    {label}
    <Icon name={browser ? 'external-link' : 'chevron-right'} size={13} />
  </button>
{/snippet}

<section class="screen add-account" aria-label="Add account">
  {#if !selected}
    <h2 class="account-group-title">Choose a provider</h2>
    <div class="account-actions" role="group" aria-label="Providers">
      {#each choices as choice (choice.id)}
        <button
          type="button"
          class="account-action choice"
          data-account-choice={choice.id}
          disabled={pending}
          aria-label={choice.name}
          aria-describedby={`method-${choice.id}`}
          onclick={() => {
            organization = false;
            onSelect(choice.id);
          }}
        >
          <ProviderIcon providerId={choice.id} size={19} />
          <span><b>{choice.name}</b><small id={`method-${choice.id}`}>{choice.hint}</small></span>
          <Icon name="chevron-right" size={13} strokeWidth={2.2} />
        </button>
      {/each}
    </div>
  {:else}
    <h2 class="provider-heading">
      <ProviderIcon providerId={selected.id} size={20} />{selected.name}
    </h2>
    {#if selected.id === 'claude' && (!signingIn || claudeSetup)}
      <ClaudeProfileSetup
        {pending}
        {signingIn}
        setupPrompt={claudeSetup?.prompt ?? null}
        {onCancel}
        onSignIn={() => onConnect('claudeLogin', 'claude')}
        onSetup={() => onConnect('claudeSetup', 'claude')}
        onCreate={() => onConnect('claudeCreate', 'claude')}
        onChoose={() => onConnect('localProfile', 'claude')}
      />
    {:else if signingIn}
      <p class="account-note" role="status" aria-live="polite">
        {selected.id === 'opencode'
          ? 'Choose a workspace in OpenCode Console.'
          : selected.id === 'claude'
            ? 'Finish signing in to Claude Code in your browser.'
            : 'Waiting for sign-in…'}
      </p>
      {@render loginInstructions()}
      <div class="account-actions">
        <button class="account-action" type="button" onclick={onCancel}>Cancel sign-in</button>
      </div>
    {:else if selected.id === 'codex'}
      <div class="account-actions">
        {@render method('Sign in with ChatGPT', () => onConnect('browser'), true)}
        {#if catalog.supportsDeviceCode(selected.id)}
          {@render method('Use device code', () => onConnect('device'))}
        {/if}
        {@render method('Use existing folder', () => onConnect('folder'))}
      </div>
      <p class="account-note">Your terminal keeps its current ChatGPT login.</p>
    {:else if catalog.usesGoogleSignIn(selected.id)}
      <div class="account-actions">
        {@render method('Sign in with Google', () => onConnect('cliLogin', selected?.id), true)}
        {@render method('Use a sign-in code', () => onConnect('googleCode', selected?.id))}
      </div>
      <p class="account-note">Requires Antigravity CLI 1.6.1 or later.</p>
    {:else if catalog.usesProfileFolder(selected.id)}
      <div class="account-actions">
        {#if catalog.usesCliSignIn(selected.id)}
          {@render method(
            `Sign in with ${selected.name}`,
            () => onConnect('cliLogin', selected?.id),
            true,
          )}
          {#if catalog.supportsDeviceCode(selected.id)}
            {@render method('Use device code', () => onConnect('grokDevice', selected?.id))}
          {/if}
        {/if}
        {@render method(pending ? 'Checking…' : `Choose ${selected.name} folder…`, () =>
          onConnect('localProfile', selected?.id),
        )}
      </div>
      {#if selected.id === 'grok'}
        <p class="account-note">
          Both sign-in methods authorize Grok CLI. Device codes work without the CLI installed. For
          local history, choose the account’s <code>GROK_HOME</code> folder.
        </p>
      {:else}
        <p class="account-note">
          Sign in for limits and usage history, or choose a profile created with
          <code>cursor --user-data-dir</code>. Your editor stays signed in.
        </p>
      {/if}
    {:else if catalog.usesCredentialFile(selected.id)}
      <div class="account-actions">
        {@render method('Sign in with Devin', () => onConnect('cliLogin', selected?.id), true)}
        {@render method(pending ? 'Checking…' : 'Choose credentials file…', () =>
          onConnect('credentialFile'),
        )}
      </div>
      <p class="account-note">Your terminal keeps its current Devin login.</p>
    {:else if catalog.usesGitHubCli(selected.id)}
      {#if organization}
        <h3 class="account-group-title">Organization billing</h3>
        <AccountKeyForm
          {pending}
          {onEdit}
          organization
          onSave={(token, login) => onConnect('organization', undefined, token, login)}
        />
      {:else}
        {#if catalog.usesCliSignIn(selected.id)}
          <div class="account-actions">
            {@render method(
              'Sign in with GitHub',
              () => onConnect('githubDevice', selected?.id),
              true,
            )}
            <details>
              <summary class="account-action"
                >Use GitHub Enterprise<Icon name="chevron-down" size={13} /></summary
              >
              <form
                class="account-actions enterprise"
                oninput={onEdit}
                onsubmit={(event) => {
                  event.preventDefault();
                  const host = String(new FormData(event.currentTarget).get('host') ?? '').trim();
                  if (host && !pending) onConnect('githubDevice', selected?.id, host);
                }}
              >
                <input
                  name="host"
                  placeholder="company.ghe.com"
                  aria-label="Enterprise hostname"
                  autocomplete="off"
                  autocapitalize="none"
                  spellcheck="false"
                  maxlength="71"
                  required
                  disabled={pending}
                />
                <button class="account-action primary" type="submit" disabled={pending}
                  >Sign in with Enterprise <Icon name="external-link" size={13} /></button
                >
              </form>
            </details>
          </div>
        {/if}
        <h3 class="account-group-title">GitHub CLI</h3>
        <form
          class="account-actions"
          oninput={onEdit}
          onsubmit={(event) => {
            event.preventDefault();
            const login = String(new FormData(event.currentTarget).get('login') ?? '').trim();
            if (login && !pending) onConnect('github', login);
          }}
        >
          {#if !catalog.hideAccountNames}
            {#await listCopilotLogins() then logins}
              {#if logins.length}
                <div class="account-actions logins" role="group" aria-label="GitHub CLI accounts">
                  {#each logins as login (login)}
                    {@render method(login, () => onConnect('github', login))}
                  {/each}
                </div>
              {/if}
            {/await}
          {/if}
          <input
            name="login"
            placeholder="GitHub username"
            aria-label="GitHub username"
            autocomplete="off"
            autocapitalize="none"
            spellcheck="false"
            maxlength="172"
            required
            disabled={pending}
          />
          <button class="account-action primary" type="submit" disabled={pending}
            >{pending ? 'Checking…' : 'Connect'}</button
          >
        </form>
        <p class="account-note">
          Use a signed-in username or <code>username@company.ghe.com</code>. Your active login stays
          the same.
        </p>
      {/if}
      <div class="account-actions billing">
        {@render method(organization ? 'Use GitHub CLI' : 'Organization billing', () => {
          organization = !organization;
          onEdit();
        })}
      </div>
    {:else if selected.id === 'opencode'}
      <div class="account-actions">
        {@render method('Sign in with OpenCode', () => onConnect('console'), true)}
      </div>
      <p class="account-note">Choose one workspace per connection.</p>
      <h3 class="account-group-title">Workspace API key</h3>
      <AccountKeyForm
        {pending}
        {onEdit}
        allowName={!catalog.hideAccountNames}
        onSave={(key, name) => onConnect('workspace', undefined, key, name)}
      />
    {:else}
      <AccountKeyForm
        {pending}
        {onEdit}
        allowName={!catalog.hideAccountNames}
        provider={selected.name}
        onSave={(key, name) => onConnect('apiKey', selected?.id, key, name)}
      />
    {/if}
  {/if}
</section>

<style>
  .provider-heading {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 2px 8px 12px;
    font-size: 14px;
    font-weight: 600;
  }
  h3,
  .billing {
    margin-top: 14px;
  }
  .provider-heading + h3 {
    margin-top: 0;
  }
  .choice > span {
    display: grid;
    flex: 1;
    gap: 1px;
    min-width: 0;
  }
  .choice b {
    font-size: 14px;
    font-weight: 600;
  }
  .choice small {
    color: var(--secondary);
    font-size: 11px;
    line-height: 15px;
  }
  :global(:root[data-density='compact']) .choice b {
    font-size: 13px;
  }
  :global(:root[data-density='compact']) .choice small {
    font-size: 10px;
  }
  summary {
    list-style: none;
  }
  summary::-webkit-details-marker {
    display: none;
  }
  details[open] summary :global(.symbol-icon) {
    transform: rotate(180deg);
  }
  .enterprise,
  .logins {
    border-radius: 0;
    background: transparent;
  }
  .account-note[role='status'] {
    margin: 0 8px 10px;
  }
</style>
