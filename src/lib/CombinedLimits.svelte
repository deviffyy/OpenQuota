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
    accountName: (providerId: string) => string;
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    now: number;
    onSettingsChange: (settings: AppSettings) => void;
    onMetricMenu: (event: MouseEvent, sourceId: string) => void;
    onToggle: () => void;
    accountIssue: Snippet;
    children: Snippet;
  }

  let {
    label,
    accounts,
    accountName,
    settings,
    catalog,
    now,
    onSettingsChange,
    onMetricMenu,
    onToggle,
    accountIssue,
    children,
  }: Props = $props();
  let showAccounts = $state(false);
  let expanded = $state<string | null>(null);
  const display = $derived({
    now,
    resetDisplay: settings.resetDisplay,
    timeFormat: settings.timeFormat,
  });
  const meter = $derived({
    ...display,
    usageDisplay: settings.usageDisplay,
    alwaysShowPacing: false,
    onToggleUsage: () =>
      onSettingsChange({
        ...settings,
        usageDisplay: settings.usageDisplay === 'used' ? 'left' : 'used',
      }),
    onToggleReset: () =>
      onSettingsChange({
        ...settings,
        resetDisplay: settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
      }),
  });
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

<section
  class="provider-card combined-limits"
  tabindex="-1"
  aria-label={`Combined ${label} limits`}
>
  {#if !showAccounts}
    {@render accountIssue()}
  {/if}
  {#if !rows.length}<div class="combined-empty">
      {refreshing ? 'Refreshing…' : 'No limits available'}
    </div>{/if}
  {#each rows.filter((row) => row.always || showMore) as row (row.key)}
    {@const title =
      row.count === accounts.length
        ? row.data.label
        : `${row.data.label} · ${row.count}/${accounts.length}`}
    {#snippet heading()}
      <button
        type="button"
        class="limit-toggle"
        aria-label={`${title} by account`}
        aria-expanded={expanded === row.key}
        onclick={() => {
          onToggle();
          showAccounts = false;
          expanded = expanded === row.key ? null : row.key;
        }}
      >
        {title}
        <Icon name={expanded === row.key ? 'chevron-up' : 'chevron-down'} size={10} />
      </button>
    {/snippet}
    <div
      role="group"
      aria-label={`${title} options`}
      oncontextmenu={(event) => onMetricMenu(event, row.data.id)}
    >
      {#if row.kind === 'quota'}
        <QuotaMetric quota={{ ...row.data, label: title }} {heading} combined {...meter} />
      {:else}
        <ValueMetric label={title} metric={row.data} {heading} {...display} />
      {/if}
    </div>
    {#if expanded === row.key}
      <div class="limit-members" role="group" aria-label={`${title} by account`}>
        {#if row.kind === 'quota'}
          {#each row.members as member (member.providerId)}
            {@const name = accountName(member.providerId)}
            <QuotaMetric quota={{ ...member.data, label: name }} {...meter}>
              {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
            </QuotaMetric>
          {/each}
        {:else}
          {#each row.members as member (member.providerId)}
            {@const name = accountName(member.providerId)}
            <ValueMetric label={name} metric={member.data} {...display}>
              {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
            </ValueMetric>
          {/each}
        {/if}
      </div>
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
        expanded = null;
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
          if (showMore && rows.some((row) => !row.always && row.key === expanded)) expanded = null;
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
  .limit-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 0;
    background: none;
    border: 0;
    font: inherit;
    color: inherit;
  }
  .limit-toggle:hover,
  .limit-toggle[aria-expanded='true'] {
    color: var(--meter-fill);
  }
  .limit-members {
    margin: 0 10px 6px;
    background: color-mix(in srgb, var(--text) 4%, transparent);
    border-radius: 9px;
  }
  .limit-members :global(.metric__heading h2),
  .limit-members :global(.value-row > span:first-child) {
    min-width: 0;
  }
  .member {
    display: block;
    font-size: 12px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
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
