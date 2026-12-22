import { providerFamily } from './providerIconPaths';
import type {
  AppSettings,
  MetricDefinition,
  MetricLayout,
  ProviderCatalog,
  ProviderDefinition,
  ProviderLayout,
  ProviderSnapshot,
  UsageViewState,
} from './types';

export class ProviderCatalogIndex {
  readonly providers: ProviderDefinition[];
  readonly combinableFamilies: readonly string[];
  readonly activityFamilies: readonly string[];
  readonly githubCliFamilies: readonly string[];
  readonly credentialFileFamilies: readonly string[];
  readonly profileFolderFamilies: readonly string[];
  readonly cliSignInFamilies: readonly string[];
  readonly deviceCodeFamilies: readonly string[];
  readonly googleSignInFamilies: readonly string[];
  readonly #providersById: Map<string, ProviderDefinition>;
  readonly #profileIds: Set<string>;
  readonly #accountAliases: Record<string, string>;
  readonly #localIds: Set<string>;
  readonly #browserIds: Set<string>;
  readonly #keyIds: Set<string>;
  readonly sharedFamilies: ReadonlySet<string>;
  readonly #sharedMetrics = new Set<string>();
  readonly #metricsById: Map<string, MetricDefinition>;
  readonly #apiKeyProviderIds: Set<string>;

  readonly hideAccountNames: boolean;

