<script lang="ts">
  let {
    pending,
    replace = false,
    provider,
    allowName = false,
    organization = false,
    onEdit,
    onSave,
  }: {
    pending: boolean;
    replace?: boolean;
    provider?: string;
    allowName?: boolean;
    organization?: boolean;
    onEdit?: () => void;
    onSave: (key: string, name?: string) => void;
  } = $props();
</script>

<form
  class="account-actions"
  oninput={onEdit}
  onsubmit={(event) => {
    event.preventDefault();
    const form = event.currentTarget;
    const fields = new FormData(form);
    const key = String(fields.get('key') ?? '').trim();
    if (!key || pending) return;
    const name = String(fields.get('name') ?? '').trim();
    const input = form.elements.namedItem('key') as HTMLInputElement;
    input.value = '';
    onSave(key, name || undefined);
  }}
>
  {#if organization && !replace}
    <input
      name="name"
      type="text"
      autocomplete="off"
      autocapitalize="none"
      spellcheck="false"
      required
      maxlength="39"
      aria-label="GitHub organization"
      placeholder="GitHub organization"
      disabled={pending}
    />
  {:else if allowName && !replace}
    <input
      name="name"
      type="text"
      autocomplete="off"
      maxlength="48"
      aria-label="Account name"
      placeholder="Name (optional)"
      disabled={pending}
    />
  {/if}
  <input
    name="key"
    type="password"
    autocomplete="off"
    required
    maxlength="4096"
    aria-label={organization ? 'GitHub token' : `${provider ?? 'OpenCode Go'} API key`}
    placeholder={organization
      ? 'GitHub token'
      : provider
        ? replace
          ? 'New API key'
          : 'API key'
        : replace
          ? 'New Go API key'
          : 'Go API key'}
    disabled={pending}
  />
  <button class="account-action primary" type="submit" disabled={pending}
    >{pending ? 'Checking…' : replace ? 'Replace' : 'Connect'}</button
  >
</form>
<p class="account-note">
  {organization
    ? replace
      ? 'The current token stays active until the new one is verified.'
      : 'Use a fine-grained token with Administration read access to see monthly Copilot credits and spend. Saved in your system keyring.'
    : provider
      ? replace
        ? 'The current key stays active until the new one is verified.'
        : 'Saved in your system keyring. Keys on the same plan may share a balance.'
      : replace
        ? 'Use a new key for this workspace. Your current key stays active until the new one is verified.'
        : 'Use one key per workspace. Saved in your system keyring.'}
</p>
