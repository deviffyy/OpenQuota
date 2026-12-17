<script lang="ts">
  import { profileActivity } from './backend';
  import { formatMetricNumber } from './metricFormat';
  import type { ProfileActivity as Activity } from './types';
  import Icon from './Icon.svelte';

  let {
    providerId,
    refreshedAt,
    onToggle,
  }: {
    providerId: string;
    refreshedAt: string;
    onToggle: () => void;
  } = $props();
  let expanded = $state(false);
  let loading = $state(false);
  let error = $state('');
  let report = $state<Activity | null>(null);
  let list = $state<HTMLOListElement>();
  function scrollDays(event: KeyboardEvent) {
    if (!list || !expanded || (event.key !== 'ArrowDown' && event.key !== 'ArrowUp')) return;
    event.preventDefault();
    list.scrollBy({ top: event.key === 'ArrowDown' ? 40 : -40 });
  }
  const days = $derived(Object.entries(report?.daily ?? {}).sort(([a], [b]) => b.localeCompare(a)));
  const max = $derived(Math.max(1, ...days.map(([, value]) => value)));
  const dayFormat = new Intl.DateTimeFormat(undefined, {
    month: 'short',
    day: 'numeric',
    timeZone: 'UTC',
  });

  async function toggle() {
    onToggle();
    expanded = !expanded;
    if (!expanded || loading || report) return;
    loading = true;
    error = '';
    try {
      report = await profileActivity(providerId, refreshedAt);
    } catch (cause) {
      error = typeof cause === 'string' ? cause : 'Could not load profile activity.';
    } finally {
      loading = false;
    }
  }
</script>

<div class="activity">
  <button type="button" aria-expanded={expanded} onclick={toggle} onkeydown={scrollDays}>
    Profile activity
    <Icon name={expanded ? 'chevron-up' : 'chevron-down'} size={11} />
  </button>
  {#if expanded}
    {#if loading}
      <p role="status">Loading activity…</p>
    {:else if error}
      <p role="status">{error}</p>
    {:else if report}
      <section aria-label="Profile tokens">
        {#if report.lifetimeTokens !== null}
          <div class="total">
            Lifetime tokens<strong
              >{formatMetricNumber(report.lifetimeTokens, 'count', 'full')}</strong
            >
          </div>
        {/if}
        {#if days.length}
          <ol aria-label="Daily tokens" bind:this={list}>
            {#each days as [date, value] (date)}
              <li>
                <time datetime={date} title={date}>{dayFormat.format(new Date(date))}</time>
                <span class="bar"><i style:width={`${(value / max) * 100}%`}></i></span>
                <span>{formatMetricNumber(value, 'count', 'full')}</span>
              </li>
            {/each}
          </ol>
        {:else}
          <p>Daily totals unavailable</p>
        {/if}
        <p>Profile totals may span workspaces. Excluded from local spend.</p>
      </section>
    {/if}
  {/if}
</div>

<style>
  .activity {
    font-size: 11px;
    border-top: 1px solid var(--separator);
  }
  button,
  .total,
  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
  }
  button {
    font: inherit;
    font-weight: 550;
    width: 100%;
    padding: 8px 0;
    color: var(--secondary);
  }
  button:hover {
    color: var(--text);
  }
  .total {
    padding: 0 0 5px;
  }
  ol {
    margin: 0;
    padding: 0 4px 0 0;
    max-height: 143px;
    overflow: auto;
    list-style: none;
  }
  li {
    min-height: 20px;
    font-variant-numeric: tabular-nums;
  }
  time {
    min-width: 50px;
    color: var(--secondary);
  }
  li > span:last-child {
    text-align: right;
    min-width: 78px;
  }
  .bar {
    flex: 1;
    height: 4px;
    background: var(--separator);
    border-radius: 4px;
    overflow: hidden;
  }
  .bar i {
    display: block;
    height: 100%;
    background: var(--meter-fill);
    border-radius: inherit;
  }
  p {
    margin: 4px 0 8px;
    line-height: 1.4;
    font-size: 10px;
    color: var(--secondary);
  }
</style>
