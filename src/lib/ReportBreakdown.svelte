<script lang="ts">
  import { SvelteMap } from 'svelte/reactivity';
  import SelectMenu from './SelectMenu.svelte';
  import type { ActivityBreakdown } from './types';

  let {
    data,
    credits,
    list = $bindable(),
  }: {
    data: ActivityBreakdown;
    credits: boolean;
    list?: HTMLOListElement;
  } = $props();

  let period = $state('all');
  const dates = $derived(Object.keys(data.days).sort().reverse());
  const days = $derived(period === 'all' ? Object.values(data.days) : [data.days[period]]);
  const total = $derived(days.reduce((sum, day) => sum + day.total, 0));
  const rows = $derived.by(() => {
    const amounts = new SvelteMap<string, { value: number; tokens: number | null }>();
    for (const day of days) {
      for (const [name, value] of Object.entries(day.values)) {
        const row = amounts.get(name) ?? { value: 0, tokens: 0 };
        row.value += value;
        const count = day.tokens[name];
        row.tokens = row.tokens !== null && typeof count === 'number' ? row.tokens + count : null;
        amounts.set(name, row);
      }
    }
    return [...amounts].sort(([, a], [, b]) => b.value - a.value);
  });
  const partial = $derived(
    days.some(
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

<section aria-label={credits ? 'Credit usage' : 'Model usage'}>
  {#if dates.length}
    <div class="summary">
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
      <strong
        >{format(total)}
        {credits ? (total === 1 ? 'credit' : 'credits') : total === 1 ? 'turn' : 'turns'}</strong
      >
    </div>
    {#if rows.length}
      <ol bind:this={list} aria-label={data.group === 'product' ? 'By product' : 'By model'}>
        {#each rows as [name, row] (name)}
          <li>
            <span title={name}>{name}</span>
            {#if !credits && row.tokens !== null}
              <small>{format(row.tokens)} tokens</small>
            {/if}
            <b>{format(row.value)}</b>
          </li>
        {/each}
      </ol>
    {/if}
    <p>
      {#if partial}Partial breakdown.
      {/if}
      {#if period === 'all'}{data.start} – {data.end} UTC. Reported days only.{:else}UTC day.{/if}
      {#if credits}Credit usage by {data.group}. Excluded from local spend.{:else}Turns by model.
        Text tokens where reported.{/if}
    </p>
  {:else}
    <p>No reported usage for {data.start} – {data.end} UTC.</p>
  {/if}
</section>

<style>
  .summary,
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
    font-variant-numeric: tabular-nums;
  }
  strong {
    overflow-wrap: anywhere;
    text-align: right;
  }
  ol {
    max-height: 140px;
    overflow: auto;
    margin: 4px 0;
    padding: 0 4px 0 0;
    list-style: none;
  }
  li {
    min-height: 20px;
  }
  span {
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  b {
    font-weight: 550;
  }
  small,
  p {
    font-size: 10px;
    color: var(--secondary);
  }
  p {
    margin: 4px 0 8px;
    line-height: 1.4;
  }
</style>
