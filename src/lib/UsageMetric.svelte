<script lang="ts">
  import { onDestroy } from 'svelte';
  import Icon from './Icon.svelte';
  import { formatMetricNumber, formatMetricValue } from './metricFormat';
  import UsagePopover from './UsagePopover.svelte';
  import ModelUsageDetail from './ModelUsageDetail.svelte';
  import type { UsagePeriod } from './types';

  interface Props {
    label: string;
    period: UsagePeriod | null;
    onReport?: (trigger: HTMLButtonElement) => void;
    reportOpen?: boolean;
  }
  let { label, period, onReport, reportOpen }: Props = $props();
  let trigger = $state<HTMLButtonElement>();
  let open = $state(false);
  let pinned = $state(false);
  const hasBreakdown = $derived(!!period?.modelBreakdown?.models.length);
  let showTimer: ReturnType<typeof setTimeout> | undefined;
  let hideTimer: ReturnType<typeof setTimeout> | undefined;

  function reading(value: UsagePeriod | null) {
    if (!value) return 'No data';
    const tokens = formatMetricValue(value.tokens, 'count', 'row', 'tokens');
    if (value.estimatedCostUsd === null) return tokens;
    return `${formatMetricNumber(value.estimatedCostUsd, 'dollars', 'row')} · ${tokens}`;
  }
  function valueTooltip(value: UsagePeriod | null) {
    if (!value) return undefined;
    if (value.modelBreakdown?.models.length) return undefined;
    const note =
      value.estimatedCostUsd !== null && value.costEstimated
        ? 'Estimated locally, so it may be off'
        : undefined;
    const abbreviated =
      Math.abs(value.tokens) >= 1000 || Math.abs(value.estimatedCostUsd ?? 0) >= 1000;
    if (!abbreviated && !note) return undefined;
    const figures = [
      value.estimatedCostUsd === null
        ? undefined
        : formatMetricNumber(value.estimatedCostUsd, 'dollars', 'full'),
      formatMetricValue(value.tokens, 'count', 'full', 'tokens'),
    ].filter(Boolean);
    return [...figures, note].filter(Boolean).join('\n');
  }
  function unknownModelTooltip(models: string[]) {
    const heading = models.length === 1 ? 'Unknown model found' : 'Unknown models found';
    return [heading, ...models.map((model) => `- ${model}`)].join('\n');
  }
  function scheduleShow() {
    if (!hasBreakdown || reportOpen) return;
    keepOpen();
    if (open || showTimer) return;
    showTimer = setTimeout(() => {
      showTimer = undefined;
      if (!document.querySelector('.model-usage-detail[role="dialog"]')) open = true;
    }, 400);
  }
  function scheduleHide() {
    if (showTimer) clearTimeout(showTimer);
    showTimer = undefined;
    if (!pinned && open) {
      keepOpen();
      hideTimer = setTimeout(dismiss, 180);
    }
  }
  function keepOpen() {
    if (hideTimer) clearTimeout(hideTimer);
    hideTimer = undefined;
  }
  function dismiss(restore = false) {
    if (restore) trigger?.focus({ preventScroll: true });
    if (showTimer) clearTimeout(showTimer);
    showTimer = undefined;
    keepOpen();
    open = pinned = false;
  }
  function showDetails() {
    if (!trigger) return;
    if (pinned) return dismiss(true);
    dismiss();
    if (onReport) onReport(trigger);
    else open = pinned = true;
  }
  onDestroy(dismiss);
</script>

<div class="usage-row">
  <span
    >{label}{#if period?.unknownModels?.length}<i
        class="usage-label-warning"
        data-tooltip={unknownModelTooltip(period.unknownModels)}
        aria-label="This period used a model with unknown pricing"
        ><Icon name="warning" size={10} strokeWidth={2.2} /></i
      >{/if}</span
  >
  <button
    type="button"
    bind:this={trigger}
    class:usage-reading-interactive={onReport || hasBreakdown}
    aria-expanded={reportOpen ?? (hasBreakdown ? pinned : undefined)}
    aria-label={onReport ? `${label}: ${reading(period)}. View account usage` : undefined}
    onclick={showDetails}
    data-tooltip={reportOpen ? undefined : valueTooltip(period)}
    disabled={!onReport && !hasBreakdown}
    onmouseenter={scheduleShow}
    onmouseleave={scheduleHide}
    onfocus={scheduleShow}
    onblur={scheduleHide}>{reading(period)}</button
  >
</div>

{#if open && trigger && period?.modelBreakdown}
  <UsagePopover
    title={label}
    {trigger}
    {pinned}
    {dismiss}
    onEnter={keepOpen}
    onLeave={scheduleHide}
  >
    <ModelUsageDetail breakdown={period.modelBreakdown} />
  </UsagePopover>
{/if}

<style>
  :global {
    .usage-row {
      padding: 6px 14px;
      font-size: 12px;
      line-height: 15px;
    }

    .usage-row--condensed {
      padding-top: 2px;
    }

    .usage-row span {
      color: color-mix(in srgb, var(--text) 88%, var(--card));
      font-weight: 600;
    }

    .usage-row strong,
    .usage-row > button {
      font-weight: 450;
      text-align: right;
    }

    .usage-row > button {
      padding: 0;
      border: 0;
      color: inherit;
      background: none;
      font: inherit;
    }

    .usage-row > button:disabled {
      opacity: 1;
    }

    .usage-reading-interactive {
      padding: 0 1px;
      border-radius: 6px;
      outline: none;
      cursor: default;
      transition:
        background-color 120ms ease,
        box-shadow 120ms ease;
    }

    .usage-reading-interactive:hover,
    .usage-reading-interactive[aria-expanded='true'],
    .usage-reading-interactive:focus-visible {
      background: var(--button-hover);
      box-shadow: 0 0 0 4px var(--button-hover);
    }

    .usage-reading-interactive[aria-expanded] {
      cursor: pointer;
    }

    .usage-label-warning {
      display: inline-block;
      margin-left: 4px;
      color: var(--meter-warning);
      font-style: normal;
      font-size: 9px;
      transform: translateY(-1px);
    }

    .usage-divider {
      height: 1px;
      margin: 3px 0 5px;
      background: var(--separator);
    }

    :root[data-density='compact'] .usage-row {
      padding: 3px 14px;
      font-size: 11px;
    }
  }
</style>
