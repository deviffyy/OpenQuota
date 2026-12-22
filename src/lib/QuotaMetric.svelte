<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';
  import { formatMetricNumber, formatMoney } from './metricFormat';
  import {
    formatLimit,
    formatReset,
    isFreshSessionWindow,
    paceTooltip,
    level,
    projectPace,
  } from './pacing';
  import type { QuotaWindow } from './types';

  interface Props {
    quota: QuotaWindow;
    heading?: Snippet;
    now: number;
    usageDisplay: 'used' | 'left';
    resetDisplay: 'countdown' | 'exact';
    timeFormat: 'system' | 'twelveHour' | 'twentyFourHour';
    alwaysShowPacing: boolean;
    isSessionWindow?: boolean;
    combined?: boolean;
    compact?: boolean;
    onToggleUsage: () => void;
    onToggleReset: () => void;
  }

  let {
    quota,
    heading,
    now,
    usageDisplay,
    resetDisplay,
    timeFormat,
    alwaysShowPacing,
    isSessionWindow = false,
    combined = false,
    compact = false,
    onToggleUsage,
    onToggleReset,
  }: Props = $props();
  const used = $derived(Math.min(100, Math.max(0, quota.usedPercent)));
  const remaining = $derived(Math.max(0, 100 - used));
  function percentage(value: number) {
    if (compact && value > 0 && value < 0.5) return '<1%';
    if (compact && value >= 99.5 && value < 100) return '>99%';
    return value.toFixed(0) + '%';
  }
  const countUnit = $derived(quota.unit?.trim() || 'requests');
  const estimateNote = $derived(
    quota.sourceNote?.trim() || 'Estimated from local usage data and may differ from billed usage.',
  );
  const balance = $derived(
    combined
      ? ((quota.limitValue ?? 0) * remaining) / 100
      : Math.max(0, (quota.limitValue ?? 0) - (quota.usedValue ?? 0)),
  );
  const reading = $derived.by(() => {
    if (quota.format === 'count' && quota.usedValue !== null && quota.limitValue !== null) {
      const value = usageDisplay === 'left' ? balance : quota.usedValue;
      return `${value.toFixed(0)} ${countUnit} ${usageDisplay}`;
    }
    if (quota.format === 'dollars' && quota.usedValue !== null) {
      if (usageDisplay === 'left' && quota.limitValue !== null) {
        return `${formatMoney(balance, quota.unit)} left`;
      }
      return `${formatMoney(quota.usedValue, quota.unit)} spent`;
    }
    return `${percentage(usageDisplay === 'used' ? used : remaining)} ${usageDisplay}`;
  });
  const compactValue = $derived.by(() => {
    if (quota.format === 'percent' || quota.usedValue === null) return reading;
    const amount = usageDisplay === 'left' && quota.limitValue !== null ? balance : quota.usedValue;
    if (quota.format === 'dollars' && quota.unit) return formatMoney(amount, quota.unit);
    return formatMetricNumber(amount, quota.format, 'row');
  });
  const readingTooltip = $derived.by(() => {
    if (quota.format === 'count' && quota.usedValue !== null && quota.limitValue !== null) {
      const opposite = usageDisplay === 'left' ? quota.usedValue : balance;
      return `${opposite.toFixed(0)} ${countUnit} ${usageDisplay === 'left' ? 'used' : 'left'}`;
    }
    if (quota.format === 'dollars' && quota.usedValue !== null) {
      if (usageDisplay === 'left') return `${formatMoney(quota.usedValue, quota.unit)} spent`;
      if (quota.limitValue !== null) return `${formatMoney(balance, quota.unit)} left`;
      return null;
    }
    return usageDisplay === 'left' ? `${percentage(used)} used` : `${percentage(remaining)} left`;
  });
  const fillPercent = $derived.by(() => {
    if (
      !combined &&
      quota.format === 'dollars' &&
      quota.usedValue !== null &&
      quota.limitValue !== null &&
      quota.limitValue > 0
    ) {
      const displayed = usageDisplay === 'left' ? balance : quota.usedValue;
      return Math.min(
        100,
        Math.max(0, ((Math.round(displayed * 100) / 100) * 100) / quota.limitValue),
      );
    }
    const value = usageDisplay === 'used' ? used : remaining;
    return compact ? value : Math.round(value);
  });
  const freshSession = $derived(isFreshSessionWindow(quota, now, isSessionWindow));
  // Distinct accounts can reset at different times. One pace projection
  // against the earliest reset would misrepresent every other account.
  const pace = $derived(combined && remaining > 0 ? level() : projectPace(quota, now));
  const paceDetail = $derived(paceTooltip(pace));
  const roundedUsed = $derived(Math.round(used));
  const severity = $derived(
    pace.severity === 'level'
      ? roundedUsed >= 90
        ? 'critical'
        : roundedUsed >= 80
          ? 'warning'
          : 'normal'
      : pace.severity === 'healthy'
        ? 'normal'
        : pace.severity === 'close'
          ? 'warning'
          : 'critical',
  );
  const showPace = $derived(
    pace.severity === 'close' ||
      pace.severity === 'runningOut' ||
      pace.severity === 'spent' ||
      (alwaysShowPacing && pace.severity === 'healthy'),
  );
  const paceLabel = $derived.by(() => {
    if (pace.severity === 'spent') return 'Limit reached';
    if (pace.severity === 'runningOut')
      return pace.runOutAt === null
        ? null
        : formatLimit(pace.runOutAt, now, resetDisplay, timeFormat);
    if (pace.projectedUsedPercent === null) return null;
    const left = Math.max(0, 100 - pace.projectedUsedPercent);
    return pace.severity === 'close' ? `~${Math.max(1, Math.round(left))}% spare` : paceDetail;
  });
  const paceTickPercent = $derived(
    pace.evenPacePercent === null
      ? null
      : usageDisplay === 'left'
        ? 100 - pace.evenPacePercent
        : pace.evenPacePercent,
  );
  const reset = $derived(formatReset(quota.resetsAt, now, resetDisplay, timeFormat));
  const resetTooltip = $derived(
    quota.resetsAt
      ? formatReset(
          quota.resetsAt,
          now,
          resetDisplay === 'countdown' ? 'exact' : 'countdown',
          timeFormat,
        )
      : null,
  );
