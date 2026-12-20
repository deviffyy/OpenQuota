<script lang="ts">
  import { onDestroy } from 'svelte';
  import { accountSignInLink, type LoginPrompt } from './backend';

  let { prompt, provider }: { prompt: LoginPrompt; provider: string } = $props();
  let busy = $state(false);
  let feedback = $state('');
  let reopened = $state(false);
  let active = true;
  onDestroy(() => {
    active = false;
  });

  async function handle(action: 'code' | 'link' | 'open') {
    if (busy) return;
    busy = true;
    feedback = '';
    try {
      if (action === 'open') {
        await accountSignInLink(prompt.id, true);
        reopened = true;
      } else {
        const text = action === 'code' ? prompt.code : await accountSignInLink(prompt.id, false);
        if (!active || !text) return;
        await navigator.clipboard.writeText(text);
        feedback = action === 'code' ? 'Code copied.' : 'Link copied. Keep it private.';
      }
    } catch {
      feedback =
        action === 'open'
          ? 'Could not open your browser. Try copying the link.'
          : 'Could not copy to the clipboard.';
    } finally {
      busy = false;
    }
  }
</script>

<div class="notice sign-in">
  <div role="status">
    {#if prompt.code}
      {#if provider === 'xAI'}
        Confirm this code on the xAI page to authorize Grok CLI access for OpenQuota. Keep it
        private.
      {:else}
        Enter this code on the {provider} page. Keep it private.
      {/if}
      <strong>{prompt.code}</strong>
    {/if}
    {#if feedback}
      <div>{feedback}</div>
    {:else if !prompt.opened && !reopened}
      <div>Your browser didn’t open. Try again or copy the link.</div>
    {/if}
  </div>
  <div class="actions">
    {#if prompt.code}
      <button type="button" disabled={busy} onclick={() => handle('code')}>Copy code</button>
    {/if}
    <button type="button" disabled={busy} onclick={() => handle('link')}>Copy link</button>
    <button type="button" disabled={busy} onclick={() => handle('open')}>Open browser</button>
  </div>
</div>

<style>
  .sign-in {
    display: block;
    background: var(--card);
    color: var(--secondary);
    text-align: center;
  }
  strong {
    display: block;
    margin: 5px 0;
    color: var(--text);
    font: 600 16px monospace;
    letter-spacing: 0.08em;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .actions {
    display: flex;
    justify-content: space-evenly;
    flex-wrap: wrap;
  }
  button {
    padding: 5px 4px;
    color: var(--meter-fill);
    font-size: 12px;
    font-weight: 500;
  }
  button:hover {
    color: var(--text);
  }
</style>
