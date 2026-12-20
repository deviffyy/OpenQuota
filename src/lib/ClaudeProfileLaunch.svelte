<script lang="ts">
  import { onDestroy } from 'svelte';
  import { launchClaudeProfile } from './backend';
  let {
    id,
    canOpen = false,
    disabled = false,
  }: { id: string; canOpen?: boolean; disabled?: boolean } = $props();
  let busy = $state(false);
  let opened = $state(false);
  let copied = $state(false);
  let error = $state('');
  let active = true;
  onDestroy(() => {
    active = false;
  });

  async function launch(open: boolean) {
    if (busy || disabled) return;
    busy = true;
    error = '';
    try {
      const command = await launchClaudeProfile(id, open);
      if (!active) return;
      if (open) opened = true;
      else if (command) {
        await navigator.clipboard.writeText(command);
        copied = true;
      }
    } catch (message) {
      error = typeof message === 'string' ? message : 'Could not prepare the launch command.';
    } finally {
      busy = false;
    }
  }
</script>

{#if canOpen && !opened}
  <button type="button" disabled={busy || disabled} onclick={() => launch(true)}
    >Open Claude Code</button
  >
{:else if opened}
  <span role="status">Waiting for Claude Code…</span>
{/if}
<button type="button" disabled={busy || disabled} onclick={() => launch(false)}
  >{copied ? 'Command copied' : 'Copy launch command'}</button
>
{#if error}<span role="alert">{error}</span>{/if}

<style>
  button,
  span {
    display: block;
    width: 100%;
    text-align: center;
    padding: 6px 0;
    color: var(--meter-fill);
    font-size: 12px;
  }
  button:hover {
    color: var(--text);
  }
  span {
    color: var(--secondary);
  }
  span[role='alert'] {
    color: var(--error);
  }
</style>