</script>

<section class="metric" class:compact aria-label={`${quota.label} quota`}>
  <div class="metric__heading">
    <h2>
      {#if heading}{@render heading()}{:else}{quota.label}{/if}
      {#if quota.estimated}
        <span
          class="metric-estimate"
          data-tooltip={estimateNote}
          aria-label="Estimated quota"
          role="img"><Icon name="about" size={11} strokeWidth={1.9} /></span
        >
      {/if}
    </h2>
    {#if showPace && !compact}
      {#if pace.severity === 'spent' || pace.severity === 'runningOut'}
        {#if pace.severity === 'runningOut' && paceLabel}
          <button
            type="button"
            class="pace-warning"
            data-tooltip={paceDetail ?? undefined}
            aria-label={paceLabel}
            onclick={onToggleReset}
            ><span class="pace-warning__icon"
              ><Icon name="flame-filled" size={11} strokeWidth={1.8} /></span
            >{paceLabel}</button
          >
        {:else}
          <span
            class="pace-warning"
            data-tooltip={paceDetail ?? undefined}
            aria-label={pace.severity === 'spent' ? 'Limit reached' : 'Will reach limit'}
            ><span class="pace-warning__icon"
              ><Icon name="flame-filled" size={11} strokeWidth={1.8} /></span
            >{paceLabel ?? ''}</span
          >
        {/if}
      {:else if paceLabel}
        <span data-tooltip={pace.severity === 'close' ? (paceDetail ?? undefined) : undefined}
          >{paceLabel}</span
        >
      {/if}
    {/if}
  </div>

  <div class="meter-shell" data-tooltip={paceDetail ?? undefined}>
    <div
      class="meter meter--{severity}"
      role="progressbar"
      aria-label={`${quota.label} used`}
      aria-valuemin="0"
      aria-valuemax="100"
      aria-valuenow={used}
    >
      <span
        class="meter__fill"
        class:meter__fill--visible={fillPercent > 0}
        style={`--fill-percent: ${fillPercent}%`}
      ></span>
    </div>
    {#if showPace && paceTickPercent !== null}
      <span
        class="meter__pace"
        style={`--pace-percent: ${Math.min(100, Math.max(0, paceTickPercent))}%`}
        aria-hidden="true"
      ></span>
    {/if}
  </div>

  <div class="metric__reading">
    <button
      type="button"
      aria-label={compact ? reading : undefined}
      data-tooltip={compact && reading !== compactValue ? reading : (readingTooltip ?? undefined)}
      onclick={onToggleUsage}
    >
      {compact ? compactValue : reading}
    </button>
    {#if freshSession}
      <span data-tooltip="Sessions start after you send your first message.">Not started</span>
    {:else}
      <button
        type="button"
        aria-label={compact ? reset : undefined}
        data-tooltip={resetTooltip ?? undefined}
        onclick={onToggleReset}
      >
        {compact ? formatReset(quota.resetsAt, now, resetDisplay, timeFormat, 'compact') : reset}
      </button>
    {/if}
  </div>
</section>

<style>
  .metric.compact {
    display: grid;
    grid-template-columns: var(--limit-label, 27%) minmax(0, 1fr) 56px 53px;
    gap: 6px;
    align-items: center;
    padding: 3px var(--limit-padding, 6px);
    min-height: var(--limit-height, 31px);
  }
  .compact .metric__heading h2 {
    display: flex;
    align-items: center;
    min-width: 0;
    font-weight: 550;
    font-size: 12px;
  }
  .compact .metric__reading {
    display: contents;
    font-size: 11px;
    line-height: 14px;
  }
  .compact .metric__reading button {
    position: relative;
    z-index: 1;
    min-height: 22px;
    text-align: right;
    white-space: pre;
  }
  .compact .metric__reading button:last-child::after {
    left: auto;
    right: 0;
    translate: 50% 0;
  }
  .compact .meter-shell {
    margin: 0;
  }
  .compact .meter__fill--visible {
    width: max(2px, var(--fill-percent));
  }

  :global {
    .metric__heading .pace-warning {
      display: inline-flex;
      align-items: center;
      gap: 3px;
      margin: 0;
      padding: 0;
      border: 0;
      color: var(--secondary);
      background: transparent;
      font: inherit;
      font-size: 13px;
      line-height: 17px;
    }

    .metric__heading .metric-estimate {
      display: inline-flex;
      margin-left: 3px;
      color: var(--secondary);
      vertical-align: -1px;
    }

    .metric__heading .pace-warning__icon {
      color: var(--meter-critical);
    }

    .meter__fill {
      position: absolute;
      inset: 0 auto 0 0;
      width: 0;
      border-radius: inherit;
      background: var(--meter-fill);
      transition:
        width var(--motion-switch),
        background-color var(--motion-switch);
    }

    .meter__fill--visible {
      width: max(5px, var(--fill-percent));
    }

    .meter--warning .meter__fill {
      background: var(--meter-warning);
    }

    .meter--critical .meter__fill {
      background: var(--meter-critical);
    }

    .meter__pace {
      position: absolute;
      top: -2px;
      left: clamp(1px, var(--pace-percent), calc(100% - 1px));
      width: 2px;
      height: 9px;
      border-radius: 2px;
      background: var(--secondary);
      transform: translateX(-1px);
    }

    .metric__reading strong {
      color: var(--text);
      font-weight: 450;
    }

    .metric__reading button {
      padding: 0;
      border: 0;
      border-radius: 6px;
      color: inherit;
      background: none;
      cursor: pointer;
      transition:
        color 120ms ease,
        background-color 120ms ease;
    }

    .metric__reading button:first-child {
      color: var(--text);
      font-weight: 500;
    }

    .metric__reading button:hover,
    .metric__reading button:focus-visible {
      background: var(--button-hover);
      box-shadow: 0 0 0 3px var(--button-hover);
    }
  }
</style>
