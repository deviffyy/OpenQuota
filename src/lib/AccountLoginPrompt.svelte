<script lang="ts">
  import { onDestroy } from 'svelte';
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
    {#if provider === 'Google'}
      <form
        onsubmit={(event) => {
          event.preventDefault();
          void submit(event.currentTarget);
        }}
      >
        <label for="google-sign-in-code">Paste the code shown after Google sign-in.</label>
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
        <button type="submit" disabled={busy}>Continue</button>
      </form>
    {/if}
    <div class="actions">
      {#if prompt.code}
        <button type="button" disabled={busy} onclick={() => handle('code')}>Copy code</button>
      {/if}
      <button type="button" disabled={busy} onclick={() => handle('link')}>Copy link</button>
      <button type="button" disabled={busy} onclick={() => handle('open')}>Open browser</button>
    </div>
  </div>
{/if}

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
  form {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 6px;
    margin: 4px;
  }
  label {
    grid-column: 1 / -1;
  }
  input {
    min-width: 0;
    background: var(--card);
    color: var(--text);
    border: 1px solid var(--separator);
    border-radius: 6px;
    padding: 6px;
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
