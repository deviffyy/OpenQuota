<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  let {
    trigger,
    pinned,
    title,
    heading,
    info,
    onEnter,
    onLeave,
    dismiss,
    children,
  }: {
    trigger: HTMLButtonElement;
    pinned: boolean;
    title: string;
    heading?: string;
    info?: string;
    onEnter: () => void;
    onLeave: () => void;
    dismiss: (restore?: boolean) => void;
    children: Snippet;
  } = $props();

  let panel = $state<HTMLDivElement>();
  let bounds = $derived(trigger.getBoundingClientRect());
  const above = $derived(bounds.top > innerHeight - bounds.bottom);
  const edge = $derived(Math.max(8, Math.floor(above ? innerHeight - bounds.top : bounds.bottom)));
  $effect(() => {
    if (pinned) panel?.focus({ preventScroll: true });
  });

  function outside(event: Event) {
    if (!(event.target instanceof Node)) return;
    if (panel?.contains(event.target) || trigger.contains(event.target)) return;
    if (event.target instanceof Element && event.target.closest('.select-menu__list')) return;
    if (event.type === 'scroll') {
      const next = trigger.getBoundingClientRect();
      if (next.top === bounds.top) return;
      // Expanding a card can scroll its clipped rows until the slide settles.
      if (
        event.target instanceof Element &&
        event.target.contains(trigger) &&
        getComputedStyle(event.target).overflowY === 'hidden'
      ) {
        bounds = next;
        return;
      }
    }
    dismiss();
  }
</script>

<svelte:document onvisibilitychange={() => dismiss()} />
<svelte:window
  onblur={() => dismiss()}
  onresize={() => dismiss()}
  onpointerdowncapture={outside}
  onfocusin={outside}
  onscrollcapture={outside}
  onkeydowncapture={(event) => {
    if (event.key !== 'Escape' || panel?.querySelector('[role="combobox"][aria-expanded="true"]'))
      return;
    event.preventDefault();
    dismiss(pinned);
  }}
/>

<div
  bind:this={panel}
  class="model-usage-detail"
  tabindex="-1"
  role={pinned ? 'dialog' : 'tooltip'}
  aria-label={title + (info ? ' account usage' : ' model usage')}
  style:top={above ? undefined : edge + 'px'}
  style:bottom={above ? edge + 'px' : undefined}
  style:max-height={`calc(100vh - ${edge + 8}px)`}
  onpointerenter={onEnter}
  onpointerleave={onLeave}
>
  <header>
    <h3>{heading ?? title}</h3>
    {#if info}
      <span class="report-info" role="img" aria-label={info} data-tooltip={info}>
        <Icon name="about" size={13} strokeWidth={1.9} />
      </span>
    {/if}
    {#if pinned}<button type="button" aria-label="Close usage details" onclick={() => dismiss(true)}
        ><Icon name="close" size={12} /></button
      >{/if}
  </header>
  {@render children()}
</div>

<style>
  header {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
    margin-bottom: 10px;
  }
  .report-info {
    display: flex;
    align-items: center;
    height: 18px;
    position: static;
    color: var(--secondary);
    cursor: help;
  }
  .report-info::after {
    box-sizing: border-box;
    top: calc(100% + 4px);
    left: 0;
    max-width: 100%;
    transform: translateY(-2px) scale(0.97);
    transform-origin: top left;
  }
  .report-info:hover::after {
    transform: none;
  }
  header button {
    margin-left: auto;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    padding: 0;
    border: 0;
    background: none;
    border-radius: 5px;
    color: var(--secondary);
    cursor: pointer;
  }
  header button:hover {
    background: var(--button-hover);
    color: var(--text);
  }
  :global {
    .model-usage-detail {
      position: fixed;
      right: 8px;
      z-index: 100;
      box-sizing: border-box;
      width: min(280px, calc(100vw - 16px));
      overscroll-behavior: contain;
      outline: none;
      max-height: calc(100vh - 16px);
      padding: 14px;
      overflow-y: auto;
      border: 1px solid var(--separator);
      border-radius: 12px;
      color: var(--text);
      background: color-mix(in srgb, var(--tray) 97%, transparent);
      box-shadow: 0 12px 36px rgba(0, 0, 0, 0.28);
      animation: model-detail-in 120ms ease-out both;
    }

    .model-usage-detail h3 {
      margin: 0;
      font-size: 13px;
      font-weight: 650;
      line-height: 17px;
    }

    .model-usage-list {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
    }

    .model-usage-row {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 2px;
      padding: 6px 0;
    }

    .model-usage-primary,
    .model-usage-secondary {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 8px;
      font-size: 11px;
      line-height: 14px;
    }

    .model-usage-primary strong {
      overflow: hidden;
      font-weight: 650;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .model-usage-primary span,
    .model-usage-secondary span {
      font-variant-numeric: tabular-nums;
      white-space: nowrap;
    }

    .model-usage-secondary {
      color: var(--secondary);
    }

    .model-usage-meter {
      height: 5px;
      margin-top: 2px;
      overflow: hidden;
      border-radius: 999px;
      background: var(--meter-track);
    }

    .model-usage-meter i {
      display: block;
      height: 100%;
      border-radius: inherit;
      background: var(--meter-fill);
    }

    .model-usage-detail > p {
      margin: 8px 0 0;
      color: var(--secondary);
      font-size: 10px;
      line-height: 13px;
      text-align: center;
    }

    @keyframes model-detail-in {
      from {
        opacity: 0;
        transform: translateY(-2px) scale(0.98);
      }
      to {
        opacity: 1;
        transform: translateY(0) scale(1);
      }
    }

    :root[data-density='compact'] .model-usage-detail h3 {
      font-size: 12px;
    }

    :root[data-density='compact'] .model-usage-primary,
    :root[data-density='compact'] .model-usage-secondary {
      font-size: 10px;
    }

    :root[data-density='compact'] .model-usage-row {
      padding: 4px 0;
    }
  }
</style>