  constructor(catalog: ProviderCatalog, hideAccountNames = false) {
    this.hideAccountNames = hideAccountNames;
    this.#accountAliases = catalog.accountAliases ?? {};
    this.combinableFamilies = catalog.combinableFamilies ?? [];
    this.activityFamilies = catalog.activityFamilies ?? [];
    this.githubCliFamilies = catalog.githubCliFamilies ?? [];
    this.credentialFileFamilies = catalog.credentialFileFamilies ?? [];
    this.profileFolderFamilies = catalog.profileFolderFamilies ?? [];
    this.googleSignInFamilies = catalog.googleSignInFamilies ?? [];
    this.deviceCodeFamilies = catalog.deviceCodeFamilies ?? [];
    this.cliSignInFamilies = catalog.cliSignInFamilies ?? this.googleSignInFamilies;
    this.providers = hideAccountNames
      ? catalog.providers.map((provider) => {
          const alias = this.#accountAliases[provider.id];
          return alias ? { ...provider, displayName: alias } : provider;
        })
      : catalog.providers;
    this.#profileIds = new Set(catalog.profileProviderIds);
    this.#localIds = new Set(catalog.localProfileIds);
    this.#browserIds = new Set(catalog.browserProfileIds);
    this.#keyIds = new Set(catalog.keyProfileIds);
    this.sharedFamilies = new Set([...this.#profileIds].map(providerFamily));
    this.#providersById = new Map();
    this.#metricsById = new Map();
    this.#apiKeyProviderIds = new Set(catalog.apiKeyProviderIds ?? []);

    for (const provider of this.providers) {
      if (this.#providersById.has(provider.id)) {
        throw new Error(`Duplicate provider definition: ${provider.id}`);
      }
      this.#providersById.set(provider.id, provider);
      for (const metric of provider.metrics) {
        if (this.#metricsById.has(metric.id)) {
          throw new Error(`Duplicate metric definition: ${metric.id}`);
        }
        this.#metricsById.set(metric.id, metric);
        if (this.sharedFamilies.has(providerFamily(provider.id)) && this.isLocalUsage(metric.id))
          this.#sharedMetrics.add(metric.id);
      }
    }
  }

  provider(id: string) {
    return this.#providersById.get(id);
  }

  isConnectedProfile(id: string) {
    return this.#profileIds.has(id) || this.isLocalProfile(id);
  }

  usesGitHubCli(id: string) {
    return this.githubCliFamilies.includes(this.groupId(id));
  }

  isOrganizationProfile(id: string) {
    return this.usesGitHubCli(id) && this.isKeyProfile(id);
  }

  usesCredentialFile(id: string) {
    return this.credentialFileFamilies.includes(this.groupId(id));
  }

  supportsDeviceCode(id: string) {
    return this.deviceCodeFamilies.includes(this.groupId(id));
  }

  usesCliSignIn(id: string) {
    return (
      this.cliSignInFamilies.includes(this.groupId(id)) ||
      (this.isBrowserProfile(id) && this.usesGitHubCli(id))
    );
  }

  usesGoogleSignIn(id: string) {
    return this.googleSignInFamilies.includes(this.groupId(id));
  }

  usesProfileFolder(id: string) {
    return this.profileFolderFamilies.includes(this.groupId(id));
  }

  isLocalProfile(id: string) {
    return this.#localIds.has(id);
  }

  groupId(id: string) {
    const family = providerFamily(id);
    return this.provider(family) ? family : id;
  }

  groupAccounts<T extends { id: string }>(accounts: T[]) {
    const groups = new Map<string, T[]>();
    for (const account of accounts) {
      const id = this.groupId(account.id);
      const group = groups.get(id);
      if (group) group.push(account);
      else groups.set(id, [account]);
    }
    return [...groups];
  }

  // A move across providers moves the whole family. Only active rows of the
  // current screen participate, leaving hidden and paused layouts in place.
  orderProviders(
    layouts: ProviderLayout[],
    active: ProviderLayout[],
    fromId?: string,
    toId?: string,
  ) {
    const groups = this.groupAccounts(active);
    if (fromId && toId) {
      const from = groups.findIndex(([family]) => family === this.groupId(fromId));
      const to = groups.findIndex(([family]) => family === this.groupId(toId));
      if (from < 0 || to < 0) return layouts;
      if (from !== to) {
        groups.splice(to, 0, ...groups.splice(from, 1));
      } else {
        const members = groups[from][1];
        const i = members.findIndex((p) => p.id === fromId);
        const j = members.findIndex((p) => p.id === toId);
        if (i < 0 || j < 0) return layouts;
        members.splice(j, 0, ...members.splice(i, 1));
      }
    }
    const ordered = groups.flatMap(([, members]) => members);
    let index = 0;
    return layouts.map((p) => (active.includes(p) ? ordered[index++] : p));
  }

  isBrowserProfile(id: string) {
    return this.#browserIds.has(id);
  }

  isKeyProfile(id: string) {
    return this.#keyIds.has(id);
  }

  isApiKeyProfile(id: string) {
    return this.isKeyProfile(id) && this.supportsApiKeyConfiguration(this.groupId(id));
  }

  metric(id: string) {
    return this.#metricsById.get(id);
  }

  isSharedMetric(id: string) {
    return this.#sharedMetrics.has(id);
  }

  hasLocalSource(family: string, settings: AppSettings) {
    // A matching profile can hide the CLI card while its logs still contribute.
    return (
      this.sharedFamilies.has(family) &&
      this.provider(family)?.metrics.some((metric) => this.isSharedMetric(metric.id)) === true &&
      settings.providers.some(
        (p) =>
          p.enabled &&
          this.provider(p.id) &&
          this.groupId(p.id) === family &&
          !this.isBrowserProfile(p.id) &&
          !this.isKeyProfile(p.id),
      )
    );
  }

  customizableMetrics(provider: ProviderLayout, settings: AppSettings) {
    const family = this.groupId(provider.id);
    if (!this.sharedFamilies.has(family)) return provider.metrics;
    // Every account edits the same history layout, including profiles without local metrics.
    const owner = settings.providers.find((item) => item.id === family);
    const local = this.hasLocalSource(family, settings);
    return [
      ...provider.metrics.filter((metric) => !this.isSharedMetric(metric.id)),
      ...(owner?.metrics.filter(
        (metric) =>
          this.isSharedMetric(metric.id) &&
          (local ||
            (this.activityFamilies.includes(family) &&
              this.metric(metric.id)?.source.kind === 'usage')),
      ) ?? []),
    ];
  }

  reportPeriods(family: string, settings: AppSettings) {
    if (!this.sharedFamilies.has(family) || !this.activityFamilies.includes(family)) return [];
    const owner = settings.providers.find((p) => p.id === family);
    return (
      owner?.metrics.flatMap((m) => {
        const source = this.metric(m.id)?.source;
        return m.enabled && source?.kind === 'usage' ? [source.period] : [];
      }) ?? []
    );
  }

  accountMetrics(provider: ProviderLayout, snapshot: ProviderSnapshot, grouped = false) {
    const enabled = provider.metrics.filter((m) => m.enabled && !this.isSharedMetric(m.id));
    const primary = enabled.filter((m) => m.section === 'alwaysVisible');
    const details = enabled.filter((m) => m.section === 'onDemand');
    const reported = (m: MetricLayout) => this.hasReading(m.id, snapshot);

    // Only fill a missing primary section. An intentionally empty one stays collapsed.
    if (primary.length && !primary.some((m) => this.isLocalUsage(m.id) || reported(m))) {
      const readings = details.filter(reported);
      if (readings.length) {
        return {
          alwaysMetrics: readings,
          demandMetrics: details.filter((m) => this.isLocalUsage(m.id)),
        };
      }
    }

    const visible = (m: MetricLayout) => this.showsAccountMetric(m.id, snapshot, grouped);
    return { alwaysMetrics: primary.filter(visible), demandMetrics: details.filter(visible) };
  }

  private isLocalUsage(id: string) {
    const kind = this.metric(id)?.source.kind;
    return kind === 'usage' || kind === 'trend';
  }

  showsAccountMetric(id: string, snapshot: ProviderSnapshot, grouped = false) {
    if (this.isSharedMetric(id)) return false;
    const metric = this.metric(id);
    if (!metric || !('sourceId' in metric.source)) return true;
    // Keep placeholders while waiting for the first reading. Plans can report different limits.
    const { quotas, valueMetrics, statusMetrics } = snapshot;
    const hasReading = quotas.length || valueMetrics.length || statusMetrics.length;
    const perAccount = grouped || this.isConnectedProfile(snapshot.providerId);
    if (!metric.hideWhenMissing && !(perAccount && hasReading)) return true;
    return this.hasReading(id, snapshot);
  }

  private hasReading(id: string, snapshot: ProviderSnapshot) {
    const source = this.metric(id)?.source;
    if (!source || !('sourceId' in source)) return false;
    const { kind, sourceId } = source;
    const { quotas, valueMetrics, statusMetrics } = snapshot;
    if (kind === 'status') return statusMetrics.some((value) => value.id === sourceId);
    return (
      (kind !== 'value' && quotas.some((q) => q.id === sourceId)) ||
      (kind !== 'quota' &&
        valueMetrics.some((value) => value.id === sourceId && value.values.length > 0))
    );
  }

  displayName(id: string, providerNames?: Record<string, string>) {
    if (id.endsWith('@shared')) {
      const family = providerFamily(id);
      return this.provider(family)?.displayName ?? family;
    }
    const customName = !this.hideAccountNames && providerNames?.[id]?.trim();
    if (customName) return customName;
    return this.provider(id)?.displayName ?? id;
  }

  connectionLabel(id: string, state?: UsageViewState['providers'][string]) {
    const usesKey = this.isApiKeyProfile(id) || this.supportsApiKeyConfiguration(id);
    if (state?.errorKind === 'authentication') {
      if (this.isOrganizationProfile(id)) return 'Check GitHub token';
      if (usesKey || (this.isKeyProfile(id) && !this.isBrowserProfile(id))) return 'Check API key';
      return 'Sign-in required';
    }
    if (state?.error) return 'Needs attention';
    if (this.isOrganizationProfile(id)) return 'Organization token';
    if (usesKey) return this.isApiKeyProfile(id) ? 'Saved API key' : 'Default API key';
    if (this.isLocalProfile(id) && !this.isBrowserProfile(id))
      return this.usesProfileFolder(id) ? 'Profile folder' : 'Claude Code status line';
    if (this.isKeyProfile(id)) return this.isBrowserProfile(id) ? 'OpenCode Console' : 'Go API key';
    if (this.isBrowserProfile(id))
      return this.usesGoogleSignIn(id)
        ? 'Google sign-in'
        : this.usesCliSignIn(id)
          ? this.displayName(this.groupId(id)) + ' sign-in'
          : 'ChatGPT sign-in';
    if (this.isConnectedProfile(id) && this.usesGitHubCli(id)) return 'GitHub CLI';
    if (this.isConnectedProfile(id) && this.usesCredentialFile(id)) return 'CLI credentials file';
    return this.isConnectedProfile(id) ? 'Connected profile' : 'Auto-detected';
  }

  // Session labels are for the local UI. Share cards use displayName directly.
  accountTitle(id: string, view: UsageViewState, names?: Record<string, string>, grouped = false) {
    const family = providerFamily(id);
    const state = view.providers[id];
    const plan = state?.snapshot?.plan ?? null;
    const email = !this.hideAccountNames && state?.accountLabel?.trim();
    const base = this.displayName(family);
    const name = this.displayName(id, names);
    if (!this.hideAccountNames && names?.[id]?.trim()) return { name, plan };
    if (
      !email ||
      (!this.usesGoogleSignIn(id) &&
        !this.sharedFamilies.has(family) &&
        !this.usesProfileFolder(id))
    ) {
      if (!grouped) return { name, plan };
      if (id === family) return { name: 'Default', plan };
      return { name: name.replace(`${base} — `, '').replace(`${base} `, ''), plan };
    }
    const matches = this.providers.filter(
      ({ id: key }) =>
        providerFamily(key) === family &&
        !view.providers[key]?.covered &&
        view.providers[key]?.accountLabel?.trim().toLowerCase() === email.toLowerCase(),
    );
    const prefix = grouped ? '' : base + ' ';
    if (matches.length < 2) return { name: grouped ? email : `${base} · ${email}`, plan };

    // Personal and work logins can share an email. Show the plan once, up
    // front, so the distinction survives truncation in the narrow panel.
    if (
      plan &&
      !matches.some(({ id: key }) => key !== id && view.providers[key]?.snapshot?.plan === plan)
    ) {
      return { name: `${prefix}${plan} · ${email}`, plan: null };
    }
    // Use the same account numbers as the menu bar, including when the
    // automatic login moves between a linked account and a different member.
    if (id === family) return { name: `${prefix}Default · ${email}`, plan };
    const alias = this.#accountAliases[id];
    if (alias)
      return { name: `${grouped ? alias.replace(`${base} `, '') : alias} · ${email}`, plan };
    const position =
      matches
        .map((p) => p.id)
        .sort()
        .indexOf(id) + 1;
    return { name: `${prefix}Account ${position} · ${email}`, plan };
  }

  supportsSpend(id: string) {
    if (this.sharedFamilies.has(providerFamily(id))) return false;
    return this.provider(id)?.metrics.some((metric) => metric.source.kind === 'usage') ?? false;
  }

  supportsApiKeyConfiguration(id: string) {
    return this.#apiKeyProviderIds.has(id);
  }

  localUsageSourceNote(id: string) {
    const provider = this.provider(id);
    return (
      provider?.localUsageSourceNote ?? `From your ${provider?.displayName ?? id} usage history`
    );
  }
}

export function usageSourceNote(catalog: ProviderCatalogIndex, snapshot: ProviderSnapshot) {
  return (
    snapshot.usage.last30Days?.modelBreakdown?.sourceNote ??
    snapshot.usage.today?.modelBreakdown?.sourceNote ??
    snapshot.usage.yesterday?.modelBreakdown?.sourceNote ??
    catalog.localUsageSourceNote(snapshot.providerId)
  );
}
