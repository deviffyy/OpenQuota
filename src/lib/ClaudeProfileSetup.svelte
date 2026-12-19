<script lang="ts">
  import { onMount } from 'svelte';
  import { claudeStatuslineSettings } from './backend';

  let { pending, onChoose }: { pending: boolean; onChoose: () => void } = $props();
  let settings = $state('');
  let copied = $state(false);
  let failed = $state(false);

  onMount(() => {
    void claudeStatuslineSettings()
      .then((value) => (settings = value))
      .catch(() => (failed = true));
  });

  async function copy() {
    try {
      await navigator.clipboard.writeText(settings);
      copied = true;
    } catch {
      failed = true;
    }
  }
</script>

<div class="local-help">
  <p>
    Sign in with Claude Code in a separate configuration folder. Add the status line to its <code
      >settings.json</code
    >, then restart Claude Code.
  </p>
  {#if failed}
    <p role="status">
      Set your status line to <code>openquota claude-statusline</code> using the full path to OpenQuota.
    </p>
  {:else}
    <button type="button" disabled={!settings || pending} onclick={copy}>
      {copied ? 'Settings copied' : 'Copy status line settings'}
    </button>
  {/if}
  <button type="button" disabled={pending} onclick={onChoose}>Choose Claude Code folder…</button>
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
  button:last-child {
    color: var(--meter-fill);
  }
  button:hover {
    color: var(--text);
  }
</style>
