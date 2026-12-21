<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icon from './Icon.svelte';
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

<div class="account-actions launch">
  {#if canOpen && !opened}
    <button
      class="account-action primary"
      type="button"
      disabled={busy || disabled}
      onclick={() => launch(true)}
    >
      Open Claude Code <Icon name="external-link" size={13} />
    </button>
  {:else if opened}
    <span role="status">Waiting for Claude Code…</span>
  {/if}
  <button
    class="account-action"
    type="button"
    disabled={busy || disabled}
    onclick={() => launch(false)}
  >
    {copied ? 'Command copied' : 'Copy launch command'}
    {#if copied}<Icon name="check" size={13} />{/if}
  </button>
</div>
{#if error}<p class="account-note" role="alert">{error}</p>{/if}

<style>
  .launch {
    margin: 10px 0;
  }
  span {
    display: block;
    padding: 10px 12px;
    color: var(--secondary);
    font-size: 12px;
  }
</style>
