<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import UsagePopover from './UsagePopover.svelte';
  import UsageMetric from './UsageMetric.svelte';
  import ReportBreakdown from './ReportBreakdown.svelte';
  import { activityBreakdown, profileActivity } from './backend';
  import { formatMetricValue } from './metricFormat';
  import type { ActivityBreakdown, ProfileActivity, UsagePeriod } from './types';

  const labels = { today: 'Today', yesterday: 'Yesterday', last30Days: 'Last 30 Days' };
  type Period = keyof typeof labels;
  const periods: Period[] = ['today', 'yesterday', 'last30Days'];
  const reports = ['models', 'credits', 'profile'] as const;
  type Report = (typeof reports)[number];

  let {
    providerId,
    refreshedAt,
    now,
    profileOnly = false,
    local,
  }: {
    providerId: string;
    refreshedAt: string;
    now: number;
    profileOnly?: boolean;
    local?: { window: Period; label: string; period: UsagePeriod | null };
  } = $props();

  let models = $state<ActivityBreakdown>();
  let credits = $state<ActivityBreakdown>();
  let profile = $state<ProfileActivity>();
  let pending = $state<Partial<Record<Report, boolean>>>({});
  let errors = $state<Partial<Record<Report, string>>>({});
  const primary = $derived(profileOnly ? 'profile' : 'models');
  let selected = $state<Report>('models');
  const reportInfo = $derived(
    selected === 'profile'
      ? 'Profile totals may include other workspaces.'
      : selected === 'credits'
        ? `Credits by ${credits?.group ?? 'product or model'}. Excluded from local spend.`
        : 'Model usage in this workspace.',
  );
  let detail = $state<{
    period: Period;
    trigger: HTMLButtonElement;
    pinned: boolean;
  }>();
  let timer: ReturnType<typeof setTimeout> | undefined;

  const dates = $derived(
    Array.from({ length: 30 }, (_, index) =>
      new Date(now - index * 86_400_000).toISOString().slice(0, 10),
    ),
  );
  function days(period: Period) {
    return period === 'last30Days' ? dates : [dates[period === 'today' ? 0 : 1]];
  }
  function reading(period: Period) {
    const counts = days(period)
      .map((day) => (profileOnly ? profile?.daily[day] : models?.days[day]?.textTokens))
      .filter((count): count is number => count !== undefined);
    if (!counts.length) return;
    const total = counts.reduce((sum, count) => sum + count, 0);
    const coverage = period === 'last30Days' ? ` · ${counts.length} of 30 days reported` : '';
    return {
      value: formatMetricValue(total, 'count', 'row', 'tokens'),
      exact: formatMetricValue(total, 'count', 'full', 'tokens') + coverage,
    };
  }
  const month = $derived(reading('last30Days'));
  const showPeriods = $derived(!!month || (!errors[primary] && !models && !profile));
  const visiblePeriods: Period[] = $derived(showPeriods ? periods : ['last30Days']);

  // The CLI-managed browser session can report profile totals, never workspace totals.
  onMount(() => {
    if (!local) void load(primary);
  });
  onDestroy(() => clearTimeout(timer));

  async function load(kind: Report) {
    if (pending[kind] || (kind === 'profile' ? profile : kind === 'models' ? models : credits))
      return;
    pending[kind] = true;
    errors[kind] = '';
    try {
      if (kind === 'profile') profile = await profileActivity(providerId, refreshedAt, profileOnly);
      else if (kind === 'models')
        models = await activityBreakdown(providerId, refreshedAt, kind, true);
      else credits = await activityBreakdown(providerId, refreshedAt, kind);
    } catch (cause) {
      errors[kind] = typeof cause === 'string' ? cause : 'Could not load usage.';
    } finally {
      pending[kind] = false;
    }
  }

  function dismiss(restore = false) {
    clearTimeout(timer);
    if (restore) detail?.trigger.focus({ preventScroll: true });
    detail = undefined;
  }
  function reveal(trigger: HTMLButtonElement, period: Period, pinned: boolean) {
    clearTimeout(timer);
    if (detail?.pinned && detail.trigger === trigger) return dismiss(true);
    detail = { period, trigger, pinned };
    selected = primary;
    if (pinned) void load(primary);
  }
  function preview(event: PointerEvent, period: Period) {
    if (event.pointerType === 'touch' || event.buttons || detail?.pinned) return;
    clearTimeout(timer);
    const trigger = event.currentTarget as HTMLButtonElement;
    timer = setTimeout(() => {
      if (
        trigger.isConnected &&
        !document.documentElement.classList.contains('is-reordering') &&
        !document.querySelector('.model-usage-detail[role="dialog"]')
      )
        reveal(trigger, period, false);
    }, 400);
  }
  function leave() {
    clearTimeout(timer);
    if (detail && !detail.pinned) timer = setTimeout(dismiss, 180);
  }
