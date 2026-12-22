<script lang="ts">
  import { SvelteMap } from 'svelte/reactivity';
  import SelectMenu from './SelectMenu.svelte';
  import { formatMetricValue } from './metricFormat';
  import type { ActivityBreakdown, ProfileActivity } from './types';

  let {
    days,
    data,
    profile,
    credits,
    pinned,
  }: {
    days: string[];
    data?: ActivityBreakdown;
    profile?: ProfileActivity;
    credits: boolean;
    pinned: boolean;
  } = $props();

  let period = $state('all');
  const dates = $derived(
    days.filter((date) => (profile ? profile.daily[date] !== undefined : !!data?.days[date])),
  );
  const selected = $derived(period === 'all' ? dates : dates.filter((day) => day === period));
  const showCoverage = $derived(
    !profile && period === 'all' && pinned && dates.length > 0 && dates.length < days.length,
  );
  const entries = $derived(data && !profile ? selected.map((day) => data!.days[day]) : []);
  const total = $derived(entries.reduce((sum, day) => sum + day.total, 0));
  const counts = $derived(
    selected
      .map((date) => (profile ? profile.daily[date] : data?.days[date]?.textTokens))
      .filter((n): n is number => n !== undefined),
  );
  const tokens = $derived(counts.reduce((sum, n) => sum + n, 0));
  const rows = $derived.by(() => {
    if (profile)
      return selected.map((name) => ({ name, value: profile!.daily[name], tokens: null }));
    const amounts = new SvelteMap<string, { value: number; tokens: number | null }>();
    for (const day of entries) {
      for (const [name, value] of Object.entries(day.values)) {
        const row = amounts.get(name) ?? { value: 0, tokens: 0 };
        row.value += value;
        const count = day.tokens[name];
        row.tokens = row.tokens !== null && typeof count === 'number' ? row.tokens + count : null;
        amounts.set(name, row);
      }
    }
    return [...amounts].map(([name, row]) => ({ name, ...row })).sort((a, b) => b.value - a.value);
  });
  const partial = $derived(
    entries.some(
      (day) =>
        Math.abs(day.total - Object.values(day.values).reduce((sum, value) => sum + value, 0)) >
        1e-9,
    ),
  );
  const number = new Intl.NumberFormat(undefined, { maximumFractionDigits: 6 });
  function format(value: number) {
    return value !== 0 && Math.abs(value) < 0.000001
      ? value.toExponential(2)
      : number.format(value);
  }
</script>

<section aria-label={profile ? 'Profile tokens' : credits ? 'Credit usage' : 'Model usage'}>
  {#if dates.length}
    <div class="summary">
      {#if days.length > 1 && !profile && pinned}
        <SelectMenu
          label="Report period"
          value={period}
          variant="title"
          options={[
            { value: 'all', label: '30 days' },
            ...dates.map((date) => ({ value: date, label: date })),
          ]}
          onChange={(value) => (period = value)}
        />
      {:else}
        <span
          >{days.length === 1
            ? days[0]
            : dates.length === 30
              ? 'Total'
              : `${dates.length} of 30 days reported`}</span
        >
      {/if}
      <strong
        >{#if profile}{formatMetricValue(tokens, 'count', 'full', 'tokens')}{:else}{format(total)}
          {credits
            ? total === 1
              ? 'credit'
              : 'credits'
            : total === 1
              ? 'turn'
              : 'turns'}{/if}</strong
      >
    </div>
    {#if !profile && !credits && counts.length}
      <div class="model-usage-secondary token-total">
        <span
          >Text tokens{#if counts.length < entries.length}
            ({counts.length} of {entries.length} days){/if}</span
        >
        <span>{formatMetricValue(tokens, 'count', 'full', 'tokens')}</span>
      </div>
    {/if}
    {#if rows.length && (!profile || days.length > 1)}
      {@const base = profile ? Math.max(...rows.map((row) => row.value)) : total}
      <div
        class="model-usage-list"
        role="list"
        aria-label={profile
          ? 'Daily tokens'
          : data?.group === 'product'
            ? 'By product'
            : 'By model'}
      >
        {#each rows as row (row.name)}
          <div class="model-usage-row" role="listitem">
            <div class="model-usage-primary">
              <strong title={row.name}>{row.name}</strong><span>{format(row.value)}</span>
            </div>
            {#if !profile}
              <div class="model-usage-secondary">
                <span>{total > 0 ? Math.round((row.value / total) * 100) : 0}%</span>
                {#if !credits && row.tokens !== null}
                  <span>{formatMetricValue(row.tokens, 'count', 'full', 'tokens')}</span>
                {/if}
              </div>
            {/if}
            <div class="model-usage-meter" aria-hidden="true">
              <i style:width={`${base > 0 ? Math.min(100, (row.value / base) * 100) : 0}%`}></i>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  {:else}
    <p>No usage reported for this period.</p>
  {/if}
  {#if partial || showCoverage}
    <p>
      {[partial && 'Partial breakdown.', showCoverage && `${dates.length} of 30 days reported.`]
        .filter(Boolean)
        .join(' ')}
    </p>
  {/if}
</section>

<style>
  .summary {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    min-height: 20px;
    font-size: 12px;
    line-height: 16px;
    font-variant-numeric: tabular-nums;
  }
  .summary :global(.select-menu--title .select-menu__trigger) {
    padding: 0;
    min-height: 20px;
    font-size: inherit;
    font-weight: 500;
  }
  .summary > span {
    color: var(--secondary);
  }
  .summary strong {
    text-align: right;
    font-weight: 600;
    overflow-wrap: break-word;
    min-width: 0;
  }
  .token-total {
    margin-top: 5px;
  }
  .model-usage-list {
    border-top: 1px solid var(--separator);
    margin-top: 10px;
    padding-top: 4px;
  }
  .model-usage-list > :last-child {
    padding-bottom: 0;
  }
  p {
    margin: 8px 0 0;
    color: var(--secondary);
    font-size: 10px;
    line-height: 1.4;
  }
</style>
