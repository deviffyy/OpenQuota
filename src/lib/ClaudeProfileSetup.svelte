<script lang="ts">
  import { onMount } from 'svelte';
  import { claudeStatuslineSettings, type LoginPrompt } from './backend';
  import Icon from './Icon.svelte';
  import ClaudeProfileLaunch from './ClaudeProfileLaunch.svelte';
  import { desktopPlatform } from './platform';

  let {
    pending,
    signingIn,
    setupPrompt,
    onSignIn,
    onSetup,
    onCreate,
    onChoose,
    onCancel,
  }: {
    pending: boolean;
    signingIn: boolean;
    setupPrompt: LoginPrompt | null;
    onSignIn: () => void;
    onSetup: () => void;
    onCreate: () => void;
    onChoose: () => void;
    onCancel: () => void;
  } = $props();
  let settings = $state('');
  let copied = $state(false);
  let failed = $state(false);
  let error = $state('');

  onMount(() => {
    void claudeStatuslineSettings()
      .then((value) => (settings = value))
      .catch(() => (failed = true));
  });

  async function copy() {
    error = '';
    try {
      await navigator.clipboard.writeText(settings);
      copied = true;
    } catch {
      error = 'Could not copy to the clipboard. Try again.';
    }
  }
</script>

{#if signingIn}
  {#if setupPrompt}
    <p class="account-note" role="status">
      {setupPrompt.canOpenClaude
        ? 'Open Claude Code'
        : 'Run the command in ' +
          (desktopPlatform() === 'windows' ? 'PowerShell' : 'your terminal')} and sign in there. OpenQuota
      will connect this profile when the status line runs.
    </p>
    <ClaudeProfileLaunch id={setupPrompt.id} canOpen={setupPrompt.canOpenClaude} />
  {:else}
    <p class="account-note" role="status">Preparing profile…</p>
  {/if}
  <div class="account-actions">
    <button class="account-action" type="button" onclick={onCancel}>Cancel setup</button>
  </div>
{:else}
  {#if !failed}
    <div class="account-actions">
      <button
        class="account-action primary"
        type="button"
        disabled={!settings || pending}
        onclick={onSignIn}
      >
        Sign in with Claude Code <Icon name="external-link" size={13} />
      </button>
    </div>
    <p class="account-note">
      Claude Code 2.1.268 or later opens your browser and keeps your usual login separate.
    </p>
    <h3 class="account-group-title">Manual setup</h3>
    <div class="account-actions">
      <button
        class="account-action"
        type="button"
        disabled={!settings || pending}
        onclick={onCreate}
      >
        Create separate profile <Icon name="chevron-right" size={13} />
      </button>
      <button
        class="account-action"
        type="button"
        disabled={!settings || pending}
        onclick={onSetup}
      >
        Choose empty folder… <Icon name="chevron-right" size={13} />
      </button>
    </div>
    <p class="account-note">
      Limits require Claude Code 2.1.80 or later. A new profile gets its own folder and status line.
    </p>
  {/if}
  <h3 class="account-group-title">Existing profile</h3>
  <div class="account-actions">
    {#if !failed}
      <button class="account-action" type="button" disabled={!settings || pending} onclick={copy}>
        {copied ? 'Settings copied' : 'Copy status line settings'}
        {#if copied}<Icon name="check" size={13} />{/if}
      </button>
    {/if}
    <button class="account-action" type="button" disabled={pending} onclick={onChoose}>
      Choose Claude Code folder… <Icon name="chevron-right" size={13} />
    </button>
  </div>
  {#if error}<p class="account-note" role="alert">{error}</p>{/if}
  <p class="account-note">
    Add the status line to the profile’s <code>settings.json</code> and restart Claude Code.
  </p>
  {#if failed}
    <p class="account-note" role="status">
      Use the full path to OpenQuota followed by <code>claude-statusline</code>.
    </p>
  {/if}
{/if}

<style>
  h3 {
    margin-top: 14px;
  }
  p[role='status'] {
    margin-bottom: 10px;
  }
</style>
