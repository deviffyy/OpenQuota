<script lang="ts">
  import { slide } from 'svelte/transition';
  import Icon from './Icon.svelte';
  import UsageMetric from './UsageMetric.svelte';
  import UsageTrend from './UsageTrend.svelte';
  import type { ProviderCatalogIndex } from './metrics';
  import { springMotion } from './motion';
  import type { AppSettings, MetricLayout, UsageHistory } from './types';

  interface Props {
    id: string;
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    history?: UsageHistory;
    reducedMotion: boolean;
    onToggle: () => void;
  }
  let { id, catalog, settings, history, reducedMotion, onToggle }: Props = $props();
  let open = $state(false);
  const metrics = $derived(
    settings.providers
      .find((p) => p.id === id)
      ?.metrics.filter((m) => m.enabled && catalog.isSharedMetric(m.id)) ?? [],
  );
  const visible = $derived(metrics.filter((m) => m.section === 'alwaysVisible'));
  const details = $derived(metrics.filter((m) => m.section === 'onDemand'));
  const note = 'Local logs may include activity from multiple accounts.';
</script>

{#snippet reading(layout: MetricLayout)}
  {@const metric = catalog.metric(layout.id)}
  {#if metric?.source.kind === 'trend'}
    <UsageTrend daily={history?.daily ?? []} sourceNote={catalog.localUsageSourceNote(id)} />
  {:else if metric?.source.kind === 'usage'}
    <UsageMetric label={metric.label} period={history?.[metric.source.period] ?? null} />
  {/if}
{/snippet}

{#if metrics.length}
  <section
    class="provider-card history-rows"
    aria-label={`${catalog.displayName(id)} usage history`}
  >
    <div class="summary-row">
      {#if visible.length}
        <div class="reading">{@render reading(visible[0])}</div>
      {:else}
        <strong>Usage</strong>
      {/if}
      <span class="history-info" role="img" data-tooltip={note} aria-label={note}>
        <Icon name="about" size={13} strokeWidth={1.9} />
      </span>
    </div>
    {#each visible.slice(1) as metric (metric.id)}
      {@render reading(metric)}
    {/each}
    {#if details.length}
      <button
        class="demand-divider"
        type="button"
        aria-label={`${open ? 'Hide' : 'Show'} ${catalog.displayName(id)} usage details`}
        aria-expanded={open}
        onclick={() => {
          onToggle();
          open = !open;
        }}
      >
        <Icon name={open ? 'chevron-up' : 'chevron-down'} size={10} strokeWidth={2.2} />
      </button>
      {#if open}
        <div transition:slide={springMotion(reducedMotion)}>
          {#each details as metric (metric.id)}
            {@render reading(metric)}
          {/each}
        </div>
      {/if}
    {/if}
  </section>
{/if}

<style>
  .history-rows.provider-card {
    border-top: 1px solid var(--separator);
    border-radius: 0 0 12px 12px;
  }
  .summary-row {
    display: flex;
    align-items: center;
    padding-right: 14px;
  }
  .reading {
    flex: 1;
    min-width: 0;
  }
  strong {
    flex: 1;
    padding: 6px 14px;
    font-size: 12px;
  }
</style>
