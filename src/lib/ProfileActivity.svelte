<script lang="ts">
  import { onMount } from 'svelte';
  import ActivitySummary from './ActivitySummary.svelte';
  import { activityBreakdown, profileActivity } from './backend';
  import ReportBreakdown from './ReportBreakdown.svelte';
  import { formatMetricNumber } from './metricFormat';
  import type { ProfileActivity as Activity, ActivityBreakdown } from './types';
  import Icon from './Icon.svelte';

  let {
    providerId,
    grouped,
    now,
    showReports,
    refreshedAt,
    onToggle,
  }: {
    providerId: string;
    grouped: boolean;
    now: number;
    showReports: boolean;
    refreshedAt: string;
    onToggle: () => void;
  } = $props();
  let expanded = $state(false);
  const tabs = ['tokens', 'models', 'credits'] as const;
  type Tab = (typeof tabs)[number];
  let selected = $state<Tab>('tokens');
  let loading = $state<Partial<Record<Tab, boolean>>>({});
  let errors = $state<Partial<Record<Tab, string>>>({});
  let reports = $state<Partial<Record<Tab, ActivityBreakdown>>>({});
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

  function toggle() {
    onToggle();
    expanded = !expanded;
    if (expanded) void load(selected);
  }

  // A CLI-managed browser login only exposes profile-wide totals. Never
  // present those as a reading for the selected workspace.
  onMount(() => {
    if (grouped) void load(showReports ? 'models' : 'tokens', true);
  });

  async function load(tab: Tab, summary?: boolean) {
    if (!summary) selected = tab;
    if (loading[tab] || (tab === 'tokens' ? report : reports[tab])) return;
    loading[tab] = true;
    errors[tab] = '';
    try {
      if (tab === 'tokens') report = await profileActivity(providerId, refreshedAt, summary);
      else reports[tab] = await activityBreakdown(providerId, refreshedAt, tab, summary);
    } catch (cause) {
      errors[tab] = typeof cause === 'string' ? cause : 'Could not load profile activity.';
    } finally {
      loading[tab] = false;
    }
  }
</script>

<div class="activity">
  {#if grouped && (showReports ? reports.models : report)}
    <ActivitySummary {now} workspace={showReports} models={reports.models} profile={report} />
  {/if}
  <button type="button" aria-expanded={expanded} onclick={toggle} onkeydown={scrollDays}>
    Profile activity
    <Icon name={expanded ? 'chevron-up' : 'chevron-down'} size={11} />
  </button>
  {#if expanded}
    {#if showReports}
      <div class="tabs" role="group" aria-label="Activity reports">
        {#each tabs as tab (tab)}
          <button
            type="button"
            aria-pressed={tab === selected}
            onclick={() => load(tab)}
            onkeydown={scrollDays}
          >
            {{ tokens: 'Tokens', models: 'Models', credits: 'Credits' }[tab]}
          </button>
        {/each}
      </div>
    {/if}
    {#if loading[selected]}
      <p role="status">Loading activity…</p>
    {:else if errors[selected]}
      <p role="status">{errors[selected]}</p>
    {:else if selected !== 'tokens'}
      {@const breakdown = reports[selected]}
      {#if breakdown}
        {#key selected}
          <ReportBreakdown data={breakdown} credits={selected === 'credits'} bind:list />
        {/key}
      {/if}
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
  .tabs {
    display: flex;
    margin-bottom: 8px;
    padding: 3px;
    background: var(--meter-track);
    border-radius: 999px;
  }
  .tabs button {
    justify-content: center;
    padding: 3px;
    border-radius: inherit;
  }
  .tabs button[aria-pressed='true'] {
    background: var(--tray);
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
