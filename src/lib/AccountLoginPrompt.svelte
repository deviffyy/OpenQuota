<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icon from './Icon.svelte';
  import { accountSignInLink, submitSignInCode, type LoginPrompt } from './backend';

  let { prompt, provider }: { prompt: LoginPrompt; provider: string } = $props();
  let busy = $state(false);
  let feedback = $state('');
  let reopened = $state(false);
  let submitted = $state(false);
  let active = true;
  onDestroy(() => {
    active = false;
  });

  async function submit(form: HTMLFormElement) {
    if (busy || submitted) return;
    const input = form.elements.namedItem('code') as HTMLInputElement;
    const code = input.value.trim();
    input.value = '';
    if (!code) return;
    busy = true;
    feedback = '';
    try {
      await submitSignInCode(prompt.id, code);
      submitted = true;
    } catch {
      feedback = 'Could not submit the code. Try signing in again.';
    } finally {
      busy = false;
    }
  }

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

{#if !submitted}
  <div class="notice sign-in">
    {#if prompt.code}
      <div class="instructions" role="status">
        {#if provider === 'xAI'}
          Confirm this code on the xAI page to authorize Grok CLI access for OpenQuota. Keep it
          private.
        {:else}
          Enter this code on the {provider} page. Keep it private.
        {/if}
        <strong>{prompt.code}</strong>
      </div>
    {/if}
    {#if feedback}
      <p class="account-note" role="status">{feedback}</p>
    {:else if !prompt.opened && !reopened}
      <p class="account-note" role="status">
        Your browser didn’t open. Try again or copy the link.
      </p>
    {/if}
    {#if provider === 'Google'}
      <label class="account-group-title" for="google-sign-in-code"
        >Paste the code shown after Google sign-in.</label
      >
      <form
        class="account-actions"
        onsubmit={(event) => {
          event.preventDefault();
          void submit(event.currentTarget);
        }}
      >
        <input
          id="google-sign-in-code"
          aria-label="Google sign-in code"
          name="code"
          type="password"
          autocomplete="off"
          placeholder="Sign-in code"
          required
          maxlength="8192"
          disabled={busy}
        />
        <button class="account-action primary" type="submit" disabled={busy}>Continue</button>
      </form>
    {/if}
    <div class="account-actions">
      {#if prompt.code}
        <button
          class="account-action primary"
          type="button"
          disabled={busy}
          onclick={() => handle('code')}>Copy code</button
        >
      {/if}
      <button class="account-action" type="button" disabled={busy} onclick={() => handle('link')}
        >Copy link</button
      >
      <button class="account-action" type="button" disabled={busy} onclick={() => handle('open')}>
        Open browser <Icon name="external-link" size={13} />
      </button>
    </div>
  </div>
{/if}

<style>
  .sign-in {
    display: block;
    padding: 0;
    margin-bottom: 12px;
    background: transparent;
    color: var(--secondary);
  }
  .instructions {
    padding: 10px 12px;
    background: var(--card);
    border-radius: 12px;
    text-align: center;
  }
  strong {
    display: block;
    margin-top: 8px;
    color: var(--text);
    font: 600 16px monospace;
    letter-spacing: 0.08em;
    overflow-wrap: anywhere;
    user-select: text;
  }
  .account-note,
  .instructions,
  form {
    margin-bottom: 10px;
  }
  label {
    display: block;
  }
</style>
