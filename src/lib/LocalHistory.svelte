<script lang="ts">
  import Icon from './Icon.svelte';
  import UsageMetric from './UsageMetric.svelte';
  import UsageTrend from './UsageTrend.svelte';
  import type { ProviderCatalogIndex } from './metrics';
  import type { AppSettings, UsageHistory } from './types';

  interface Props {
    id: string;
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    history?: UsageHistory;
  }
  let { id, catalog, settings, history }: Props = $props();
  let open = $state(false);
  const metrics = $derived(
    settings.providers
      .find((p) => p.id === id)
      ?.metrics.filter((m) => m.enabled && catalog.isSharedMetric(m.id)) ?? [],
  );
</script>

{#if metrics.length}
  <section class="local-history" aria-label={`${catalog.displayName(id)} local usage`}>
    {#if history}
      <button
        class="history-toggle"
        type="button"
        aria-expanded={open}
        onclick={() => (open = !open)}
      >
        Local usage
        <Icon name={open ? 'chevron-up' : 'chevron-down'} size={11} />
      </button>
      {#if open}
        <p>Estimates from this device. Activity can span multiple accounts.</p>
        {#each metrics as layout (layout.id)}
          {@const metric = catalog.metric(layout.id)}
          {#if metric?.source.kind === 'trend'}
            <UsageTrend daily={history.daily} sourceNote={catalog.localUsageSourceNote(id)} />
          {:else if metric?.source.kind === 'usage'}
            <UsageMetric label={metric.label} period={history[metric.source.period]} />
          {/if}
        {/each}
      {/if}
    {:else}
      <p role="status">Local usage unavailable</p>
    {/if}
  </section>
{/if}

<style>
  .local-history {
    background: var(--card);
    border-radius: 0 0 12px 12px;
    padding: 0 10px 3px;
    color: var(--secondary);
    font-size: 11px;
    border-top: 1px solid var(--separator);
  }
  .history-toggle {
    width: 100%;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 4px 5px;
    font-size: 12px;
    font-weight: 550;
  }
  p {
    margin: 0;
    padding: 4px 4px 8px;
    line-height: 1.4;
  }
</style>
