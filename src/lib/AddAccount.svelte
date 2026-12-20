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
    | 'claudeSetup'
    | 'credentialFile'
    | 'workspace'
    | 'apiKey'
    | 'console'
    | 'organization'
    | 'github';
</script>

<script lang="ts">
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
    setupPrompt,
    onCancel,
  }: {
    catalog: ProviderCatalogIndex;
    providerId: string | null;
    onSelect: (id: string) => void;
    onConnect: (method: AccountMethod, id?: string, key?: string, name?: string) => void;
    onEdit: () => void;
    pending: boolean;
    signingIn: boolean;
    setupPrompt: LoginPrompt | null;
    onCancel: () => void;
  } = $props();

  let organization = $state(false);
  const choices = $derived([
    { id: 'codex', name: 'Codex', hint: 'ChatGPT, device code or folder' },
    { id: 'claude', name: 'Claude Code', hint: 'New or existing local profile' },
    { id: 'opencode', name: 'OpenCode Go', hint: 'Console or workspace API key' },
    ...catalog.googleSignInFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: 'Google sign-in',
    })),
    ...catalog.profileFolderFamilies.map((id) => ({
      id,
      name: catalog.displayName(id),
      hint: catalog.usesCliSignIn(id) ? 'Browser or profile folder' : 'Profile folder',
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

<section class="screen add-account" aria-label="Add account">
  {#if !selected}
    <p>Choose a provider</p>
    <div class="customize-list" role="group" aria-label="Providers">
      {#each choices as choice (choice.id)}
        <button
          type="button"
          class="choice"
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
    <h2><ProviderIcon providerId={selected.id} size={22} />{selected.name}</h2>
    {#if selected.id === 'claude'}
      <ClaudeProfileSetup
        {pending}
        {signingIn}
        {setupPrompt}
        {onCancel}
        onSetup={() => onConnect('claudeSetup', 'claude')}
        onChoose={() => onConnect('localProfile', 'claude')}
      />
    {:else if signingIn}
      <p role="status" aria-live="polite">
        {selected.id === 'opencode'
          ? 'Choose a workspace in OpenCode Console.'
          : 'Waiting for sign-in…'}
      </p>
      <button class="action" type="button" onclick={onCancel}>Cancel sign-in</button>
    {:else if selected.id === 'codex'}
      <p>Connect a separate login without changing the one in your terminal.</p>
      <button
        type="button"
        class="action primary"
        disabled={pending}
        onclick={() => onConnect('browser')}>Sign in with ChatGPT</button
      >
      <div class="customize-list">
        {#if catalog.supportsDeviceCode(selected.id)}
          <button
            class="choice"
            type="button"
            disabled={pending}
            onclick={() => onConnect('device')}
            >Use device code <Icon name="chevron-right" size={13} /></button
          >
        {/if}
        <button class="choice" type="button" disabled={pending} onclick={() => onConnect('folder')}
          >Use existing folder <Icon name="chevron-right" size={13} /></button
        >
      </div>
    {:else if catalog.usesGoogleSignIn(selected.id)}
      <p>
        Use Antigravity CLI 1.6.1 or later to sign in separately. Refresh this account manually to
        check its limits.
      </p>
      <button
        type="button"
        class="action primary"
        disabled={pending}
        onclick={() => onConnect('cliLogin', selected?.id)}>Sign in with Google</button
      >
      <button
        class="choice"
        type="button"
        disabled={pending}
        onclick={() => onConnect('googleCode', selected?.id)}>Use a sign-in code</button
      >
    {:else if catalog.usesProfileFolder(selected.id)}
      {#if selected.id === 'grok'}
        <p>
          Sign in with the installed CLI or use a device code without installing it. Both use Grok
          CLI authorization. For local history, choose the account’s <code>GROK_HOME</code>
          folder.
        </p>
      {:else}
        <p>
          Sign in separately for quota and usage history, or choose a profile created with
          <code>cursor --user-data-dir</code>. Your editor stays signed in.
        </p>
      {/if}
      {#if catalog.usesCliSignIn(selected.id)}
        <button
          class="action primary"
          type="button"
          disabled={pending}
          onclick={() => onConnect('cliLogin', selected?.id)}>Sign in with {selected.name}</button
        >
        {#if catalog.supportsDeviceCode(selected.id)}
          <button
            type="button"
            class="choice"
            disabled={pending}
            onclick={() => onConnect('grokDevice', selected?.id)}>Use device code</button
          >
        {/if}
      {/if}
      <button
        class={catalog.usesCliSignIn(selected.id) ? 'choice' : 'action primary'}
        type="button"
        disabled={pending}
        onclick={() => onConnect('localProfile', selected?.id)}
        >{pending ? 'Checking…' : `Choose ${selected.name} folder…`}</button
      >
    {:else if catalog.usesCredentialFile(selected.id)}
      <p>Sign in with Devin in your browser. Your terminal keeps its current account.</p>
      <button
        class="action primary"
        type="button"
        disabled={pending}
        onclick={() => onConnect('cliLogin', selected?.id)}>Sign in with Devin</button
      >
      <button
        class="choice"
        type="button"
        disabled={pending}
        onclick={() => onConnect('credentialFile')}
        >{pending ? 'Checking…' : 'Choose credentials file…'}
        <Icon name="chevron-right" size={13} /></button
      >
    {:else if catalog.usesGitHubCli(selected.id)}
      {#if organization}
        <p>See monthly Copilot credits and spend for your organization.</p>
        <AccountKeyForm
          {pending}
          {onEdit}
          organization
          onSave={(token, login) => onConnect('organization', undefined, token, login)}
        />
      {:else}
        {#if catalog.usesCliSignIn(selected.id)}
          <button
            class="action primary"
            type="button"
            disabled={pending}
            onclick={() => onConnect('githubDevice', selected?.id)}>Sign in with GitHub</button
          >
          <details>
            <summary>Use GitHub Enterprise</summary>
            <form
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
              <button class="action" type="submit" disabled={pending}
                >Sign in with Enterprise</button
              >
            </form>
          </details>
        {/if}
        {#if !catalog.hideAccountNames}
          {#await listCopilotLogins() then logins}
            {#if logins.length}
              <p>Choose a GitHub CLI account. Your active login stays the same.</p>
              <div class="customize-list" role="group" aria-label="GitHub CLI accounts">
                {#each logins as login (login)}
                  <button
                    type="button"
                    class="choice"
                    disabled={pending}
                    onclick={() => onConnect('github', login)}
                  >
                    <span class="login">{login}</span><Icon name="chevron-right" size={13} />
                  </button>
                {/each}
              </div>
            {/if}
          {/await}
        {/if}
        <p>Enter a signed-in GitHub CLI username or <code>username@company.ghe.com</code>.</p>
        <form
          oninput={onEdit}
          onsubmit={(event) => {
            event.preventDefault();
            const login = String(new FormData(event.currentTarget).get('login') ?? '').trim();
            if (login && !pending) onConnect('github', login);
          }}
        >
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
          <button class="action primary" type="submit" disabled={pending}
            >{pending ? 'Checking…' : 'Connect'}</button
          >
        </form>
      {/if}
      <button
        type="button"
        class="action"
        disabled={pending}
        onclick={() => {
          organization = !organization;
          onEdit();
        }}>{organization ? 'Use GitHub CLI' : 'Organization billing'}</button
      >
    {:else if selected.id === 'opencode'}
      <p>Choose one workspace per connection.</p>
      <button
        class="action primary"
        type="button"
        disabled={pending}
        onclick={() => onConnect('console')}>Sign in with OpenCode</button
      >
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
  .add-account p {
    margin: 2px 6px 12px;
    color: var(--secondary);
    font-size: 12px;
    line-height: 1.45;
  }
  h2 {
    display: flex;
    align-items: center;
    gap: 9px;
    font-size: 15px;
    margin: 8px 6px 10px;
  }
  details {
    margin: 0 6px 12px;
    font-size: 12px;
    color: var(--secondary);
  }
  summary {
    cursor: pointer;
    padding: 4px 0;
  }
  form input {
    width: 100%;
    padding: 9px 12px;
    border: 1px solid var(--separator);
    border-radius: 9px;
    color: var(--text);
    background: var(--card);
    margin-bottom: 8px;
  }
  .choice,
  .action {
    width: 100%;
    padding: 10px 12px;
    border: 0;
    background: none;
    color: var(--text);
    font-size: 13px;
    font-weight: 500;
  }
  .choice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 11px;
    text-align: left;
  }
  .login {
    overflow-wrap: anywhere;
  }
  .choice + .choice {
    border-top: 1px solid var(--separator);
  }
  .choice > span {
    display: grid;
    flex: 1;
    gap: 2px;
  }
  .choice b {
    font-weight: 600;
  }
  .choice small {
    font-size: 11px;
    color: var(--secondary);
    font-weight: 400;
  }
  .action {
    background: var(--card);
    border-radius: 9px;
    margin-bottom: 12px;
  }
  .action.primary {
    color: var(--meter-fill);
    font-weight: 600;
    background: color-mix(in srgb, var(--meter-fill) 12%, var(--card));
  }
  button:not(:disabled):hover {
    background: color-mix(in srgb, var(--text) 7%, var(--card));
  }
  button:disabled {
    opacity: 0.6;
  }
</style>
