<script lang="ts">
  import { onDestroy, tick, type Snippet } from 'svelte';
  import { flip } from 'svelte/animate';
  import { slide } from 'svelte/transition';
  import { pointerReorder } from './pointerReorder';
  import { reorderFlip, springMotion } from './motion';
  import {
    combinedLimits,
    combinedPlan,
    moveCombinedLimit,
    type AccountReading,
  } from './combinedAccounts';
  import type { ProviderCatalogIndex } from './metrics';
  import type { AppSettings, ResetTarget, UsageHistory } from './types';
  import Icon from './Icon.svelte';
  import ProviderDetails from './ProviderDetails.svelte';
  import QuotaMetric from './QuotaMetric.svelte';
  import ValueMetric from './ValueMetric.svelte';

  interface Props {
    family: string;
    history?: UsageHistory;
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
    children: Snippet;
  }

  let {
    family,
    history,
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
    children,
  }: Props = $props();
  let showAccounts = $state(false);
  let detail = $state<{
    key: string;
    above: boolean;
    edge: number;
    trigger?: HTMLButtonElement;
  } | null>(null);
  let panel = $state<HTMLDivElement>();
  let hoverTimer: ReturnType<typeof setTimeout> | undefined;

  function dismiss(restoreFocus = false) {
    clearTimeout(hoverTimer);
    const trigger = detail?.trigger;
    detail = null;
    if (restoreFocus) trigger?.focus({ preventScroll: true });
  }

  function reveal(button: HTMLButtonElement, key: string, pinned = false) {
    const row = button.closest<HTMLElement>('.limit-row') ?? button;
    const { top, bottom } = row.getBoundingClientRect();
    const above = top > window.innerHeight - bottom;
    // Keep the panel flush with its row when crossing from the meter.
    const edge = Math.floor(above ? window.innerHeight - top : bottom);
    detail = { key, above, edge, trigger: pinned ? button : undefined };
  }

  function hoverLimit(event: PointerEvent, key: string) {
    if (event.pointerType === 'touch' || event.buttons || detail?.trigger) return;
    clearTimeout(hoverTimer);
    if (detail?.key === key) return;
    detail = null;
    const button = event.currentTarget as HTMLButtonElement;
    hoverTimer = setTimeout(() => {
      if (button.isConnected && !document.documentElement.classList.contains('is-reordering'))
        reveal(button, key);
    }, 400);
  }

  function leaveLimit() {
    clearTimeout(hoverTimer);
    if (detail && !detail.trigger) hoverTimer = setTimeout(dismiss, 180);
  }

  async function toggleLimit(trigger: HTMLButtonElement, key: string) {
    const closing = detail?.trigger === trigger;
    dismiss();
    if (closing) return;
    reveal(trigger, key, true);
    await tick();
    panel?.focus({ preventScroll: true });
  }

  function dismissOutside(event: Event) {
    if (
      event.target instanceof Node &&
      (panel?.contains(event.target) || detail?.trigger?.contains(event.target))
    )
      return;
    dismiss();
  }

  onDestroy(dismiss);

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
  const plan = $derived(combinedPlan(accounts));
  const { rows, order } = $derived(
    combinedLimits(accounts, catalog, now, settings.combinedLimitOrder?.[family]),
  );
  function limitSection(always: boolean) {
    const limits = rows
      .filter((row) => row.always === always)
      .sort((a, b) => order.indexOf(a.data.id) - order.indexOf(b.data.id));
    return {
      limits,
      sources: [...new Set(limits.map((row) => row.data.id))],
      group: `combined-limits:${family}:${always ? 'alwaysVisible' : 'onDemand'}`,
    };
  }
  const primary = $derived(limitSection(true));
  const additional = $derived(limitSection(false));

  function move(sources: string[], source: string, target: string) {
    const next = moveCombinedLimit(order, sources, source, target);
    if (next === order) return;
    onCustomizationChange({
      ...settings,
      combinedLimitOrder: { ...settings.combinedLimitOrder, [family]: next },
    });
  }
  const issues = $derived(
    accounts.filter(
      ({ state, snapshot }) =>
        state?.error || state?.stale || snapshot.warnings.length || snapshot.notices.length,
    ).length,
  );
  const refreshing = $derived(accounts.some(({ state }) => state?.refreshing));
  const selected = $derived(detail && rows.find((row) => row.key === detail?.key));
  $effect(() => {
    if (detail && !selected) dismiss();
  });

  function limitTitle(row: (typeof rows)[number]) {
    return row.count === accounts.length
      ? row.data.label
      : `${row.data.label} · ${row.count}/${accounts.length}`;
  }
</script>

