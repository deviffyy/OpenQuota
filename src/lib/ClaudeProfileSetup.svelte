<script lang="ts">
  import { onMount } from 'svelte';
  import { claudeStatuslineSettings, type LoginPrompt } from './backend';
  import ClaudeProfileLaunch from './ClaudeProfileLaunch.svelte';
  import { desktopPlatform } from './platform';

  let {
    pending,
    signingIn,
    setupPrompt,
    onSetup,
    onChoose,
    onCancel,
  }: {
    pending: boolean;
    signingIn: boolean;
    setupPrompt: LoginPrompt | null;
    onSetup: () => void;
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

<div class="local-help">
  {#if signingIn}
    {#if setupPrompt}
      <p role="status">
        Profile ready. {setupPrompt.canOpenClaude
          ? 'Open Claude Code'
          : 'Run the command in ' +
            (desktopPlatform() === 'windows' ? 'PowerShell' : 'your terminal')} and sign in there. OpenQuota
        will connect this profile when the status line runs.
      </p>
      <ClaudeProfileLaunch id={setupPrompt.id} canOpen={setupPrompt.canOpenClaude} />
    {:else}
      <p role="status">Preparing profile…</p>
    {/if}
    <button type="button" onclick={onCancel}>Cancel setup</button>
  {:else}
    {#if !failed}
      <p>
        Limits require Claude Code 2.1.80 or later. For a new login, choose an empty folder.
        OpenQuota creates <code>settings.json</code> there with the status line.
      </p>
      <button type="button" class="primary" disabled={!settings || pending} onclick={onSetup}>
        Set up new profile…
      </button>
    {/if}
    <p>
      Already signed in? Add the status line to that profile’s <code>settings.json</code>
      and restart Claude Code.
    </p>
    {#if failed}
      <p role="status">
        Use the full path to OpenQuota followed by <code>claude-statusline</code>.
      </p>
    {:else}
      <button type="button" disabled={!settings || pending} onclick={copy}>
        {copied ? 'Settings copied' : 'Copy status line settings'}
      </button>
    {/if}
    {#if error}<p role="alert">{error}</p>{/if}
    <button type="button" disabled={pending} onclick={onChoose}>Choose Claude Code folder…</button>
  {/if}
</div>

<style>
  .local-help {
    margin: 4px 10px 8px;
    color: var(--secondary);
  }
  p {
    margin: 4px 0;
    font-size: 11px;
    line-height: 1.45;
  }
  code {
    color: var(--text);
    user-select: text;
    overflow-wrap: anywhere;
  }
  button {
    display: block;
    width: 100%;
    padding: 7px 0;
    font-size: 12px;
    color: var(--secondary);
  }
  .primary {
    margin: 8px 0 14px;
    font-weight: 600;
    border-radius: 9px;
    background: color-mix(in srgb, var(--meter-fill) 12%, var(--card));
  }
  .primary,
  button:last-child {
    color: var(--meter-fill);
  }
  button:hover {
    color: var(--text);
  }
</style>
