<script lang="ts">
  import type { ProviderCatalogIndex } from './metrics';
  import type { AppSettings, UsageViewState } from './types';
  import { priorityView } from './priority';
  import Icon from './Icon.svelte';
  import MetricRenderer from './MetricRenderer.svelte';
  import ProviderIcon from './ProviderIcon.svelte';

  interface Props {
    settings: AppSettings;
    viewState: UsageViewState;
    catalog: ProviderCatalogIndex;
    now: number;
    onSettingsChange: (settings: AppSettings) => void;
    onManage: (providerId: string) => void;
  }

  let { settings, viewState, catalog, now, onSettingsChange, onManage }: Props = $props();
  const view = $derived(priorityView(settings, viewState, catalog, now));
  const sections = $derived([
    { title: 'Running low', rows: view.low },
    { title: 'Unused quota resetting soon', rows: view.upcoming },
    { title: 'Depleted', rows: view.depleted },
  ]);
</script>

{#snippet account(id: string, name: string)}
  <button type="button" aria-label={`Manage ${name}`} title={name} onclick={() => onManage(id)}>
    <ProviderIcon providerId={id} size={14} />
    <span>{name}</span>
    <Icon name="chevron-right" size={11} />
  </button>
{/snippet}

{#each sections as section (section.title)}
  {#if section.rows.length}
    <details open>
      <summary
        ><span>{section.title}</span><small>{section.rows.length}</small><Icon
          name="chevron-down"
          size={11}
        /></summary
      >
      <div class="limits">
        {#each section.rows as row (row.id)}
          {@const snapshot = viewState.providers[row.providerId]?.snapshot}
          <article>
            {@render account(row.providerId, row.name)}
            {#if row.quota && snapshot}
              <MetricRenderer
                layout={row}
                {snapshot}
                {settings}
                {catalog}
                {now}
                {onSettingsChange}
              />
            {:else}
              <p>{row.label} · Empty balance</p>
            {/if}
          </article>
        {/each}
      </div>
    </details>
  {/if}
{/each}

{#if view.unavailable.length}
  <details open>
    <summary
      ><span>Waiting for current usage</span><small>{view.unavailable.length}</small><Icon
        name="chevron-down"
        size={11}
      /></summary
    >
    <div class="limits">
      {#each view.unavailable as item (item.providerId)}
        <article>
          {@render account(item.providerId, item.name)}
          <p>
            {item.waiting ? 'Checking usage…' : 'Usage unavailable. Refresh or check the account.'}
          </p>
        </article>
      {/each}
    </div>
  </details>
{:else if !sections.some((section) => section.rows.length)}
  <div class="empty">
    <Icon name={view.checked ? 'check' : 'about'} size={20} />
    <strong>{view.checked ? 'No limits need attention' : 'No current limits'}</strong>
    <span
      >{view.checked
        ? 'Usage is within your thresholds.'
        : 'Enable a limit or refresh usage to check again.'}</span
    >
  </div>
{/if}

<style>
  details {
    margin-bottom: 10px;
  }
  summary,
  button {
    display: flex;
    align-items: center;
    gap: 6px;
    width: 100%;
    cursor: pointer;
    color: var(--secondary);
    font-size: 11px;
    font-weight: 600;
  }
  summary {
    list-style: none;
    padding: 6px 3px;
  }
  summary::-webkit-details-marker {
    display: none;
  }
  details:not([open]) summary :global(svg) {
    transform: rotate(-90deg);
  }
  summary small {
    margin-left: auto;
    font-size: 11px;
  }
  .limits {
    background: var(--card);
    border-radius: 12px;
    padding: 0 10px;
  }
  article {
    padding-top: 9px;
  }
  article + article {
    border-top: 1px solid var(--separator);
  }
  button {
    border: 0;
    background: transparent;
    padding: 0;
    text-align: left;
    color: var(--text);
  }
  button span {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  button:hover span {
    text-decoration: underline;
  }
  p {
    color: var(--secondary);
    font-size: 11px;
    margin: 0;
    padding: 6px 0 10px;
  }
  .empty {
    display: grid;
    justify-items: center;
    text-align: center;
    gap: 7px;
    padding: 32px 14px;
    font-size: 12px;
  }
  .empty span {
    color: var(--secondary);
    font-size: 11px;
  }
</style>