<svelte:document onvisibilitychange={() => dismiss()} />
<svelte:window
  onblur={() => dismiss()}
  onresize={() => dismiss()}
  onscrollcapture={(event) => {
    if (detail?.trigger && event.target instanceof Element) {
      const row = detail.trigger.closest('.limit-row') ?? detail.trigger;
      const { top, bottom } = row.getBoundingClientRect();
      if (Math.floor(detail.above ? innerHeight - top : bottom) === detail.edge) return;
    }
    if (detail) dismissOutside(event);
  }}
  onpointerdowncapture={dismissOutside}
  onfocusin={(event) => {
    if (detail?.trigger) dismissOutside(event);
  }}
  onkeydowncapture={(event) => {
    if (!detail?.trigger) clearTimeout(hoverTimer);
    if (!detail || panel?.querySelector('[role="dialog"]')) return;
    if (event.key === 'Escape') {
      event.preventDefault();
      dismiss(true);
    } else if (!detail.trigger) dismiss();
  }}
/>

<section
  class="provider-card combined-limits"
  tabindex="-1"
  aria-label={`Combined ${label} limits`}
>
  <div class="caption">
    <button
      type="button"
      class="accounts"
      aria-label={`${showAccounts ? 'Hide' : 'Show'} ${label} accounts`}
      aria-expanded={showAccounts}
      aria-describedby={issues ? warningId : undefined}
      data-tooltip={showAccounts
        ? undefined
        : issues
          ? 'View accounts that need attention'
          : 'Percentages average the accounts reporting each limit. Reset times show the next account to reset.'}
      onclick={() => {
        dismiss();
        onToggle();
        showAccounts = !showAccounts;
      }}
    >
      {#if showAccounts}
        <Icon name="chevron-left" size={11} /> Back to summary
      {:else}
        {accounts.length} accounts
        {#if issues}
          <span class="attention"><Icon name="warning" size={12} /></span>
        {:else if refreshing}
          <span class="provider-refreshing" aria-label="Refreshing"
            ><Icon name="refresh" size={12} /></span
          >
        {:else}
          <Icon name="chevron-right" size={10} />
        {/if}
      {/if}
    </button>
    {#if issues}<span id={warningId} hidden
        >{issues} of {accounts.length} accounts need attention</span
      >{/if}
    {#if plan && !showAccounts}<span class="plan" title={plan}>{plan}</span>{/if}
  </div>
  {#if !showAccounts}
    {#snippet limitRows({ limits, sources, group }: ReturnType<typeof limitSection>)}
      {#each limits as row (row.key)}
        {@const source = row.data.id}
        {@const movable =
          sources.length > 1 && limits.find((item) => item.data.id === source) === row}
        {@const title = limitTitle(row)}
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
            touchGripOnly: true,
            onReorder: (target) => move(sources, source, target),
            onStart: () => {
              dismiss();
              onReorderStart();
            },
            onEnd: onReorderEnd,
          }}
          animate:flip={reorderFlip(reducedMotion)}
        >
          {#snippet heading()}
            <button
              type="button"
              class="limit-toggle"
              data-reorder-handle={movable ? '' : undefined}
              aria-label={`${title} by account`}
              aria-describedby={movable ? 'reorder-instructions' : undefined}
              aria-keyshortcuts={movable ? 'Alt+ArrowUp Alt+ArrowDown' : undefined}
              aria-expanded={!!detail?.trigger && selected === row}
              onpointerenter={(event) => hoverLimit(event, row.key)}
              onpointerleave={leaveLimit}
              onclick={(event) => toggleLimit(event.currentTarget, row.key)}
            >
              <span data-reorder-touch-handle={movable ? '' : undefined}>{row.data.label}</span>
              {#if row.count !== accounts.length}<small>{row.count}/{accounts.length}</small>{/if}
            </button>
          {/snippet}
          <div
            class="limit-row"
            class:active={selected === row}
            role="group"
            aria-label={`${title} options`}
            oncontextmenu={(event) => {
              dismiss();
              onMetricMenu(event, row.data.id);
            }}
          >
            {#if row.kind === 'quota'}
              <QuotaMetric quota={row.data} {heading} combined compact {...meter} />
            {:else}
              <ValueMetric
                label={title}
                metric={row.data}
                {heading}
                resetDates="hidden"
                {...display}
              />
            {/if}
          </div>
        </div>
      {/each}
    {/snippet}
    {#snippet extraLimits()}
      {@render limitRows(additional)}
    {/snippet}
    <div transition:slide={springMotion(reducedMotion)}>
      {#if !rows.length}
        <div class="combined-empty">{refreshing ? 'Refreshing…' : 'No limits available'}</div>
      {/if}
      {@render limitRows(primary)}
      <ProviderDetails
        id={family}
        {history}
        {settings}
        {catalog}
        {reducedMotion}
        combined={{
          limits: additional.limits.length ? extraLimits : undefined,
          hasVisibleLimits: primary.limits.length > 0,
        }}
        onToggle={() => {
          dismiss();
          onToggle();
        }}
      />
    </div>
    {#if detail && selected}
      {@const pinned = !!detail.trigger}
      <div
        bind:this={panel}
        class="limit-preview"
        role={pinned ? 'group' : 'tooltip'}
        tabindex="-1"
        aria-label={`${limitTitle(selected)} by account`}
        style:top={detail.above ? undefined : detail.edge + 'px'}
        style:bottom={detail.above ? detail.edge + 'px' : undefined}
        style:max-height={`calc(100vh - ${detail.edge + 8}px)`}
        onpointerenter={() => clearTimeout(hoverTimer)}
        onpointerleave={leaveLimit}
      >
        <header>
          <strong>{selected.data.label}</strong>
          <span>{selected.count} {selected.count === 1 ? 'account' : 'accounts'}</span>
          {#if pinned}
            <button type="button" aria-label="Close account details" onclick={() => dismiss(true)}>
              <Icon name="close" size={12} />
            </button>
          {/if}
        </header>
        <div class="limit-members" inert={!pinned}>
          {#if selected.kind === 'quota'}
            {#each selected.members as member (member.providerId)}
              {@const name = accountName(member.providerId)}
              <QuotaMetric quota={{ ...member.data, label: name }} compact {...meter}>
                {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
              </QuotaMetric>
            {/each}
          {:else}
            {#each selected.members as member (member.providerId)}
              {@const name = accountName(member.providerId)}
              <ValueMetric
                label={name}
                metric={member.data}
                resetDates="inline"
                resetTarget={pinned &&
                selected.data.id === 'rateLimitResets' &&
                member.data.expiriesAt.length
                  ? liveReading(member.providerId, name)
                  : undefined}
                {...display}
              >
                {#snippet heading()}<span class="member" title={name}>{name}</span>{/snippet}
              </ValueMetric>
            {/each}
          {/if}
        </div>
      </div>
    {/if}
  {/if}
</section>
{#if showAccounts}
  <div transition:slide={springMotion(reducedMotion)}>
    {@render children()}
  </div>
{/if}

<style>
  .accounts,
  .limit-toggle,
  .limit-preview header button {
    cursor: pointer;
    border: 0;
    background: none;
  }
  .caption,
  .accounts,
  .limit-preview header {
    display: flex;
    align-items: center;
    gap: 6px;
    color: var(--secondary);
    font-size: 11px;
  }
  .caption {
    justify-content: space-between;
    padding: 0 6px;
    min-height: 24px;
  }
  .accounts {
    flex-shrink: 0;
    gap: 3px;
    padding: 4px 0;
    font-weight: 500;
  }
  .accounts::after {
    left: 0;
    transform-origin: left;
    translate: 50% 0;
  }
  .accounts:hover,
  .limit-preview button:hover {
    color: var(--text);
  }
  .attention {
    display: flex;
    color: var(--warning);
  }
  .caption .plan,
  .limit-toggle span,
  .member,
  .limit-preview strong {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
  .combined-empty {
    padding: 6px;
    color: var(--secondary);
    font-size: 12px;
  }
  .limit-row {
    position: relative;
    cursor: pointer;
    border-radius: 7px;
  }
  .limit-row.active,
  .limit-row:has(:global(.limit-toggle:hover)),
  .limit-row:not(:hover):has(:global(.limit-toggle:focus-visible)) {
    background: var(--button-hover);
  }
  .limit-toggle {
    display: flex;
    align-items: baseline;
    min-width: 0;
    gap: 4px;
    padding: 0;
    color: inherit;
    font: inherit;
    text-align: left;
    transform: none;
  }
  .limit-toggle::before {
    content: '';
    position: absolute;
    inset: 0;
    z-index: 1;
  }
  /* Keep touch drags on the label so swiping the meter can still scroll. */
  .limit-toggle span {
    position: relative;
    z-index: 1;
    line-height: 22px;
  }
  .limit-toggle small {
    color: var(--secondary);
    font-size: 10px;
    font-weight: 400;
  }
  .limit-row :global(.value-row) {
    padding: 0 6px;
    min-height: var(--limit-height, 31px);
    align-items: center;
  }
  .limit-row :global(.value-row > span:first-child),
  .limit-members :global(.value-row > span:first-child) {
    display: flex;
    min-width: 0;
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
    box-shadow: 0 8px 24px rgb(0 0 0 / 22%);
    animation: model-detail-in 120ms ease-out both;
  }
  .limit-preview header {
    padding: 8px 14px;
    min-height: 38px;
    border-bottom: 1px solid var(--separator);
  }
  .limit-preview strong {
    margin-right: auto;
    font-size: 12px;
    color: var(--text);
  }
  .limit-preview header span {
    white-space: nowrap;
  }
  .limit-preview header button {
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border-radius: 5px;
    color: inherit;
  }
  .limit-preview header button:hover {
    background: var(--button-hover);
  }
  .limit-members {
    --limit-label: 38%;
    --limit-padding: 14px;
    padding: 4px 0;
  }
  .member {
    font-size: 12px;
    font-weight: 500;
  }
  :global(:root[data-density='compact']) .combined-limits {
    --limit-height: 26px;
  }
</style>
