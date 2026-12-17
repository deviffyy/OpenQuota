<script lang="ts">
  import type { Snippet } from 'svelte';
  import { combinedLimits, type AccountReading } from './combinedAccounts';
  import type { ProviderCatalogIndex } from './metrics';
  import type { AppSettings } from './types';
  import Icon from './Icon.svelte';
  import QuotaMetric from './QuotaMetric.svelte';
  import ValueMetric from './ValueMetric.svelte';

  interface Props {
    label: string;
    accounts: AccountReading[];
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    now: number;
    onSettingsChange: (settings: AppSettings) => void;
    onToggle: () => void;
    children: Snippet;
  }

  let { label, accounts, settings, catalog, now, onSettingsChange, onToggle, children }: Props =
    $props();
  let showAccounts = $state(false);
  const warningId = $props.id();
  let showMore = $state(false);
  const rows = $derived(combinedLimits(accounts, catalog, now));
  const hasMore = $derived(rows.some((row) => !row.always));
  const issues = $derived(
    accounts.filter(
      ({ state, snapshot }) =>
        state?.error || state?.stale || snapshot.warnings.length || snapshot.notices.length,
    ).length,
  );
  const refreshing = $derived(accounts.some(({ state }) => state?.refreshing));
</script>

<section class="provider-card combined-limits" aria-label={`Combined ${label} limits`}>
  {#if !rows.length}<div class="combined-empty">
      {refreshing ? 'Refreshing…' : 'No limits available'}
    </div>{/if}
  {#each rows.filter((row) => row.always || showMore) as row (row.key)}
    {@const title =
      row.count === accounts.length
        ? row.data.label
        : `${row.data.label} · ${row.count}/${accounts.length}`}
    {#if row.kind === 'quota'}
      <QuotaMetric
        quota={{ ...row.data, label: title }}
        {now}
        combined
        usageDisplay={settings.usageDisplay}
        resetDisplay={settings.resetDisplay}
        timeFormat={settings.timeFormat}
        alwaysShowPacing={false}
        quotaThresholds={settings.quotaThresholds}
        onToggleUsage={() =>
          onSettingsChange({
            ...settings,
            usageDisplay: settings.usageDisplay === 'used' ? 'left' : 'used',
          })}
        onToggleReset={() =>
          onSettingsChange({
            ...settings,
            resetDisplay: settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
          })}
      />
    {:else}
      <ValueMetric
        label={title}
        metric={row.data}
        {now}
        resetDisplay={settings.resetDisplay}
        timeFormat={settings.timeFormat}
      />
    {/if}
  {/each}
  <div class="combined-actions">
    <button
      type="button"
      aria-label={`${showAccounts ? 'Hide' : 'Show'} ${label} accounts`}
      aria-expanded={showAccounts}
      aria-describedby={issues ? warningId : undefined}
      onclick={() => {
        onToggle();
        showAccounts = !showAccounts;
      }}
    >
      {#if issues}
        <span id={warningId} class="attention" data-tooltip="Check individual accounts">
          <Icon name="warning" size={12} />{issues}<span hidden>
            of {accounts.length} accounts need attention</span
          >
        </span>
      {/if}
      {accounts.length} accounts
      <Icon name={showAccounts ? 'chevron-up' : 'chevron-down'} size={11} />
    </button>
    {#if hasMore}
      <button
        type="button"
        aria-label={`${showMore ? 'Fewer' : 'More'} ${label} limits`}
        aria-expanded={showMore}
        onclick={() => {
          onToggle();
          showMore = !showMore;
        }}>{showMore ? 'Less' : 'More limits'}</button
      >
    {/if}
  </div>
</section>
{#if showAccounts}
  {@render children()}
{/if}

<style>
  .combined-actions,
  .combined-actions button,
  .attention {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .combined-actions {
    justify-content: space-between;
    padding-top: 3px;
  }
  .combined-actions button,
  .combined-empty {
    padding: 4px 0;
    font-size: 11px;
    color: var(--secondary);
  }
  .combined-actions button:hover {
    color: var(--text);
  }
  .attention {
    color: var(--warning);
  }
</style>
