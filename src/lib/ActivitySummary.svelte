<script lang="ts">
  import { formatMetricNumber } from './metricFormat';
  import type { ActivityBreakdown, ProfileActivity } from './types';

  let {
    now,
    workspace,
    models,
    profile,
  }: {
    now: number;
    workspace: boolean;
    models?: ActivityBreakdown;
    profile: ProfileActivity | null;
  } = $props();

  const readings = $derived.by(() => {
    const daily = Array.from({ length: 30 }, (_, index) => {
      const date = new Date(now - index * 86_400_000).toISOString().slice(0, 10);
      return workspace ? models?.days[date]?.textTokens : profile?.daily[date];
    });
    const reported = daily.filter((value): value is number => value !== undefined);
    if (!reported.length) return [];
    const sum = reported.reduce((total, count) => total + count, 0);
    return [
      { label: 'Today', count: daily[0] },
      { label: 'Yesterday', count: daily[1] },
      { label: '30 days', count: sum, days: reported.length },
    ];
  });
</script>

{#if readings.length}
  {@const title = workspace ? 'Workspace tokens' : 'Profile tokens'}
  <div class="token-summary" role="group" aria-label={title + ' (UTC)'}>
    <div class="source">{title} <span>UTC</span></div>
    <dl>
      {#each readings as entry (entry.label)}
        {@const exact =
          entry.count === undefined
            ? 'Not reported'
            : formatMetricNumber(entry.count, 'count', 'full')}
        {@const note = entry.days ? exact + ' · ' + entry.days + ' of 30 days reported' : exact}
        <div data-tooltip={note}>
          <dt>{entry.label}</dt>
          <dd aria-label={note}>
            {entry.count === undefined ? '—' : formatMetricNumber(entry.count, 'count', 'row')}
          </dd>
        </div>
      {/each}
    </dl>
    {#if !workspace}<p>May include other workspaces.</p>{/if}
  </div>
{/if}

<style>
  .token-summary {
    padding: 8px 0;
    border-bottom: 1px solid var(--separator);
    color: var(--secondary);
    font-size: 11px;
  }
  .source,
  dl {
    display: flex;
    justify-content: space-between;
  }
  .source,
  dd {
    color: var(--text);
    font-weight: 550;
  }
  .source span {
    color: var(--secondary);
    font-weight: 400;
  }
  dl {
    margin: 6px 0 0;
    font-variant-numeric: tabular-nums;
  }
  dl > :first-child::after {
    left: 0;
    transform: none;
  }
  dl > :last-child::after {
    right: 0;
    left: auto;
    transform: none;
  }
  dd {
    margin: 2px 0 0;
    font-size: 12px;
  }
  p {
    margin: 5px 0 0;
    font-size: 10px;
  }
</style>
