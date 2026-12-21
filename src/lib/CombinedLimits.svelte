<script lang="ts">
  import { onDestroy, type Snippet } from 'svelte';
  import { flip } from 'svelte/animate';
  import { pointerReorder } from './pointerReorder';
  import { reorderFlip } from './motion';
  import { combinedLimits, moveCombinedLimit, type AccountReading } from './combinedAccounts';
  import type { ProviderCatalogIndex } from './metrics';
  import type { AppSettings, ResetTarget } from './types';
  import Icon from './Icon.svelte';
  import QuotaMetric from './QuotaMetric.svelte';
  import ValueMetric from './ValueMetric.svelte';

  interface Props {
    family: string;
    reducedMotion: boolean;
    onCustomizationChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    label: string;
    accounts: AccountReading[];
    accountName: (providerId: string) => string;
    liveReading: (providerId: string, name: string) => ResetTarget | undefined;
    settings: AppSettings;
    catalog: ProviderCatalogIndex;
    now: number;
    onSettingsChange: (settings: AppSettings) => void;
    onMetricMenu: (event: MouseEvent, sourceId: string) => void;
    onToggle: () => void;
    accountIssues: Snippet;
    children: Snippet;
  }

  let {
    family,
    reducedMotion,
    onCustomizationChange,
    onReorderStart,
    onReorderEnd,
    label,
    accounts,
    accountName,
    liveReading,
    settings,
    catalog,
    now,
    onSettingsChange,
    onMetricMenu,
    onToggle,
    accountIssues,
    children,
  }: Props = $props();
  let showAccounts = $state(false);
  let expanded = $state<string | null>(null);
  let preview = $state<{ key: string; above: boolean; edge: number } | null>(null);
  let previewPanel = $state<HTMLDivElement>();
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;

  function dismissPreview() {
    clearTimeout(hoverTimer);
    preview = null;
  }

  function hoverLimit(event: PointerEvent, key: string) {
    if (event.pointerType === 'touch' || event.buttons || expanded === key) return;
    clearTimeout(hoverTimer);
    if (preview?.key === key) return;
    preview = null;
    const target = event.currentTarget as HTMLElement;
    hoverTimer = setTimeout(() => {
      if (!target.isConnected || document.documentElement.classList.contains('is-reordering'))
        return;
      const { top, bottom } = target.getBoundingClientRect();
      const above = top > window.innerHeight - bottom;
      // Keep the preview flush with the row so crossing to it never hits a sibling.
      const edge = Math.floor(above ? window.innerHeight - top : bottom);
      preview = { key, above, edge };
    }, 400);
  }

  function leaveLimit() {
    clearTimeout(hoverTimer);
    if (preview) hoverTimer = setTimeout(dismissPreview, 180);
  }

  function dismissOutside(event: Event) {
    if (!(event.target instanceof Node && previewPanel?.contains(event.target))) dismissPreview();
  }

  onDestroy(dismissPreview);

  const display = $derived({
    now,
    resetDisplay: settings.resetDisplay,
    timeFormat: settings.timeFormat,
  });
  const meter = $derived({
    ...display,
    usageDisplay: settings.usageDisplay,
    alwaysShowPacing: false,
    onToggleUsage: () =>
      onSettingsChange({
        ...settings,
        usageDisplay: settings.usageDisplay === 'used' ? 'left' : 'used',
      }),
    onToggleReset: () =>
      onSettingsChange({
        ...settings,
        resetDisplay: settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
      }),
  });
  const warningId = $props.id();
  let showMore = $state(false);
  const { rows, order } = $derived(
    combinedLimits(accounts, catalog, now, settings.combinedLimitOrder?.[family]),
  );
  const visible = $derived(
    rows
      .filter((row) => row.always || showMore)
      .sort((a, b) => order.indexOf(a.data.id) - order.indexOf(b.data.id)),
  );
  const sources = $derived([...new Set(visible.map((row) => row.data.id))]);
  const group = $derived(`combined-limits:${family}`);

  function move(source: string, target: string) {
    const next = moveCombinedLimit(order, sources, source, target);
    if (next === order) return;
    onCustomizationChange({
      ...settings,
      combinedLimitOrder: { ...settings.combinedLimitOrder, [family]: next },
    });
  }
  const hasMore = $derived(rows.some((row) => !row.always));
  const issues = $derived(
    accounts.filter(
      ({ state, snapshot }) =>
        state?.error || state?.stale || snapshot.warnings.length || snapshot.notices.length,
    ).length,
  );
  const refreshing = $derived(accounts.some(({ state }) => state?.refreshing));