</script>

{#if local}
  <UsageMetric
    label={local.label}
    period={local.period}
    reportOpen={!!detail?.pinned}
    onReport={(trigger) => reveal(trigger, local.window, true)}
  />
{:else}
  {@const source = profileOnly ? 'Profile tokens' : 'Workspace tokens'}
  <div
    class="account-usage"
    role="group"
    aria-label={source + ' (UTC)'}
    aria-busy={pending[primary]}
  >
    {#each visiblePeriods as period (period)}
      {@const result = period === 'last30Days' ? month : reading(period)}
      {@const fallback = showPeriods
        ? month
          ? 'Not reported'
          : 'Loading…'
        : errors[primary]
          ? 'Unavailable'
          : 'View details'}
      <div class="usage-row">
        <span>{showPeriods ? labels[period] : 'Usage'}</span>
        <button
          type="button"
          class="usage-reading-interactive"
          aria-label={`${labels[period]}: ${result?.exact ?? fallback}. ${source} (UTC)`}
          aria-expanded={detail?.period === period && detail.pinned}
          onpointerenter={(event) => preview(event, period)}
          onpointerleave={leave}
          onclick={(event) => reveal(event.currentTarget, period, true)}
        >
          {result?.value ?? (showPeriods ? (month ? '—' : '…') : fallback)}
        </button>
      </div>
    {/each}
  </div>
{/if}

{#if detail}
  {@const { period, pinned, trigger } = detail}
  <UsagePopover
    {trigger}
    {pinned}
    {dismiss}
    title={labels[period]}
    info={reportInfo + ' Days start at midnight UTC.'}
    onEnter={() => clearTimeout(timer)}
    onLeave={leave}
  >
    {#if pinned && !profileOnly}
      <div class="period-switcher" role="group" aria-label="Usage reports">
        <span
          class="period-switcher__selection"
          aria-hidden="true"
          style:transform={`translateX(${reports.indexOf(selected) * 100}%)`}
        ></span>
        {#each reports as kind (kind)}
          <button
            type="button"
            class:active={selected === kind}
            aria-pressed={selected === kind}
            onclick={() => {
              selected = kind;
              void load(kind);
            }}>{{ models: 'Models', credits: 'Credits', profile: 'Profile' }[kind]}</button
          >
        {/each}
      </div>
    {/if}
    {#if pending[selected]}
      <p role="status">Loading usage…</p>
    {:else if errors[selected]}
      <p role="status">{errors[selected]}</p>
    {:else}
      {#key period + selected}
        <ReportBreakdown
          days={days(period)}
          data={selected === 'credits' ? credits : models}
          profile={selected === 'profile' ? profile : undefined}
          credits={selected === 'credits'}
          {pinned}
        />
      {/key}
    {/if}
  </UsagePopover>
{/if}

<style>
  .period-switcher {
    --total-switcher-height: 26px;
    --total-period-size: 11px;
    margin-bottom: 10px;
  }
</style>
