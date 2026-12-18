<script lang="ts">
  import { projectZeroWaste, subscriptionDeadline } from './zeroWaste';
  import type { AppSettings, ProviderSnapshot } from './types';

  interface Props {
    snapshot: ProviderSnapshot;
    settings: AppSettings;
    now: number;
  }
  let { snapshot, settings, now }: Props = $props();
  const projections = $derived(
    snapshot.quotas
      .filter((quota) => quota.resetsAt || quota.usedPercent > 0)
      .map((quota) => projectZeroWaste(quota, now)),
  );
  const visible = $derived(
    projections.filter(
      (projection) => projection.status !== 'unknown' || projection.quota.resetsAt,
    ),
  );
  const subscription = $derived(
    subscriptionDeadline(settings.subscriptionEnds?.[snapshot.providerId], now),
  );

  function formatLocal(value: number, allDay = false) {
    const date = new Date(value);
    const time = date.toLocaleTimeString([], {
      hour: 'numeric',
      minute: '2-digit',
      hour12: settings.timeFormat === 'system' ? undefined : settings.timeFormat === 'twelveHour',
    });
    const day = new Intl.DateTimeFormat(undefined, {
      month: 'short',
      day: 'numeric',
      ...(allDay ? {} : {}),
    }).format(date);
    return allDay ? day : `${day} at ${time}`;
  }

  function startLabel(status: string, startBy: number | null) {
    if (status === 'spent') return 'All used';
    if (status === 'startNow') return 'Start now';
    if (startBy === null) return 'No reset';
    return formatLocal(startBy);
  }

  function relative(value: number) {
    const remaining = value - now;
    if (remaining <= 0) return 'ended';
    const days = Math.floor(remaining / 86_400_000);
    const hours = Math.floor((remaining % 86_400_000) / 3_600_000);
    if (days > 0) return `in ${days}d ${hours}h`;
    const minutes = Math.max(1, Math.ceil((remaining % 3_600_000) / 60_000));
    return hours > 0 ? `in ${hours}h ${minutes}m` : `in ${minutes}m`;
  }

  function remainingLabel(percent: number) {
    return `${Math.round(percent)}% left`;
  }
</script>

{#if visible.length > 0 || subscription}
  <div class="zero-waste" aria-label="Zero-Waste Calculator">
    {#if subscription}
      <div class="zero-waste__row">
        <span class="zero-waste__label">Subscription ends</span>
        <span
          class="zero-waste__badge zero-waste__badge--{subscription.tone}"
          data-tooltip={new Date(subscription.endsAt).toLocaleString()}
        >
          {formatLocal(subscription.endsAt, true)}{subscription.daysLeft >= 0
            ? ` · ${relative(subscription.endsAt)}`
            : ' · ended'}
        </span>
      </div>
    {/if}
    {#each visible as projection (projection.quota.id)}
      <div class="zero-waste__row">
        <span class="zero-waste__label">
          <strong>Start Using By</strong>
          <small>{projection.quota.label} · {remainingLabel(projection.remainingPercent)}</small>
        </span>
        <span
          class="zero-waste__badge zero-waste__badge--{projection.status === 'startNow'
            ? 'warning'
            : projection.status === 'spent'
              ? 'neutral'
              : projection.status === 'scheduled'
                ? 'positive'
                : 'neutral'}"
          data-tooltip={projection.hoursNeeded !== null
            ? `Needs about ${projection.hoursNeeded.toFixed(1)}h of usage at your current pace`
            : undefined}
        >
          {startLabel(projection.status, projection.startBy)}
        </span>
      </div>
    {/each}
  </div>
{/if}

<style>
  :global {
    .zero-waste {
      margin: 6px 12px 4px;
      padding: 6px 9px;
      border-radius: 9px;
      background: var(--meter-track);
    }

    .zero-waste__row {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 2px 0;
      font-size: 11px;
      line-height: 15px;
    }

    .zero-waste__label {
      display: flex;
      min-width: 0;
      flex-direction: column;
      color: color-mix(in srgb, var(--text) 88%, var(--card));
      font-weight: 600;
    }

    .zero-waste__label small {
      color: var(--secondary);
      font-size: 10px;
      font-weight: 500;
    }

    .zero-waste__badge {
      flex: 0 0 auto;
      max-width: 62%;
      overflow: hidden;
      padding: 2px 7px;
      border-radius: 999px;
      color: var(--secondary);
      background: var(--button-hover);
      font-weight: 600;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .zero-waste__badge--positive {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 12%, transparent);
    }

    .zero-waste__badge--warning {
      color: var(--meter-warning);
      background: color-mix(in srgb, var(--meter-warning) 12%, transparent);
    }

    .zero-waste__badge--danger {
      color: var(--meter-critical);
      background: color-mix(in srgb, var(--meter-critical) 12%, transparent);
    }
  }
</style>
