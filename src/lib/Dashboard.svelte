<script lang="ts">
  import { onDestroy, tick, type Snippet } from 'svelte';
  import { flip } from 'svelte/animate';
  import { scale, slide } from 'svelte/transition';
  import { reorderFlip, springMotion } from './motion';
  import { pointerReorder } from './pointerReorder';
  import ProviderIcon from './ProviderIcon.svelte';
  import AccountUsage from './AccountUsage.svelte';
  import ProviderLinks from './ProviderLinks.svelte';
  import ProviderNoticeRow from './ProviderNoticeRow.svelte';
  import Icon from './Icon.svelte';
  import MetricRenderer from './MetricRenderer.svelte';
  import CombinedLimits from './CombinedLimits.svelte';
  import { withCombinedAccounts } from './combinedAccounts';
  import ProviderDetails from './ProviderDetails.svelte';
  import TotalSpend from './TotalSpend.svelte';
  import type { SpendProjection } from './totalSpend';
  import type { ProviderCatalogIndex } from './metrics';
  import { canRenameProvider } from './providerNames';
  import type {
    AppSettings,
    MetricLayout,
    ProviderLayout,
    ProviderSnapshot,
    UpdateProgress,
    UpdateFailure,
    UsageHistory,
    UsageViewState,
    UpdateStatus,
  } from './types';

  interface Props {
    expandedDetails: Record<string, boolean>;
    viewState: UsageViewState;
    settings: AppSettings;
    now: number;
    catalog: ProviderCatalogIndex;
    renamableProviderIds: string[];
    onSettingsChange: (settings: AppSettings) => void;
    onCustomizationChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onCustomize: () => void;
    onAccounts: (id?: string) => void;
    onRefreshGroup: (id: string) => void;
    anyRefreshing: boolean;
    onOpenProviderCustomize: (providerId: string) => void;
    onRenameProvider: (providerId: string) => void;
    onShare: (providerId: string) => void;
    onShareTotal: (projection: SpendProjection) => boolean | Promise<boolean>;
    onRefresh: (providerId: string) => void | Promise<void>;
    onOpenProviderLink: (providerId: string, linkIndex: number) => void;
    onContentMorph: () => void;
    reducedMotion: boolean;
    updateStatus: UpdateStatus | null;
    installingUpdate: boolean;
    updateProgress: UpdateProgress | null;
    updateError: UpdateFailure | null;
    onInstallUpdate: () => void;
    onOpenUpdatePage: () => void;
  }
  let {
    expandedDetails = $bindable(),
    viewState,
    settings,
    now,
    catalog,
    renamableProviderIds,
    onSettingsChange,
    onCustomizationChange,
    onReorderStart,
    onReorderEnd,
    onCustomize,
    onAccounts,
    onRefreshGroup,
    anyRefreshing,
    onOpenProviderCustomize,
    onRenameProvider,
    onShare,
    onShareTotal,
    onRefresh,
    onOpenProviderLink,
    onContentMorph,
    reducedMotion,
    updateStatus,
    installingUpdate,
    updateProgress,
    updateError,
    onInstallUpdate,
    onOpenUpdatePage,
  }: Props = $props();
  const metricDefinition = (id: string) => catalog.metric(id);
  const providerDisplayName = (id: string) =>
    catalog.accountTitle(id, viewState, settings.providerNames).name;
  const providerSupportsSpend = (id: string) => catalog.supportsSpend(id);
  const emptyUsage: UsageHistory = {
    today: null,
    yesterday: null,
    last30Days: null,
    daily: [],
    unknownModels: [],
  };
  function emptyProviderSnapshot(providerId: string): ProviderSnapshot {
    return {
      providerId,
      plan: null,
      quotas: [],
      valueMetrics: [],
      statusMetrics: [],
      notices: [],
      usage: emptyUsage,
      warnings: [],
      refreshedAt: '1970-01-01T00:00:00.000Z',
    };
  }
  async function retryProvider(event: MouseEvent, providerId: string, refreshing: boolean) {
    if (refreshing) return;
    const button = event.currentTarget as HTMLButtonElement;
    const providerSection = button.closest<HTMLElement>('.provider-section, .combined-limits');
    await onRefresh(providerId);
    await tick();
    if (!button.isConnected) providerSection?.focus({ preventScroll: true });
  }
  let providerMenu = $state<{
    id: string;
    x: number;
    y: number;
    width?: number;
    groupTrigger?: HTMLButtonElement;
  } | null>(null);
  type MetricTarget =
    { providerId: string; metricId: string } | { family: string; sourceId: string };
  let metricMenu = $state<{
    target: MetricTarget;
    x: number;
    y: number;
    trigger?: HTMLButtonElement;
  } | null>(null);
  let demandMorphing = $state(false);
  let demandMorphTimer: ReturnType<typeof setTimeout> | undefined;
  const enabledProviders = $derived(
    settings.providers.filter(
      (provider) =>
        provider.enabled &&
        catalog.provider(provider.id) &&
        !viewState.providers[provider.id]?.covered,
    ),
  );
  function dashboardAccount(provider: ProviderLayout, grouped: boolean) {
    const state = viewState.providers[provider.id];
    const snapshot = state?.snapshot ?? emptyProviderSnapshot(provider.id);
    return {
      provider,
      state,
      snapshot,
      ...catalog.accountMetrics(provider, snapshot, grouped),
      links: catalog.provider(provider.id)?.links ?? [],
    };
  }
  type Account = ReturnType<typeof dashboardAccount>;
  function currentReading(providerId: string, name: string) {
    const state = viewState.providers[providerId];
    if (
      state?.source !== 'live' ||
      state.stale ||
      state.error ||
      state.covered ||
      state.snapshot?.providerId !== providerId
    )
      return;
    return { providerId, name, refreshedAt: state.snapshot.refreshedAt };
  }
  function liveReading(providerId: string, name: string) {
    if (!viewState.providers[providerId]?.refreshing) return currentReading(providerId, name);
  }
  function needsAccountAccess({ state }: Account) {
    return (
      state?.error &&
      (state.errorKind === 'authentication' ||
        state.errorKind === 'permission' ||
        state.errorKind === 'credentialStorage')
    );
  }
  const groups = $derived(
    catalog.groupAccounts(enabledProviders).map(([id, providers]) => ({
      id,
      accounts: providers.map((provider) => dashboardAccount(provider, providers.length > 1)),
      hasLocalSource: catalog.hasLocalSource(id, settings),
    })),
  );
  const providerUsage = $derived([
    ...enabledProviders
      .filter((provider) => providerSupportsSpend(provider.id))
      .map((provider) => ({
        id: provider.id,
        usage: viewState.providers[provider.id]?.snapshot?.usage ?? emptyUsage,
      })),
    ...Object.entries(viewState.sharedUsage ?? {})
      .filter(([family]) => groups.some((group) => group.id === family && group.hasLocalSource))
      .map(([family, usage]) => ({ id: `${family}@shared`, usage })),
  ]);

  function updateProvider(next: ProviderLayout, customization = true) {
    const changed = {
      ...settings,
      providers: settings.providers.map((item) => (item.id === next.id ? next : item)),
    };
    (customization ? onCustomizationChange : onSettingsChange)(changed);
  }
  function beginDemandMorph() {
    window.clearTimeout(demandMorphTimer);
    demandMorphing = !reducedMotion;
    if (demandMorphing) {
      demandMorphTimer = window.setTimeout(
        () => (demandMorphing = false),
        springMotion(false).duration + 34,
      );
    }
    onContentMorph();
  }
  function toggleDemandMetrics(provider: ProviderLayout) {
    beginDemandMorph();
    updateProvider({ ...provider, expanded: !provider.expanded }, false);
  }
  onDestroy(() => window.clearTimeout(demandMorphTimer));
  function reorderProvider(draggedId: string, targetId: string) {
    if (draggedId === targetId) return;
    const providers = catalog.orderProviders(
      settings.providers,
      enabledProviders,
      draggedId,
      targetId,
    );
    onCustomizationChange({ ...settings, providers });
  }
  function reorderMetric(
    draggedMetricId: string,
    providerId: string,
    targetMetricId: string,
    targetSection: MetricLayout['section'],
  ) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (!provider || draggedMetricId === targetMetricId) return;
    const metrics = [...provider.metrics];
    const from = metrics.findIndex((metric) => metric.id === draggedMetricId);
    const to = metrics.findIndex((metric) => metric.id === targetMetricId);
    if (from < 0 || to < 0) return;
    const [source] = metrics.splice(from, 1);
    const moved = { ...source, section: targetSection };
    metrics.splice(to, 0, moved);
    updateProvider({ ...provider, metrics });
  }
  function reorderMetricToTarget(
    draggedMetricId: string,
    providerId: string,
    targetMetricId: string,
  ) {
    if (targetMetricId === 'section:onDemand' || targetMetricId === 'section:alwaysVisible') {
      moveMetricIntoSection(
        draggedMetricId,
        providerId,
        targetMetricId === 'section:onDemand' ? 'onDemand' : 'alwaysVisible',
      );
      return;
    }
    const target = settings.providers
      .find((provider) => provider.id === providerId)
      ?.metrics.find((metric) => metric.id === targetMetricId);
    if (target) reorderMetric(draggedMetricId, providerId, targetMetricId, target.section);
  }
  function moveMetricIntoSection(
    draggedMetricId: string,
    providerId: string,
    section: MetricLayout['section'],
  ) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (!provider) return;
    const metrics = [...provider.metrics];
    const from = metrics.findIndex((metric) => metric.id === draggedMetricId);
    if (from < 0) return;
    const [source] = metrics.splice(from, 1);
    const lastInSection = metrics.reduce(
      (last, metric, index) => (metric.section === section ? index : last),
      -1,
    );
    const insertAt =
      lastInSection >= 0 ? lastInSection + 1 : section === 'alwaysVisible' ? 0 : metrics.length;
    metrics.splice(insertAt, 0, { ...source, section });
    updateProvider({ ...provider, metrics });
  }
  function openProviderMenu(event: MouseEvent, providerId: string) {
    event.preventDefault();
    metricMenu = null;
    const focusFirstItem = event.button !== 2;
    const provider = settings.providers.find((item) => item.id === providerId);
    const menuHeight = provider && canRenameProvider(provider.id, renamableProviderIds) ? 204 : 174;
    providerMenu = {
      id: providerId,
      x: Math.max(6, Math.min(event.clientX, window.innerWidth - 196)),
      y: Math.max(6, Math.min(event.clientY, window.innerHeight - menuHeight)),
    };
    queueMicrotask(() => focusContextMenu(focusFirstItem));
  }
  function openGroupMenu(event: MouseEvent, id: string) {
    event.stopPropagation();
    event.preventDefault();
    metricMenu = null;
    if (providerMenu?.groupTrigger && providerMenu.id === id) {
      providerMenu = null;
      return;
    }
    const trigger = event.currentTarget as HTMLButtonElement;
    const rect = trigger.getBoundingClientRect();
    const width = catalog.combinableFamilies.includes(id) ? 208 : 190;
    providerMenu = {
      id,
      groupTrigger: trigger,
      width,
      x: Math.max(6, rect.right - width),
      y: rect.bottom + 112 > window.innerHeight ? Math.max(6, rect.top - 108) : rect.bottom + 4,
    };
    queueMicrotask(() => focusContextMenu(true));
  }
  function openMetricMenu(event: MouseEvent, target: MetricTarget) {
    event.preventDefault();
    event.stopPropagation();
    providerMenu = null;
    const focusFirstItem = event.button !== 2;
    metricMenu = {
      target,
      trigger:
        event.target instanceof Element ? (event.target.closest('button') ?? undefined) : undefined,
      x: Math.max(6, Math.min(event.clientX, window.innerWidth - 196)),
      y: Math.max(6, Math.min(event.clientY, window.innerHeight - 154)),
    };
    queueMicrotask(() => focusContextMenu(focusFirstItem));
  }
  function focusContextMenu(focusFirstItem: boolean) {
    const menu = document.querySelector<HTMLElement>('.context-menu');
    if (!menu) return;
    // Long account names can wrap. Use the laid-out size, before the opening animation.
    menu.style.top =
      Math.max(6, Math.min(menu.offsetTop, innerHeight - menu.offsetHeight - 6)) + 'px';
    menu.style.left =
      Math.max(6, Math.min(menu.offsetLeft, innerWidth - menu.offsetWidth - 6)) + 'px';
    if (focusFirstItem) menu?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus();
    else menu?.focus({ preventScroll: true });
  }
  function handleContextMenuKey(event: KeyboardEvent) {
    const menu = event.currentTarget as HTMLElement;
    const items = [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      providerMenu?.groupTrigger?.focus({ preventScroll: true });
      metricMenu?.trigger?.focus({ preventScroll: true });
      providerMenu = null;
      metricMenu = null;
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key) || items.length === 0) return;
    event.preventDefault();
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? items.length - 1
          : event.key === 'ArrowDown'
            ? current < 0
              ? 0
              : (current + 1) % items.length
            : current < 0
              ? items.length - 1
              : (current - 1 + items.length) % items.length;
    items[next].focus();
  }
  function menuMetrics(target: MetricTarget) {
    // Include configured copies even when an account has not reported this limit yet.
    const shared = 'metricId' in target && catalog.isSharedMetric(target.metricId);
    return (shared ? settings.providers : enabledProviders).flatMap((provider) => {
      const grouped = 'family' in target;
      if (
        grouped ? catalog.groupId(provider.id) !== target.family : provider.id !== target.providerId
      )
        return [];
      const metric = provider.metrics.find(({ id }) => {
        if (!grouped) return id === target.metricId;
        const source = metricDefinition(id)?.source;
        return (
          source &&
          'sourceId' in source &&
          source.kind !== 'status' &&
          source.sourceId === target.sourceId
        );
      });
      return metric ? [{ provider, metric }] : [];
    });
  }
  function patchMetrics(items: ReturnType<typeof menuMetrics>, patch: Partial<MetricLayout>) {
    const targets = new Map(items.map(({ provider, metric }) => [provider.id, metric.id]));
    const providers = settings.providers.map((provider) => {
      const id = targets.get(provider.id);
      if (!id) return provider;
      return {
        ...provider,
        metrics: provider.metrics.map((metric) =>
          id === metric.id ? { ...metric, ...patch } : metric,
        ),
      };
    });
    onCustomizationChange({ ...settings, providers });
    metricMenu = null;
  }
  function hideProvider(providerId: string) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (provider) updateProvider({ ...provider, enabled: false });
    providerMenu = null;
  }
  function dismissDetection() {
    onSettingsChange({ ...settings, detectionNoticeDismissed: true });
  }
  function stalenessTooltip(refreshedAt: string) {
    const elapsedSeconds = Math.max(0, Math.floor((now - Date.parse(refreshedAt)) / 1000));
    if (!Number.isFinite(elapsedSeconds)) return 'Last update time unavailable';
    if (elapsedSeconds < 60) return 'Last updated moments ago';
    const minutes = Math.floor(elapsedSeconds / 60);
    if (minutes < 60) return `Last updated ${minutes}m ago`;
    const hours = Math.floor(minutes / 60);
    const remainingMinutes = minutes % 60;
    return `Last updated ${hours}h${remainingMinutes ? ` ${remainingMinutes}m` : ''} ago`;
  }
