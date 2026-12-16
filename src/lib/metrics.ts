import { providerFamily } from './providerIconPaths';
import type {
  MetricDefinition,
  ProviderCatalog,
  ProviderDefinition,
  ProviderSnapshot,
} from './types';

export class ProviderCatalogIndex {
  readonly providers: ProviderDefinition[];
  readonly #providersById: Map<string, ProviderDefinition>;
  readonly #profileIds: Set<string>;
  readonly #browserIds: Set<string>;
  readonly sharedFamilies: ReadonlySet<string>;
  readonly #sharedMetrics = new Set<string>();
  readonly #metricsById: Map<string, MetricDefinition>;
  readonly #apiKeyProviderIds: Set<string>;

  constructor(catalog: ProviderCatalog) {
    this.providers = catalog.providers;
    this.#profileIds = new Set(catalog.profileProviderIds);
    this.#browserIds = new Set(catalog.browserProfileIds);
    this.sharedFamilies = new Set([...this.#profileIds].map(providerFamily));
    this.#providersById = new Map();
    this.#metricsById = new Map();
    this.#apiKeyProviderIds = new Set(catalog.apiKeyProviderIds ?? []);

    for (const provider of catalog.providers) {
      if (this.#providersById.has(provider.id)) {
        throw new Error(`Duplicate provider definition: ${provider.id}`);
      }
      this.#providersById.set(provider.id, provider);
      for (const metric of provider.metrics) {
        if (this.#metricsById.has(metric.id)) {
          throw new Error(`Duplicate metric definition: ${metric.id}`);
        }
        this.#metricsById.set(metric.id, metric);
        if (
          this.sharedFamilies.has(providerFamily(provider.id)) &&
          (metric.source.kind === 'usage' || metric.source.kind === 'trend')
        )
          this.#sharedMetrics.add(metric.id);
      }
    }
  }

  provider(id: string) {
    return this.#providersById.get(id);
  }

  isConnectedProfile(id: string) {
    return this.#profileIds.has(id);
  }

  isBrowserProfile(id: string) {
    return this.#browserIds.has(id);
  }

  metric(id: string) {
    return this.#metricsById.get(id);
  }

  isSharedMetric(id: string) {
    return this.#sharedMetrics.has(id);
  }

  displayName(id: string, providerNames?: Record<string, string>) {
    if (id.endsWith('@shared')) {
      const family = providerFamily(id);
      return `${this.provider(family)?.displayName ?? family} · Shared history`;
    }
    const customName = providerNames?.[id]?.trim();
    if (customName) return customName;
    return this.provider(id)?.displayName ?? id;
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

export const emptyProviderCatalog = new ProviderCatalogIndex({ providers: [] });
