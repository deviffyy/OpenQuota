<script lang="ts">
  let {
    pending,
    replace = false,
    provider,
    onSave,
  }: {
    pending: boolean;
    replace?: boolean;
    provider?: string;
    onSave: (key: string) => void;
  } = $props();
</script>

<form
  class="workspace-key"
  onsubmit={(event) => {
    event.preventDefault();
    const form = event.currentTarget;
    const key = String(new FormData(form).get('key') ?? '').trim();
    if (!key || pending) return;
    form.reset();
    onSave(key);
  }}
>
  <input
    name="key"
    type="password"
    autocomplete="off"
    required
    maxlength="4096"
    aria-label={`${provider ?? 'OpenCode Go'} API key`}
    placeholder={provider
      ? replace
        ? 'New API key'
        : 'API key'
      : replace
        ? 'New Go API key'
        : 'Go API key'}
    disabled={pending}
  />
  <button type="submit" disabled={pending}
    >{pending ? 'Checking…' : replace ? 'Replace' : 'Connect'}</button
  >
  <small
    >{provider
      ? replace
        ? 'The current key stays active until the new one is verified.'
        : 'Saved in your system keyring. Keys on the same plan may share a balance.'
      : replace
        ? 'Use a new key for this workspace. Your current key stays active until the new one is verified.'
        : 'Use one key per workspace. Saved in your system keyring.'}</small
  >
</form>

<style>
  .workspace-key {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 8px;
    margin: 0 6px 12px;
  }
  .workspace-key input {
    min-width: 0;
    background: var(--card);
    border: 1px solid var(--separator);
    border-radius: 6px;
    padding: 6px;
    color: var(--text);
  }
  .workspace-key button {
    color: var(--meter-fill);
    font-size: 12px;
  }
  .workspace-key small {
    grid-column: 1/-1;
    color: var(--secondary);
    font-size: 11px;
  }
</style>
