<script lang="ts">
  import { onMount } from 'svelte';
  import { claudeStatuslineSettings, initializeClaudeProfile } from './backend';

  let { pending, onChoose }: { pending: boolean; onChoose: () => void } = $props();
  let settings = $state('');
  let copied = $state(false);
  let failed = $state(false);
  let preparing = $state(false);
  let launch = $state('');
  let error = $state('');
  const busy = $derived(pending || preparing);

  onMount(() => {
    void claudeStatuslineSettings()
      .then((value) => (settings = value))
      .catch(() => (failed = true));
  });

  async function prepare() {
    if (busy) return;
    preparing = true;
    error = '';
    try {
      launch = (await initializeClaudeProfile()) ?? '';
      copied = false;
    } catch (message) {
      error = typeof message === 'string' ? message : 'Could not set up the profile.';
    } finally {
      preparing = false;
    }
  }

  async function copy() {
    error = '';
    try {
      await navigator.clipboard.writeText(launch || settings);
      copied = true;
    } catch {
      error = 'Could not copy to the clipboard. Try again.';
    }
  }
</script>

<div class="local-help">
  {#if launch}
    <p>
      Profile ready. Run the command in {launch.startsWith('&') ? 'PowerShell' : 'your terminal'}
      and sign in with Claude Code. When the status line shows usage, choose the same folder below.
    </p>
    <button type="button" class="primary" disabled={busy} onclick={copy}>
      {copied ? 'Command copied' : 'Copy launch command'}
    </button>
  {:else}
    {#if !failed}
      <p>
        For a new login, pick an empty folder. OpenQuota will create
        <code>settings.json</code> there with the Claude Code status line.
      </p>
      <button type="button" class="primary" disabled={!settings || busy} onclick={prepare}>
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
      <button type="button" disabled={!settings || busy} onclick={copy}>
        {copied ? 'Settings copied' : 'Copy status line settings'}
      </button>
    {/if}
  {/if}
  {#if error}<p role="alert">{error}</p>{/if}
  <button type="button" disabled={busy} onclick={onChoose}>Choose Claude Code folder…</button>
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
