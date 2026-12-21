<script lang="ts">
  import type { Snippet } from 'svelte';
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
    combined?: { limits?: Snippet; hasVisibleLimits: boolean };
    reducedMotion: boolean;
    onToggle: () => void;
  }
  let { id, catalog, settings, history, combined, reducedMotion, onToggle }: Props = $props();
  let open = $state(false);
  const metrics = $derived(
    catalog.hasLocalSource(id, settings)
      ? (settings.providers
          .find((p) => p.id === id)
          ?.metrics.filter((m) => m.enabled && catalog.isSharedMetric(m.id)) ?? [])
      : [],
  );
  const visible = $derived(metrics.filter((m) => m.section === 'alwaysVisible'));
  const details = $derived(metrics.filter((m) => m.section === 'onDemand'));
  const hasDetails = $derived(!!combined?.limits || details.length > 0);
  const showLabel = $derived(combined && !combined.hasVisibleLimits && !visible.length && !open);
  const toggleLabel = $derived(
    combined
      ? open
        ? 'Show less'
        : 'Show more'
      : `${open ? 'Hide' : 'Show'} ${catalog.displayName(id)} usage details`,
  );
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

{#snippet readings(items: MetricLayout[], withNote: boolean)}
  {#each items as metric, index (metric.id)}
    {#if withNote && index === 0}
      <div class="summary-row">
        <div class="reading">{@render reading(metric)}</div>
        {@render info()}
      </div>
    {:else}
      {@render reading(metric)}
    {/if}
  {/each}
{/snippet}

{#snippet info()}
  <span class="history-info" role="img" data-tooltip={note} aria-label={note}>
    <Icon name="about" size={13} strokeWidth={1.9} />
  </span>
{/snippet}

{#if visible.length || hasDetails}
  <section
    class="history-rows"
    class:provider-card={!combined}
    class:combined={!!combined}
    aria-label={`${catalog.displayName(id)} ${combined ? 'details' : 'usage history'}`}
  >
    {#if !combined && !visible.length}
      <div class="summary-row"><strong>Usage</strong>{@render info()}</div>
    {/if}
    {@render readings(visible, true)}
    {#if hasDetails}
      <button
        class="demand-divider"
        class:labelled={showLabel}
        type="button"
        aria-label={showLabel ? undefined : toggleLabel}
        aria-expanded={open}
        onclick={() => {
          onToggle();
          open = !open;
        }}
      >
        {#if showLabel}Show usage{/if}
        <Icon name={open ? 'chevron-up' : 'chevron-down'} size={10} strokeWidth={2.2} />
      </button>
      {#if open}
        <div transition:slide={springMotion(reducedMotion)}>
          {@render combined?.limits?.()}
          {@render readings(details, !!combined && !visible.length)}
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
  .combined .summary-row {
    padding-right: 6px;
  }
  .combined :global(.trend-row),
  .combined :global(.usage-row) {
    padding-inline: 6px;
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