</script>

<svelte:document onvisibilitychange={dismissPreview} />
<svelte:window
  onblur={dismissPreview}
  onresize={dismissPreview}
  onscrollcapture={(event) => {
    // A scroll into view can arrive after pointerenter. Position at reveal time.
    if (preview) dismissOutside(event);
  }}
  onpointerdowncapture={dismissOutside}
  onkeydowncapture={(event) => {
    if (preview && event.key === 'Escape') event.preventDefault();
    dismissPreview();
  }}
/>

<section
  class="provider-card combined-limits"
  tabindex="-1"
  aria-label={`Combined ${label} limits`}
>
  {#if !showAccounts}
    {@render accountIssues()}
  {/if}
  {#if !rows.length}<div class="combined-empty">
      {refreshing ? 'Refreshing…' : 'No limits available'}
    </div>{/if}
  {#each visible as row (row.key)}
    {@const source = row.data.id}
    {@const movable = sources.length > 1 && visible.find((item) => item.data.id === source) === row}
    {@const title =
      row.count === accounts.length
        ? row.data.label
        : `${row.data.label} · ${row.count}/${accounts.length}`}
    <div
      class:metric-context-target={movable}
      data-reorder-group={movable ? group : undefined}
      data-reorder-id={movable ? source : undefined}
      use:pointerReorder={{
        id: source,
        group,
        label: title,
        disabled: !movable,
        gripOnly: true,
        onReorder: (target) => move(source, target),
        onStart: onReorderStart,
        onEnd: onReorderEnd,
      }}
      animate:flip={reorderFlip(reducedMotion)}
    >
      {#snippet heading()}
        <button
          type="button"
          class="limit-toggle"
          aria-label={`${title} by account`}
          aria-expanded={expanded === row.key}
          onclick={() => {
            dismissPreview();
            onToggle();
            showAccounts = false;
            expanded = expanded === row.key ? null : row.key;
          }}
        >
          {title}
          <Icon name={expanded === row.key ? 'chevron-up' : 'chevron-down'} size={10} />
        </button>
      {/snippet}
      {#if movable}
        <button
          class="metric-reorder-handle"
          data-reorder-handle
          data-reorder-touch-handle
          type="button"
          aria-label={`Move combined ${title}`}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          ><Icon name="grip-lines" size={13} strokeWidth={2} /></button
        >
      {/if}
      <div
        role="group"
        aria-label={`${title} options`}
        onpointerenter={(event) => hoverLimit(event, row.key)}
        onpointerleave={leaveLimit}
        oncontextmenu={(event) => {
          dismissPreview();
          onMetricMenu(event, row.data.id);
        }}
      >
        {#if row.kind === 'quota'}
          <QuotaMetric quota={{ ...row.data, label: title }} {heading} combined {...meter} />
        {:else}
          <ValueMetric label={title} metric={row.data} {heading} resetDates="hidden" {...display} />
        {/if}
      </div>
      {#snippet readings()}
        {#if row.kind === 'quota'}
          {#each row.members as member (member.providerId)}
            {@const name = accountName(member.providerId)}
            <QuotaMetric quota={{ ...member.data, label: name }} {...meter}>
              {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
            </QuotaMetric>
          {/each}
        {:else}
          {#each row.members as member (member.providerId)}
            {@const name = accountName(member.providerId)}
            <ValueMetric
              label={name}
              metric={member.data}
              resetDates="inline"
              resetTarget={expanded === row.key &&
              source === 'rateLimitResets' &&
              member.data.expiriesAt.length
                ? liveReading(member.providerId, name)
                : undefined}
              {...display}
            >
              {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
            </ValueMetric>
          {/each}
        {/if}
      {/snippet}
      {#if expanded === row.key}
        <div class="limit-members" role="group" aria-label={`${title} by account`}>
          {@render readings()}
        </div>
      {:else if preview?.key === row.key}
        <div
          bind:this={previewPanel}
          class="limit-preview"
          role="tooltip"
          aria-label={`${title} by account`}
          style:top={preview.above ? undefined : preview.edge + 'px'}
          style:bottom={preview.above ? preview.edge + 'px' : undefined}
          style:max-height={`calc(100vh - ${preview.edge + 8}px)`}
          onpointerenter={() => clearTimeout(hoverTimer)}
          onpointerleave={leaveLimit}
        >
          <header>
            <strong>{row.data.label}</strong><span
              >{row.count} {row.count === 1 ? 'account' : 'accounts'}</span
            >
          </header>
          <div class="limit-members" inert>{@render readings()}</div>
        </div>
      {/if}
    </div>
  {/each}
  <div class="combined-actions">
    <button
      type="button"
      aria-label={`${showAccounts ? 'Hide' : 'Show'} ${label} accounts`}
      aria-expanded={showAccounts}
      aria-describedby={issues ? warningId : undefined}
      onclick={() => {
        onToggle();
        expanded = null;
        showAccounts = !showAccounts;
      }}
    >
      {#if issues}
        <span id={warningId} class="attention" data-tooltip="Check individual accounts">
          <Icon name="warning" size={12} />{issues}<span hidden>
            of {accounts.length} accounts need attention</span
          >
        </span>
      {/if}
      {accounts.length} accounts
      <Icon name={showAccounts ? 'chevron-up' : 'chevron-down'} size={11} />
    </button>
    {#if hasMore}
      <button
        type="button"
        aria-label={`${showMore ? 'Fewer' : 'More'} ${label} limits`}
        aria-expanded={showMore}
        onclick={() => {
          onToggle();
          if (showMore && rows.some((row) => !row.always && row.key === expanded)) expanded = null;
          showMore = !showMore;
        }}>{showMore ? 'Less' : 'More limits'}</button
      >
    {/if}
  </div>
</section>
{#if showAccounts}
  {@render children()}
{/if}

<style>
  .limit-toggle {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 0;
    background: none;
    border: 0;
    font: inherit;
    color: inherit;
  }
  .limit-toggle:hover,
  .limit-toggle[aria-expanded='true'] {
    color: var(--meter-fill);
  }
  .limit-members {
    margin: 0 10px 6px;
    background: color-mix(in srgb, var(--text) 4%, transparent);
    border-radius: 9px;
  }
  .limit-preview {
    position: fixed;
    z-index: 100;
    inset-inline: 8px;
    overflow-y: auto;
    overscroll-behavior: contain;
    border: 1px solid var(--separator);
    border-radius: 12px;
    color: var(--text);
    background: var(--tray);
    box-shadow: 0 12px 36px rgb(0 0 0 / 28%);
  }
  .limit-preview header {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    padding: 12px 14px 4px;
    font-size: 13px;
  }
  .limit-preview header span {
    font-size: 11px;
    color: var(--secondary);
  }
  .limit-preview .limit-members {
    background: transparent;
    margin: 0 0 4px;
  }
  .limit-members :global(.metric__heading h2),
  .limit-members :global(.value-row > span:first-child) {
    min-width: 0;
  }
  .member {
    display: block;
    font-size: 12px;
    font-weight: 500;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .combined-actions,
  .combined-actions button,
  .attention {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .combined-actions {
    justify-content: space-between;
    padding-top: 3px;
  }
  .combined-actions button,
  .combined-empty {
    padding: 4px 0;
    font-size: 11px;
    color: var(--secondary);
  }
  .combined-actions button:hover {
    color: var(--text);
  }
  .attention {
    color: var(--warning);
  }
</style>
