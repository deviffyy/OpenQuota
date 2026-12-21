<script lang="ts">
  import type { Snippet } from 'svelte';
  import { slide } from 'svelte/transition';
  import { flip } from 'svelte/animate';
  import { pointerReorder } from './pointerReorder';
  import Icon from './Icon.svelte';
  import UsageMetric from './UsageMetric.svelte';
  import UsageTrend from './UsageTrend.svelte';
  import type { ProviderCatalogIndex } from './metrics';
  import { reorderFlip, springMotion } from './motion';
  import type { AppSettings, MetricLayout, UsageHistory } from './types';

  interface Props {
    id: string;
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    history?: UsageHistory;
    combined?: { limits?: Snippet; hasVisibleLimits: boolean };
    reducedMotion: boolean;
    open: boolean;
    onToggle: () => void;
    onMove: (source: string, target: string) => void;
    onMenu: (event: MouseEvent, metricId: string) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
  }
  let {
    id,
    catalog,
    settings,
    history,
    combined,
    reducedMotion,
    open,
    onToggle,
    onMove,
    onMenu,
    onReorderStart,
    onReorderEnd,
  }: Props = $props();
  const group = $derived(`dashboard-history:${id}`);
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
    {@const label = catalog.metric(metric.id)?.label ?? metric.id}
    <div
      class="metric-context-target"
      data-reorder-group={group}
      data-reorder-id={metric.id}
      role="group"
      aria-label={label + ' options'}
      use:pointerReorder={{
        id: metric.id,
        group,
        label,
        touchGripOnly: true,
        onReorder: (target) =>
          onMove(
            metric.id,
            target.startsWith('section:')
              ? metric.section === 'onDemand'
                ? 'section:alwaysVisible'
                : 'section:onDemand'
              : target,
          ),
        onStart: onReorderStart,
        onEnd: onReorderEnd,
      }}
      animate:flip={reorderFlip(reducedMotion)}
      oncontextmenu={(event) => onMenu(event, metric.id)}
    >
      <button
        class="metric-reorder-handle"
        data-reorder-handle
        data-reorder-touch-handle
        type="button"
        aria-label={`Move ${label}`}
        aria-describedby="reorder-instructions"
        aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"><Icon name="grip-lines" size={12} /></button
      >
      {#if withNote && index === 0}
        <div class="summary-row">
          <div class="reading">{@render reading(metric)}</div>
          {@render info()}
        </div>
      {:else}
        {@render reading(metric)}
      {/if}
    </div>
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
      <div class="summary-row" data-reorder-group={group} data-reorder-id="section:alwaysVisible">
        <strong>Usage</strong>{@render info()}
      </div>
    {/if}
    {@render readings(visible, true)}
    {#if hasDetails}
      <button
        class="demand-divider"
        data-reorder-group={visible.length || combined ? group : undefined}
        data-reorder-id={visible.length ? 'section:onDemand' : 'section:alwaysVisible'}
        class:labelled={showLabel}
        type="button"
        aria-label={showLabel ? undefined : toggleLabel}
        aria-expanded={open}
        onclick={onToggle}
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
  .history-rows .metric-reorder-handle {
    width: 13px;
    left: 0;
    background: transparent;
  }
  .combined .metric-reorder-handle {
    left: -8px;
  }
  .history-rows .metric-reorder-handle:focus-visible {
    opacity: 1;
  }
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