</script>

<svelte:window
  onclick={() => {
    providerMenu = null;
    metricMenu = null;
  }}
/>

{#if updateStatus?.available && updateStatus.version !== settings.dismissedUpdateVersion}
  <section class="hint-card update-banner" aria-label="Update Available">
    <span class="hint-card__icon"><Icon name="refresh" size={16} strokeWidth={2} /></span>
    <div>
      <strong>Update Available</strong>
      <span>OpenQuota {updateStatus.version} is ready to download.</span>
      {#if updateStatus.body}<details class="update-notes">
          <summary>What’s new</summary>
          <p>{updateStatus.body}</p>
        </details>{/if}
      {#if installingUpdate && updateProgress}
        <div
          class="update-progress"
          role="progressbar"
          aria-label="Update download"
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={updateProgress.phase === 'installing'
            ? 100
            : (updateProgress.percent ?? undefined)}
        >
          <span
            style:width={`${updateProgress.phase === 'installing' ? 100 : (updateProgress.percent ?? 8)}%`}
          ></span>
        </div>
        <small>
          {updateProgress.phase === 'installing'
            ? 'Installing update…'
            : updateProgress.phase === 'retrying'
              ? 'Download interrupted. Retrying…'
              : updateProgress.percent === null
                ? 'Downloading update…'
                : `Downloading update… ${updateProgress.percent}%`}
        </small>
      {/if}
      {#if updateError}<div class="update-error" role="alert">
          <strong>{updateError.message}</strong><small>{updateError.action}</small>
        </div>{/if}
    </div>
    <div class="update-actions">
      <button
        type="button"
        class="update-primary-action"
        onclick={updateStatus.installable ? onInstallUpdate : onOpenUpdatePage}
        disabled={installingUpdate}
        >{updateStatus.installable
          ? installingUpdate
            ? 'Updating…'
            : updateError?.retryable
              ? 'Try Again'
              : 'Install Update'
          : 'Download from GitHub'}</button
      >
      {#if updateStatus.installable && !installingUpdate}
        <button type="button" class="update-release-action" onclick={onOpenUpdatePage}
          >View Release</button
        >
      {/if}
    </div>
    <button
      class="hint-card__dismiss"
      type="button"
      aria-label="Dismiss"
      onclick={() =>
        onSettingsChange({
          ...settings,
          dismissedUpdateVersion: updateStatus?.version ?? null,
        })}><Icon name="close" size={10} strokeWidth={2.2} /></button
    >
  </section>
{/if}

{#if !settings.detectionNoticeDismissed}
  <section class="detection-card" out:scale={{ start: 0.95, ...springMotion(reducedMotion) }}>
    <div>
      <strong>Welcome to OpenQuota</strong><span
        >We set you up with the AI tools found on your computer. Add or hide providers any time.</span
      >
    </div>
    <button type="button" onclick={onCustomize}>Open Customize</button>
    <button class="dismiss" type="button" aria-label="Dismiss" onclick={dismissDetection}
      ><Icon name="close" size={10} strokeWidth={2.2} /></button
    >
  </section>
{/if}

{#if settings.showTotalSpend && providerUsage.length > 0}
  <TotalSpend
    providers={providerUsage}
    {settings}
    {catalog}
    onChange={onSettingsChange}
    onShare={onShareTotal}
  />
{/if}

{#each groups as { id, accounts, hasLocalSource } (id)}
  {@const grouped = accounts.length > 1}
  {@const label = catalog.displayName(id)}
  {@const combined =
    grouped && catalog.combinableFamilies.includes(id) && settings.combinedAccounts?.includes(id)}
  <div
    class="provider-reorder-shell"
    class:provider-reorder-shell--content-morph={demandMorphing}
    data-reorder-group={grouped ? 'dashboard-providers' : undefined}
    data-reorder-id={grouped ? id : undefined}
    use:pointerReorder={{
      id,
      group: 'dashboard-providers',
      label,
      disabled: !grouped,
      gripOnly: true,
      touchGripOnly: true,
      onReorder: (target) => reorderProvider(id, target),
      onStart: onReorderStart,
      onEnd: onReorderEnd,
    }}
    animate:flip={reorderFlip(reducedMotion || demandMorphing)}
  >
    {#if grouped}
      <header class="provider-header" data-reorder-handle>
        <span
          class="drag-grip"
          data-reorder-handle
          data-reorder-touch-handle
          role="button"
          tabindex="0"
          aria-label={`Move ${label}`}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"><Icon name="grip-dots" size={13} /></span
        >
        <h1>{label}</h1>
        {#if !combined}
          <span class="plan">{accounts.length} accounts</span>
        {/if}
        <button
          type="button"
          class="provider-mark group-mark"
          aria-label={`${label} account options`}
          aria-haspopup="menu"
          aria-expanded={!!providerMenu?.groupTrigger && providerMenu.id === id}
          onpointerdown={(event) => event.stopPropagation()}
          onclick={(event) => openGroupMenu(event, id)}
          oncontextmenu={(event) => openGroupMenu(event, id)}
        >
          <ProviderIcon providerId={id} size={17} />
          <Icon name="chevron-down" size={10} />
        </button>
      </header>
    {/if}
    <div class:account-group={grouped || hasLocalSource} class:multi-account={grouped}>
      {#snippet providerDetails(limits?: Snippet, hasVisibleLimits?: boolean)}
        <ProviderDetails
          {id}
          {catalog}
          {settings}
          {reducedMotion}
          history={viewState.sharedUsage?.[id]}
          combined={hasVisibleLimits === undefined ? undefined : { limits, hasVisibleLimits }}
          open={!!expandedDetails[id]}
          onToggle={() => {
            beginDemandMorph();
            expandedDetails[id] = !expandedDetails[id];
          }}
          {onReorderStart}
          {onReorderEnd}
          onMove={(source, target) => reorderMetricToTarget(source, id, target)}
          onMenu={(event, metricId) => openMetricMenu(event, { providerId: id, metricId })}
        />
      {/snippet}
      {#snippet individualAccounts()}
        {#each accounts as account (account.provider.id)}
          {@render accountCard(account, grouped, id, combined)}
        {/each}
        {#if hasLocalSource}
          {@render providerDetails()}
        {/if}
      {/snippet}
      {#if combined}
        <CombinedLimits
          family={id}
          details={providerDetails}
          {onCustomizationChange}
          {onReorderStart}
          {onReorderEnd}
          {reducedMotion}
          {label}
          {accounts}
          accountName={(providerId) =>
            catalog.accountTitle(providerId, viewState, settings.providerNames, true).name}
          {liveReading}
          {settings}
          {catalog}
          {now}
          {onSettingsChange}
          onMetricMenu={(event, sourceId) => openMetricMenu(event, { family: id, sourceId })}
          onToggle={beginDemandMorph}
          children={individualAccounts}
        />
      {:else}
        {@render individualAccounts()}
      {/if}
    </div>
  </div>
{/each}

{#snippet accountCard(account: Account, grouped: boolean, groupId: string, combined = false)}
  {@const { provider, state, snapshot, alwaysMetrics, demandMetrics, links } = account}
  {@const title = catalog.accountTitle(provider.id, viewState, settings.providerNames, grouped)}
  {@const errorMessage =
    state?.error && settings.hideAccountNames
      ? catalog.connectionLabel(provider.id, state)
      : state?.error}
  {@const current = currentReading(provider.id, title.name)}
  {@const liveAccount = state?.refreshing ? undefined : current}
  {@const reportKey =
    current && catalog.activityFamilies.includes(groupId)
      ? JSON.stringify([
          provider.id,
          state?.accountLabel,
          snapshot.plan,
          catalog.isBrowserProfile(provider.id),
        ])
      : undefined}
  {@const periods = reportKey ? catalog.reportPeriods(groupId, settings) : []}
  {@const accountUsage = periods.length > 0}
  {@const dragGroup = grouped ? `accounts:${groupId}` : 'dashboard-providers'}
  {@const dragId = grouped ? provider.id : groupId}
  <section
    class="provider-section"
    data-provider-id={provider.id}
    data-reorder-group={dragGroup}
    data-reorder-id={dragId}
    role="group"
    tabindex="-1"
    aria-label={`${title.name} provider`}
    use:pointerReorder={{
      id: dragId,
      group: dragGroup,
      label: title.name,
      gripOnly: true,
      touchGripOnly: true,
      onReorder: (targetId) => reorderProvider(dragId, targetId),
      onStart: onReorderStart,
      onEnd: onReorderEnd,
    }}
    oncontextmenu={(event) => openProviderMenu(event, provider.id)}
  >
    <header
      class="provider-header"
      data-reorder-handle
      role="group"
      aria-label={`Drag ${title.name} to reorder`}
    >
      <span
        class="drag-grip"
        data-reorder-handle
        data-reorder-touch-handle
        role="button"
        tabindex="0"
        aria-label={`Move ${title.name}`}
        aria-describedby="reorder-instructions"
        aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"><Icon name="grip-dots" size={13} /></span
      >
      <h1 title={title.name}>{title.name}</h1>
      {#if title.plan}<span class="plan">{title.plan}</span>{/if}
      {#if state?.snapshot && state.stale && (!combined || state.error)}<span
          class="status-badge"
          data-tooltip={stalenessTooltip(snapshot.refreshedAt)}
          >Outdated<span class="sr-only">. {stalenessTooltip(snapshot.refreshedAt)}</span></span
        >{/if}
      <span
        class="provider-status-slot"
        class:active={Boolean(state?.refreshing || state?.error || snapshot.warnings.length > 0)}
      >
        {#if state?.refreshing}
          <span class="provider-refreshing" aria-label="Refreshing"
            ><Icon name="refresh" size={12} strokeWidth={2} /></span
          >
        {:else if errorMessage}
          <span class="provider-warning" data-tooltip={errorMessage} aria-hidden="true"
            ><Icon name="warning" size={12} strokeWidth={2} /></span
          >
        {:else if snapshot.warnings.length > 0}
          <span
            class="provider-warning"
            role="status"
            data-tooltip={snapshot.warnings.join('\n')}
            aria-label={snapshot.warnings.join(' ')}
            ><Icon name="warning" size={12} strokeWidth={2} /><span class="sr-only"
              >{snapshot.warnings.join(' ')}</span
            ></span
          >
        {/if}
      </span>
      {#if !grouped}<span class="provider-mark"
          ><ProviderIcon providerId={provider.id} size={17} /></span
        >{/if}
    </header>
    <section
      class="provider-card"
      aria-label={`${title.name} usage`}
      aria-busy={state?.refreshing ? 'true' : undefined}
    >
      {#each snapshot.notices as notice (notice.id)}
        <ProviderNoticeRow {notice} />
      {/each}
      {#if state?.error || (combined && state?.stale)}
        <div class="provider-error-row">
          <span class="provider-error-row__icon" aria-hidden="true"
            ><Icon name="warning" size={12} strokeWidth={2} /></span
          >
          <span
            class="provider-error-row__message"
            role={state.error ? 'alert' : 'status'}
            data-tooltip={state.error ? undefined : stalenessTooltip(snapshot.refreshedAt)}
            >{errorMessage || 'Outdated'}</span
          >
          <span class="provider-error-row__actions">
            {#if (combined || catalog.isConnectedProfile(provider.id)) && needsAccountAccess(account)}
              <button
                type="button"
                aria-label={combined ? `Fix ${title.name}` : undefined}
                onclick={() => onAccounts(provider.id)}>Fix</button
              >
            {:else if catalog.supportsApiKeyConfiguration(provider.id) && (state.errorKind === 'authentication' || state.errorKind === 'permission' || state.errorKind === 'credentialStorage')}
              <button
                type="button"
                aria-label={`Configure ${title.name}`}
                onclick={() => onOpenProviderCustomize(provider.id)}>Configure</button
              >
            {/if}
            <button
              type="button"
              aria-label={`${state.refreshing ? 'Retrying' : 'Retry'} ${title.name}`}
              aria-disabled={state.refreshing}
              onclick={(event) => void retryProvider(event, provider.id, state.refreshing)}
              >{state.refreshing ? 'Retrying…' : 'Retry'}</button
            >
          </span>
        </div>
      {/if}
      {#each alwaysMetrics as metric (metric.id)}
        <div
          class="metric-context-target"
          class:metric-context-target--content-morph={demandMorphing}
          data-reorder-group={`dashboard-metrics:${provider.id}`}
          data-reorder-id={metric.id}
          role="group"
          aria-label={`${metricDefinition(metric.id)?.label ?? metric.id} options`}
          use:pointerReorder={{
            id: metric.id,
            group: `dashboard-metrics:${provider.id}`,
            label: metricDefinition(metric.id)?.label ?? metric.id,
            touchGripOnly: true,
            onReorder: (targetId) => reorderMetricToTarget(metric.id, provider.id, targetId),
            onStart: onReorderStart,
            onEnd: onReorderEnd,
          }}
          animate:flip={reorderFlip(reducedMotion || demandMorphing)}
          oncontextmenu={(event) =>
            openMetricMenu(event, { providerId: provider.id, metricId: metric.id })}
        >
          <button
            class="metric-reorder-handle"
            data-reorder-handle
            data-reorder-touch-handle
            type="button"
            aria-label={`Move ${metricDefinition(metric.id)?.label ?? metric.id}`}
            aria-describedby="reorder-instructions"
            aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
            ><Icon name="grip-lines" size={13} strokeWidth={2} /></button
          >
          <MetricRenderer
            resetTarget={liveAccount}
            {reportKey}
            refreshing={state?.refreshing}
            layout={metric}
            {snapshot}
            {settings}
            {now}
            {catalog}
            {onSettingsChange}
          />
        </div>
      {/each}
      {#if demandMetrics.length > 0 || links.length > 0 || accountUsage}
        {@const showLabel =
          !provider.expanded &&
          !alwaysMetrics.length &&
          (demandMetrics.length > 0 || accountUsage) &&
          (grouped || catalog.isConnectedProfile(provider.id))}
        <button
          class="demand-divider"
          class:labelled={showLabel}
          data-reorder-group={`dashboard-metrics:${provider.id}`}
          data-reorder-id="section:onDemand"
          type="button"
          aria-expanded={provider.expanded}
          aria-label={showLabel ? undefined : provider.expanded ? 'Show less' : 'Show more'}
          onclick={() => toggleDemandMetrics(provider)}
        >
          {#if showLabel}Show usage{/if}
          <Icon
            name={provider.expanded ? 'chevron-up' : 'chevron-down'}
            size={10}
            strokeWidth={2.2}
          />
        </button>
        {#if provider.expanded}
          <div class="demand-metrics" transition:slide={springMotion(reducedMotion)}>
            {#each demandMetrics as metric (metric.id)}
              <div
                class="metric-context-target"
                class:metric-context-target--content-morph={demandMorphing}
                data-reorder-group={`dashboard-metrics:${provider.id}`}
                data-reorder-id={metric.id}
                role="group"
                aria-label={`${metricDefinition(metric.id)?.label ?? metric.id} options`}
                use:pointerReorder={{
                  id: metric.id,
                  group: `dashboard-metrics:${provider.id}`,
                  label: metricDefinition(metric.id)?.label ?? metric.id,
                  touchGripOnly: true,
                  onReorder: (targetId) => reorderMetricToTarget(metric.id, provider.id, targetId),
                  onStart: onReorderStart,
                  onEnd: onReorderEnd,
                }}
                animate:flip={reorderFlip(reducedMotion || demandMorphing)}
                oncontextmenu={(event) =>
                  openMetricMenu(event, { providerId: provider.id, metricId: metric.id })}
              >
                <button
                  class="metric-reorder-handle"
                  data-reorder-handle
                  data-reorder-touch-handle
                  type="button"
                  aria-label={`Move ${metricDefinition(metric.id)?.label ?? metric.id}`}
                  aria-describedby="reorder-instructions"
                  aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                  ><Icon name="grip-lines" size={13} strokeWidth={2} /></button
                >
                <MetricRenderer
                  resetTarget={liveAccount}
                  {reportKey}
                  refreshing={state?.refreshing}
                  layout={metric}
                  {snapshot}
                  {settings}
                  {now}
                  {catalog}
                  {onSettingsChange}
                />
              </div>
            {/each}
            {#if accountUsage}
              {#key reportKey}
                <AccountUsage
                  {now}
                  {periods}
                  refreshing={state?.refreshing}
                  providerId={provider.id}
                  profileOnly={catalog.isBrowserProfile(provider.id)}
                  refreshedAt={snapshot.refreshedAt}
                />
              {/key}
            {/if}
            {#if links.length > 0}
              <ProviderLinks
                {links}
                onOpen={(linkIndex) => onOpenProviderLink(provider.id, linkIndex)}
              />
            {/if}
          </div>
        {/if}
      {/if}
    </section>
  </section>
{/snippet}

{#snippet groupActions(id: string)}
  <button type="button" role="menuitem" disabled={anyRefreshing} onclick={() => onRefreshGroup(id)}>
    <Icon name="refresh" size={15} />Refresh {catalog.displayName(id)} accounts
  </button>
  <button type="button" role="menuitem" onclick={() => onAccounts()}>
    <Icon name="accounts" size={15} />Manage accounts…
  </button>
{/snippet}

{#if providerMenu}
  {@const menuProvider = settings.providers.find((provider) => provider.id === providerMenu?.id)}
  {#if menuProvider}
    <div
      class="context-menu"
      style={`left:${providerMenu.x}px;top:${providerMenu.y}px`}
      style:width={providerMenu.width ? providerMenu.width + 'px' : undefined}
      role="menu"
      tabindex="-1"
      onkeydown={handleContextMenuKey}
    >
      {#if providerMenu.groupTrigger}
        {@render groupActions(menuProvider.id)}
        {#if catalog.combinableFamilies.includes(menuProvider.id)}
          {@const checked = settings.combinedAccounts?.includes(menuProvider.id) ?? false}
          <button
            type="button"
            role="menuitemcheckbox"
            aria-checked={checked}
            onclick={() => {
              providerMenu?.groupTrigger?.focus({ preventScroll: true });
              onCustomizationChange(withCombinedAccounts(settings, menuProvider.id, !checked));
            }}
          >
            <Icon name="layers" size={15} />Combine {catalog.displayName(menuProvider.id)} accounts
            {#if checked}
              <span class="menu-check"><Icon name="check" size={13} strokeWidth={2.2} /></span>
            {/if}
          </button>
        {/if}
      {:else}
        <button
          class="danger"
          type="button"
          role="menuitem"
          onclick={() => hideProvider(menuProvider.id)}
          ><Icon name="power" size={15} />Hide {providerDisplayName(menuProvider.id)}</button
        >
        <hr />
        <button type="button" role="menuitem" onclick={() => onRefresh(menuProvider.id)}
          ><Icon name="refresh" size={15} />Refresh {providerDisplayName(menuProvider.id)}</button
        >
        {#if canRenameProvider(menuProvider.id, renamableProviderIds)}
          <button type="button" role="menuitem" onclick={() => onRenameProvider(menuProvider.id)}
            ><Icon name="edit" size={15} />Rename…</button
          >
        {/if}
        <button
          type="button"
          role="menuitem"
          onclick={() => onOpenProviderCustomize(menuProvider.id)}
          ><Icon name="sliders" size={15} />Customize…</button
        >
        <hr />
        <button type="button" role="menuitem" onclick={() => onShare(menuProvider.id)}
          ><Icon name="share" size={15} />Share Screenshot</button
        >
      {/if}
    </div>
  {/if}
{/if}

{#if metricMenu}
  {@const target = metricMenu.target}
  {@const items = menuMetrics(target)}
  {@const combined = 'family' in target}
  {@const shared = 'metricId' in target && catalog.isSharedMetric(target.metricId)}
  {@const pinned = items.some(({ metric }) => metric.pinned)}
  {#if items.length}
    <div
      class="context-menu"
      style={`left:${metricMenu.x}px;top:${metricMenu.y}px`}
      role="menu"
      tabindex="-1"
      onkeydown={handleContextMenuKey}
    >
      <button
        class="danger"
        type="button"
        role="menuitem"
        onclick={() => patchMetrics(items, { enabled: false })}
        ><Icon name="power" size={15} />{combined ? 'Hide for all accounts' : 'Hide'}</button
      >
      {#if items.every(({ metric, provider }) => metricDefinition(metric.id)?.pinnable && (!shared || provider.enabled || metric.pinned))}
        {@const full =
          !pinned &&
          items.some(({ provider }) => provider.metrics.filter((m) => m.pinned).length >= 2)}
        <button
          type="button"
          role="menuitem"
          disabled={full}
          title={full ? 'Up to two stars per account' : undefined}
          onclick={() => patchMetrics(items, { pinned: !pinned })}
        >
          <Icon name={pinned ? 'star-filled' : 'star'} size={15} />
          {#if combined}
            {pinned ? 'Unstar for all accounts' : 'Star for all accounts'}
          {:else}
            {pinned ? 'Unstar' : 'Star for menu bar'}
          {/if}
        </button>
      {/if}
      <hr />
      {#if 'family' in target}
        {@render groupActions(target.family)}
      {:else}
        <button
          type="button"
          role="menuitem"
          disabled={shared && anyRefreshing}
          onclick={() =>
            shared ? onRefreshGroup(target.providerId) : onRefresh(target.providerId)}
          ><Icon name="refresh" size={15} />Refresh {shared
            ? catalog.displayName(target.providerId)
            : providerDisplayName(target.providerId)}</button
        >
        <button
          type="button"
          role="menuitem"
          onclick={() => onOpenProviderCustomize(target.providerId)}
          ><Icon name="sliders" size={15} />Customize…</button
        >
      {/if}
    </div>
  {/if}
{/if}

{#if enabledProviders.length === 0}
  <section class="empty-dashboard">
    <span>Turn on Customize to choose what to show.</span>
  </section>
{/if}

<style>
  .account-group {
    background: var(--card);
    border-radius: 12px;
    padding: 2px 0;
  }
  .account-group :global(.provider-section + .provider-section) {
    margin-top: 0;
    border-top: 1px solid var(--separator);
  }
  .multi-account :global(.provider-header) {
    padding: 8px 10px 0;
  }
  .multi-account :global(.provider-header h1) {
    font-size: 12px;
  }
  .provider-header .provider-mark.group-mark {
    display: flex;
    align-items: center;
    gap: 4px;
    width: auto;
    height: 22px;
    border: none;
    background: transparent;
    padding: 0 2px;
    margin-left: auto;
  }
  .group-mark:hover,
  .group-mark[aria-expanded='true'] {
    background: var(--button-hover);
    border-radius: 5px;
  }
  .menu-check {
    margin-left: auto;
    color: var(--meter-fill);
  }
  .provider-section:focus-visible {
    border-radius: 9px;
    outline: 2px solid var(--meter-fill);
    outline-offset: 2px;
  }

  :global {
    .provider-header {
      display: flex;
      min-height: 28px;
      align-items: center;
      gap: 7px;
      padding: 0 4px 4px 2px;
    }

    .provider-header h1 {
      margin: 0;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
      font-size: 14px;
      font-weight: 650;
      letter-spacing: -0.01em;
    }

    .plan {
      color: var(--secondary);
      font-size: 11px;
      line-height: 1;
      white-space: nowrap;
    }

    .status-badge {
      padding: 2px 6px;
      border-radius: 999px;
      color: var(--warning);
      background: var(--warning-bg);
      font-size: 9px;
      font-weight: 650;
      text-transform: uppercase;
      letter-spacing: 0.04em;
    }

    .provider-mark {
      display: grid;
      margin-left: auto;
      color: var(--secondary);
      place-items: center;
    }

    .provider-status-slot {
      display: grid;
      width: 16px;
      height: 18px;
      flex: 0 0 16px;
      margin-left: auto;
      opacity: 0;
      place-items: center;
    }

    .provider-status-slot.active {
      opacity: 1;
    }

    .provider-header .provider-mark {
      margin-left: 0;
    }

    .provider-warning,
    .provider-refreshing {
      display: grid;
      width: 16px;
      height: 18px;
      flex: 0 0 16px;
      place-items: center;
    }

    .provider-warning {
      color: var(--warning);
      cursor: help;
    }

    .provider-refreshing {
      color: var(--secondary);
      animation: spin 900ms linear infinite;
    }

    .drag-grip {
      display: grid;
      width: 8px;
      grid-template-columns: repeat(2, 2px);
      grid-template-rows: repeat(3, 2px);
      gap: 2px;
      opacity: 0.6;
    }

    .drag-grip i {
      width: 2px;
      height: 2px;
      border-radius: 50%;
      background: var(--tertiary);
    }

    .provider-card {
      padding: 5px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .provider-error-row {
      display: grid;
      grid-template-columns: 14px minmax(0, 1fr) auto;
      align-items: center;
      gap: 7px;
      padding: 7px 0;
      border-bottom: 1px solid var(--separator);
      color: var(--text);
      font-size: 10px;
      line-height: 1.3;
    }

    .provider-error-row__icon {
      display: grid;
      color: var(--warning);
      place-items: center;
    }

    .provider-error-row__message {
      min-width: 0;
      overflow-wrap: anywhere;
    }

    .provider-error-row__actions {
      display: flex;
      gap: 4px;
    }

    .provider-error-row button {
      padding: 3px 6px;
      border: 1px solid var(--separator);
      border-radius: 5px;
      color: var(--text);
      background: transparent;
      font: inherit;
      font-weight: 600;
      cursor: pointer;
    }

    .provider-error-row button:hover {
      background: var(--button-hover);
    }

    .demand-divider {
      display: grid;
      width: 100%;
      min-height: 24px;
      padding: 5px 14px;
      border: 0;
      color: var(--secondary);
      background: none;
      cursor: pointer;
      place-items: center;
    }

    .demand-divider.labelled {
      grid-auto-flow: column;
      justify-content: center;
      gap: 5px;
      font-size: 11px;
    }

    .demand-metrics {
      overflow: hidden;
    }

    .provider-reorder-shell--content-morph {
      transform: none !important;
    }

    .metric-context-target--content-morph {
      transform: none !important;
    }

    .detection-card {
      position: relative;
      display: grid;
      grid-template-columns: 1fr auto;
      gap: 8px;
      margin-bottom: 10px;
      padding: 10px 28px 10px 11px;
      border-radius: 11px;
      background: color-mix(in srgb, var(--provider) 11%, var(--card));
    }

    .hint-card {
      position: relative;
      display: grid;
      grid-template-columns: auto 1fr;
      gap: 3px 10px;
      margin-bottom: 14px;
      padding: 11px 32px 11px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .hint-card__icon {
      display: grid;
      width: 22px;
      height: 22px;
      grid-row: 1 / span 2;
      color: var(--meter-fill);
      place-items: center;
    }

    .hint-card > div {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 2px;
    }

    .hint-card strong {
      font-size: 12px;
    }

    .hint-card span {
      color: var(--secondary);
      font-size: 10px;
      line-height: 13px;
    }

    .update-actions button {
      width: fit-content;
      padding: 4px 8px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: var(--button-hover);
      font-size: 10px;
    }

    .hint-card > .update-actions {
      display: flex;
      grid-column: 2;
      align-items: center;
      flex-direction: row;
      gap: 6px;
      margin-top: 5px;
    }

    .update-actions .update-primary-action {
      color: white;
      background: var(--meter-fill);
      font-weight: 600;
    }

    .update-actions .update-release-action {
      color: var(--secondary);
      background: transparent;
    }

    .update-actions .update-release-action:hover,
    .update-actions .update-release-action:focus-visible {
      color: var(--text);
      background: var(--button-hover);
    }

    .hint-card__dismiss {
      position: absolute;
      top: 5px;
      right: 6px;
      display: grid;
      width: 20px;
      height: 20px;
      padding: 0;
      border: 0;
      border-radius: 5px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
    }

    .hint-card__dismiss:hover,
    .hint-card__dismiss:focus-visible,
    .detection-card .dismiss:hover,
    .detection-card .dismiss:focus-visible {
      outline: none;
      color: var(--text);
      background: var(--button-hover);
    }

    .update-notes {
      margin-top: 3px;
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
    }

    .update-notes summary {
      width: fit-content;
      color: var(--secondary);
      cursor: pointer;
      font-size: 10px;
    }

    .update-notes p {
      max-height: 72px;
      margin: 5px 0 0;
      padding-right: 3px;
      overflow-y: auto;
      white-space: pre-line;
    }

    .update-error {
      gap: 1px;
      margin-top: 4px;
      padding: 6px 7px;
      border-radius: 7px;
      color: var(--error);
      background: var(--error-bg);
    }

    .update-error strong {
      font-size: 10px;
    }

    .update-error small {
      color: var(--error);
      font-size: 9px;
      line-height: 12px;
    }

    .update-progress {
      height: 4px;
      margin-top: 4px;
      overflow: hidden;
      border-radius: 999px;
      background: var(--meter-track);
    }

    .update-progress span {
      display: block;
      min-width: 8%;
      height: 100%;
      border-radius: inherit;
      background: var(--meter-fill);
      transition: width 160ms ease;
    }

    .detection-card div {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 2px;
    }

    .detection-card strong {
      font-size: 12px;
    }

    .detection-card span {
      color: var(--secondary);
      font-size: 10px;
      line-height: 14px;
    }

    .detection-card button {
      align-self: center;
      padding: 4px 8px;
      border: 0;
      border-radius: 6px;
      color: white;
      background: var(--provider);
      font-size: 10px;
      cursor: pointer;
    }

    .detection-card .dismiss {
      position: absolute;
      top: 4px;
      right: 4px;
      display: grid;
      width: 20px;
      height: 20px;
      padding: 0;
      border: 0;
      border-radius: 5px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
    }

    .empty-dashboard {
      display: flex;
      min-height: 0;
      align-items: center;
      justify-content: center;
      padding: 24px 16px;
      color: var(--secondary);
      text-align: center;
    }

    .empty-dashboard strong {
      color: var(--text);
      font-size: 13px;
    }

    .empty-dashboard span {
      width: 100%;
      font-size: 12px;
    }

    .warning {
      margin: 9px 2px 0;
    }

    .provider-header {
      min-height: 24px;
      gap: 6px;
      margin-bottom: 4px;
      padding: 0 4px 2px 2px;
      cursor: grab;
    }

    .provider-header:active {
      cursor: grabbing;
    }

    .provider-header h1 {
      font-size: 14px;
      font-weight: 600;
      letter-spacing: 0;
    }

    .status-badge {
      padding: 0;
      color: var(--tertiary);
      background: transparent;
      font-size: 11px;
      font-weight: 400;
      text-transform: none;
      letter-spacing: 0;
    }

    .provider-mark {
      width: 16px;
      height: 16px;
      color: var(--text);
    }

    .drag-grip {
      width: 7px;
      grid-template-columns: repeat(2, 1.75px);
      grid-template-rows: repeat(3, 1.75px);
      gap: 2px;
      opacity: 1;
    }

    .drag-grip i {
      width: 1.75px;
      height: 1.75px;
    }

    .provider-card {
      padding: 5px 8px;
      border: 0;
      border-radius: 12px;
    }

    .detection-card {
      margin-bottom: 14px;
      padding: 10px 30px 10px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .detection-card button {
      color: var(--text);
      background: var(--button-hover);
    }

    .detection-card .dismiss {
      color: var(--secondary);
      background: transparent;
    }

    .metric-context-target {
      position: relative;
      cursor: grab;
    }

    .metric-context-target:active {
      cursor: grabbing;
    }

    .metric-reorder-handle {
      position: absolute;
      top: 50%;
      left: -7px;
      z-index: 2;
      display: grid;
      width: 18px;
      height: 24px;
      padding: 0;
      border: 0;
      border-radius: 8px;
      color: var(--tertiary);
      background: color-mix(in srgb, var(--card) 88%, transparent);
      opacity: 0;
      cursor: grab;
      transform: translateY(-50%);
      place-items: center;
      transition: opacity 140ms ease;
    }

    .metric-context-target:hover > .metric-reorder-handle {
      opacity: 0.82;
    }

    .context-menu {
      position: fixed;
      z-index: 80;
      width: 190px;
      max-height: calc(100vh - 12px);
      max-width: calc(100vw - 12px);
      overflow-y: auto;
      overscroll-behavior: contain;
      padding: 4px;
      border: 1px solid var(--separator);
      border-radius: 10px;
      background: color-mix(in srgb, var(--tray) 97%, transparent);
      box-shadow: 0 12px 32px rgba(0, 0, 0, 0.3);
      backdrop-filter: blur(18px);
      animation: menu-in 180ms ease-out both;
    }

    .context-menu:focus {
      outline: none;
    }

    .context-menu button {
      display: flex;
      width: 100%;
      overflow-wrap: anywhere;
      align-items: center;
      gap: 8px;
      padding: 6px 8px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: transparent;
      font-size: 11px;
      text-align: left;
    }

    .context-menu button.danger {
      color: var(--meter-critical);
    }

    .context-menu button:not(:disabled):hover,
    .context-menu button:not(:disabled):focus-visible {
      outline: none;
      background: var(--button-hover);
    }

    .context-menu button:disabled {
      opacity: 0.45;
    }

    @keyframes spin {
      to {
        transform: rotate(360deg);
      }
    }
  }
</style>
