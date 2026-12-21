<script lang="ts">
  import { formatMetricNumber, formatMetricValue } from './metricFormat';
  import type { ModelUsageBreakdown } from './types';

  interface Props {
    breakdown: ModelUsageBreakdown;
  }

  let { breakdown }: Props = $props();

  const shares = $derived.by(() => {
    const allPriced = breakdown.models.every((model) => model.costUsd !== null);
    const costTotal = breakdown.models.reduce((sum, model) => sum + (model.costUsd ?? 0), 0);
    const tokenTotal = breakdown.models.reduce((sum, model) => sum + model.totalTokens, 0);
    if (allPriced && costTotal > 0) {
      return breakdown.models.map((model) => Math.max(0, (model.costUsd ?? 0) / costTotal));
    }
    return breakdown.models.map((model) =>
      tokenTotal > 0 ? Math.max(0, model.totalTokens / tokenTotal) : 0,
    );
  });

  const percents = $derived.by(() => {
    if (!shares.some((share) => share > 0)) return shares.map(() => 0);
    const raw = shares.map((share) => share * 100);
    const result = raw.map(Math.floor);
    let remaining = 100 - result.reduce((sum, value) => sum + value, 0);
    const order = raw
      .map((value, index) => ({ index, remainder: value - Math.floor(value) }))
      .sort((left, right) => right.remainder - left.remainder || left.index - right.index);
    for (const item of order) {
      if (remaining <= 0) break;
      result[item.index] += 1;
      remaining -= 1;
    }
    return result;
  });
</script>

<div class="model-usage-list">
  {#each breakdown.models as model, index (model.model)}
    <div class="model-usage-row">
      <div class="model-usage-primary">
        <strong title={model.model}>{model.model}</strong>
        <span
          >{model.costUsd === null
            ? '—'
            : formatMetricNumber(model.costUsd, 'dollars', 'row')}</span
        >
      </div>
      <div class="model-usage-secondary">
        <span>{percents[index]}%</span><span
          >{formatMetricValue(model.totalTokens, 'count', 'row', 'tokens')}</span
        >
      </div>
      <div class="model-usage-meter" aria-hidden="true">
        <i style={`width:${Math.min(shares[index] * 100, 100)}%`}></i>
      </div>
    </div>
  {/each}
</div>
<p>{breakdown.sourceNote}</p>
