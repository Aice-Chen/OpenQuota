<script lang="ts">
  import { getCapacityAnalytics } from '../backend';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateMetricLabel } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import ProviderIcon from '../ProviderIcon.svelte';
  import type {
    AppSettings,
    CapacityAnalyticsQuery,
    CapacityAnalyticsResult,
    CapacityPoolSummary,
  } from '../types';
  import {
    buildCapacityChartGeometry,
    formatCapUsd,
    formatCompactTokens,
    formatStepNumber,
    formatTimestampRange,
    formatUsd,
    translateLowConfidenceReason,
  } from './dashboardHelpers';

  interface Props {
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    refreshRevision: number;
  }

  let { catalog, settings, refreshRevision }: Props = $props();

  let selectedFamily = $state('');
  let selectedAccount = $state('');
  let selectedQuotaId = $state('');
  let selectedPoolKey = $state<string | null>(null);
  let hoveredPointIdx = $state<number | null>(null);

  let result = $state<CapacityAnalyticsResult | null>(null);
  let unfilteredCatalog = $state<{
    families: string[];
    accounts: Array<{ id: string; label: string; familyId: string }>;
    quotas: Array<{ id: string; label: string }>;
  }>({ families: [], accounts: [], quotas: [] });

  let loading = $state(false);
  let error = $state<string | null>(null);
  let fetchSequence = 0;

  function poolKey(pool: CapacityPoolSummary): string {
    return `${pool.providerId}::${pool.quotaId}`;
  }

  function resolveFamilyName(familyId: string): string {
    if (catalog.provider(familyId)) {
      return catalog.displayName(familyId, settings.providerNames);
    }
    return familyId;
  }

  function resolveAccountDisplay(providerId: string, fallback: string): string {
    const custom = settings.accountNames?.[providerId]?.trim();
    if (custom) return custom;
    return fallback;
  }

  function collectFilterCatalog(data: CapacityAnalyticsResult) {
    const families: string[] = [];
    const accounts: Array<{ id: string; label: string; familyId: string }> = [];
    const quotas: Array<{ id: string; label: string }> = [];

    for (const pool of data.pools) {
      if (!families.includes(pool.familyId)) families.push(pool.familyId);
      if (!accounts.some((a) => a.id === pool.providerId)) {
        accounts.push({
          id: pool.providerId,
          label: pool.displayName,
          familyId: pool.familyId,
        });
      }
      if (!quotas.some((q) => q.id === pool.quotaId)) {
        quotas.push({ id: pool.quotaId, label: pool.quotaLabel });
      }
    }

    for (const sample of data.samples) {
      if (!families.includes(sample.familyId)) families.push(sample.familyId);
      if (!accounts.some((a) => a.id === sample.providerId)) {
        accounts.push({
          id: sample.providerId,
          label: sample.displayName,
          familyId: sample.familyId,
        });
      }
      if (!quotas.some((q) => q.id === sample.quotaId)) {
        quotas.push({ id: sample.quotaId, label: sample.quotaLabel });
      }
    }

    unfilteredCatalog = { families, accounts, quotas };
  }

  const currentQuery = $derived<CapacityAnalyticsQuery>({
    families: selectedFamily ? [selectedFamily] : [],
    accountIds: selectedAccount ? [selectedAccount] : [],
    quotaIds: selectedQuotaId ? [selectedQuotaId] : [],
  });

  $effect(() => {
    const query = currentQuery;
    const isUnfiltered = !selectedFamily && !selectedAccount && !selectedQuotaId;
    void refreshRevision;
    const seq = ++fetchSequence;
    loading = true;
    error = null;
    void getCapacityAnalytics(query)
      .then((next) => {
        if (seq !== fetchSequence) return;
        result = next;
        if (isUnfiltered || unfilteredCatalog.families.length === 0) {
          collectFilterCatalog(next);
        }
        if (
          next.pools.length > 0 &&
          (!selectedPoolKey || !next.pools.some((p) => poolKey(p) === selectedPoolKey))
        ) {
          const withTrend = next.pools.find((p) => p.trendSeries.length > 0) ?? next.pools[0];
          selectedPoolKey = poolKey(withTrend);
        }
        hoveredPointIdx = null;
      })
      .catch((cause) => {
        if (seq !== fetchSequence) return;
        error =
          typeof cause === 'string'
            ? translateBackendText(cause)
            : cause instanceof Error && cause.message
              ? translateBackendText(cause.message)
              : t('desk.capacity.loadFailed');
      })
      .finally(() => {
        if (seq === fetchSequence) loading = false;
      });
  });

  function resetFilters() {
    selectedFamily = '';
    selectedAccount = '';
    selectedQuotaId = '';
  }

  const accountOptions = $derived(
    selectedFamily
      ? unfilteredCatalog.accounts.filter((item) => item.familyId === selectedFamily)
      : unfilteredCatalog.accounts,
  );

  const selectedPool = $derived.by(() => {
    const pools = result?.pools ?? [];
    if (pools.length === 0) return null;
    if (selectedPoolKey) {
      const found = pools.find((p) => poolKey(p) === selectedPoolKey);
      if (found) return found;
    }
    return pools[0];
  });

  const chartGeometry = $derived(buildCapacityChartGeometry(selectedPool?.trendSeries ?? []));

  const hoveredTrendPoint = $derived(
    hoveredPointIdx !== null &&
      hoveredPointIdx >= 0 &&
      hoveredPointIdx < chartGeometry.points.length
      ? chartGeometry.points[hoveredPointIdx]
      : null,
  );
</script>

<section class="desk-pane" aria-label={t('desk.capacity.title')}>
  <header class="desk-pane__header">
    <div>
      <h1>{t('desk.capacity.title')}</h1>
      <p>{t('desk.capacity.subtitle')}</p>
    </div>
  </header>

  {#if error}
    <div class="ui-inline-alert ui-inline-alert--error" role="alert">
      <Icon name="alert-circle" size={13} strokeWidth={2} />
      <span>{error}</span>
    </div>
  {/if}

  <div class="filter-bar" data-testid="capacity-filter-bar">
    <label class="filter-field">
      <span>{t('desk.tokens.filterFamily')}</span>
      <select
        aria-label={t('desk.tokens.filterFamily')}
        bind:value={selectedFamily}
        onchange={() => {
          if (selectedAccount && !accountOptions.some((a) => a.id === selectedAccount)) {
            selectedAccount = '';
          }
        }}
      >
        <option value="">{t('desk.tokens.filterAllFamilies')}</option>
        {#each unfilteredCatalog.families as fam (fam)}
          <option value={fam}>{resolveFamilyName(fam)}</option>
        {/each}
      </select>
    </label>

    <label class="filter-field">
      <span>{t('desk.tokens.filterAccount')}</span>
      <select aria-label={t('desk.tokens.filterAccount')} bind:value={selectedAccount}>
        <option value="">{t('desk.tokens.filterAllAccounts')}</option>
        {#each accountOptions as acc (acc.id)}
          <option value={acc.id}>{resolveAccountDisplay(acc.id, acc.label)}</option>
        {/each}
      </select>
    </label>

    <label class="filter-field">
      <span>{t('desk.tokens.filterPool')}</span>
      <select aria-label={t('desk.tokens.filterPool')} bind:value={selectedQuotaId}>
        <option value="">{t('desk.tokens.filterAllPools')}</option>
        {#each unfilteredCatalog.quotas as quota (quota.id)}
          <option value={quota.id}>{translateMetricLabel(quota.label)}</option>
        {/each}
      </select>
    </label>

    <button type="button" class="desk-btn" onclick={resetFilters}>
      {t('desk.tokens.resetFilters')}
    </button>
  </div>

  {#if result}
    <section class="pools-section" aria-label={t('desk.capacity.poolsTitle')}>
      <h2>{t('desk.capacity.poolsTitle')}</h2>

      {#if result.pools.length === 0}
        <div class="empty-card">
          <p>{t('desk.capacity.poolsEmpty')}</p>
        </div>
      {:else}
        <div class="pools-grid" class:pools-grid--loading={loading}>
          {#each result.pools as pool (poolKey(pool))}
            {@const isSelected = selectedPool ? poolKey(selectedPool) === poolKey(pool) : false}
            {@const boundRef = pool.trendSeries.at(-1) ?? pool.latestEstimate}
            {@const primaryUsd =
              pool.medianHighConfidenceCap100Usd ?? pool.latestEstimate?.impliedCap100Usd ?? null}
            {@const primaryTokens =
              pool.medianHighConfidenceCap100Tokens ??
              pool.latestEstimate?.impliedCap100Tokens ??
              null}
            <button
              type="button"
              class="pool-card"
              class:pool-card--selected={isSelected}
              aria-pressed={isSelected}
              onclick={() => {
                selectedPoolKey = poolKey(pool);
                hoveredPointIdx = null;
              }}
            >
              <div class="pool-card__top">
                <div class="pool-card__identity">
                  <ProviderIcon providerId={pool.providerId} size={17} />
                  <span>
                    <strong>{resolveAccountDisplay(pool.providerId, pool.displayName)}</strong>
                    <small>{translateMetricLabel(pool.quotaLabel)}</small>
                  </span>
                </div>
                <div class="pool-card__pills">
                  {#if pool.plan}
                    <span class="pill">{pool.plan}</span>
                  {/if}
                  <span class="pill pill--step">
                    {t('desk.capacity.quantStep', {
                      step: formatStepNumber(pool.quantizationStepPercent),
                    })}
                  </span>
                </div>
              </div>

              <div class="pool-card__cap">
                <span class="cap-caption">
                  {#if pool.medianHighConfidenceCap100Usd !== null}
                    {t('desk.capacity.medianHighLabel')}
                  {:else if pool.latestEstimate?.confidence === 'high'}
                    {t('desk.capacity.latestHighLabel')}
                  {:else if pool.latestEstimate}
                    {t('desk.capacity.latestLowLabel')}
                  {:else}
                    {t('desk.capacity.awaitingSamples')}
                  {/if}
                </span>

                {#if primaryUsd !== null}
                  <div class="cap-values">
                    <strong>{formatCapUsd(primaryUsd)}</strong>
                    {#if primaryTokens !== null}
                      <span>
                        {t('desk.capacity.tokensEq', {
                          tokens: formatCompactTokens(primaryTokens),
                        })}
                      </span>
                    {/if}
                  </div>
                {:else}
                  <div class="cap-values">
                    <strong>—</strong>
                  </div>
                {/if}

                {#if boundRef}
                  <span class="cap-bounds">
                    {t('desk.capacity.boundsLabel', {
                      low: formatCapUsd(boundRef.lowerBoundCap100Usd),
                      high: formatCapUsd(boundRef.upperBoundCap100Usd),
                    })}
                  </span>
                {/if}
              </div>

              <div class="pool-card__foot">
                <span>
                  {pool.currentUsedPercent !== null
                    ? t('desk.capacity.currentUsed', {
                        percent: Math.round(pool.currentUsedPercent),
                      })
                    : '—'}
                </span>
                <span>
                  {t('desk.capacity.sampleCounts', {
                    high: pool.highConfidenceCount,
                    low: pool.lowConfidenceCount,
                  })}
                </span>
              </div>
            </button>
          {/each}
        </div>
      {/if}
    </section>

    <section
      class="chart-card"
      aria-label={t('desk.capacity.trendTitle')}
      data-testid="capacity-trend-section"
    >
      <header class="chart-card__head">
        <div>
          <h2>{t('desk.capacity.trendTitle')}</h2>
          {#if selectedPool}
            <p>
              {t('desk.capacity.trendSubtitle', {
                account: resolveAccountDisplay(selectedPool.providerId, selectedPool.displayName),
                pool: translateMetricLabel(selectedPool.quotaLabel),
              })}
            </p>
          {/if}
        </div>

        {#if hoveredTrendPoint}
          <div class="trend-readout">
            <strong>{formatCapUsd(hoveredTrendPoint.sample.impliedCap100Usd)}</strong>
            <span>
              [{formatCapUsd(hoveredTrendPoint.sample.lowerBoundCap100Usd)},
              {formatCapUsd(hoveredTrendPoint.sample.upperBoundCap100Usd)}] · Δu
              {formatStepNumber(hoveredTrendPoint.sample.deltaPercent)}% · ΔC
              {formatUsd(hoveredTrendPoint.sample.attributedCostUsd)}
            </span>
          </div>
        {/if}
      </header>

      {#if !selectedPool || chartGeometry.points.length === 0}
        <div class="trend-empty" data-testid="capacity-trend-empty">
          <strong>{t('desk.capacity.trendEmptyTitle')}</strong>
          <p>{t('desk.capacity.trendEmptyBody')}</p>
        </div>
      {:else}
        <svg
          viewBox="0 0 760 220"
          class="cap-svg"
          role="img"
          aria-label={t('desk.capacity.trendTitle')}
          data-testid="capacity-trend-svg"
          onmouseleave={() => (hoveredPointIdx = null)}
        >
          {#each [0, 0.5, 1] as ratio (ratio)}
            {@const y = chartGeometry.plotBottom - ratio * chartGeometry.plotHeight}
            <line
              x1={chartGeometry.plotLeft}
              x2={chartGeometry.plotRight}
              y1={y}
              y2={y}
              class="grid-line"
            />
            <text x={chartGeometry.plotLeft - 8} y={y + 4} text-anchor="end" class="axis-label">
              {formatCapUsd(chartGeometry.maxUsd * ratio)}
            </text>
          {/each}

          {#if chartGeometry.bandPolygon}
            <polygon points={chartGeometry.bandPolygon} class="cap-band" />
          {/if}

          {#each chartGeometry.points as pt (pt.sample.id)}
            <g class="whisker-group" data-testid="capacity-error-whisker">
              <line x1={pt.x} x2={pt.x} y1={pt.yUpper} y2={pt.yLower} class="whisker-line" />
              <line x1={pt.x - 4} x2={pt.x + 4} y1={pt.yLower} y2={pt.yLower} class="whisker-cap" />
              {#if !pt.upperCapped}
                <line
                  x1={pt.x - 4}
                  x2={pt.x + 4}
                  y1={pt.yUpper}
                  y2={pt.yUpper}
                  class="whisker-cap"
                />
              {/if}
            </g>
          {/each}

          {#if chartGeometry.points.length >= 2}
            <polyline points={chartGeometry.polyline} class="cap-polyline" />
          {/if}

          {#each chartGeometry.points as pt (pt.sample.id)}
            <g role="presentation" onmouseenter={() => (hoveredPointIdx = pt.index)}>
              <circle cx={pt.x} cy={pt.yImplied} r="12" fill="transparent" />
              <circle
                cx={pt.x}
                cy={pt.yImplied}
                r={hoveredPointIdx === pt.index ? 5.5 : 4}
                class="cap-dot"
                data-testid="capacity-trend-point"
              />
              <text
                x={pt.x}
                y={chartGeometry.plotBottom + 18}
                text-anchor="middle"
                class="axis-label"
              >
                {pt.label}
              </text>
            </g>
          {/each}
        </svg>
      {/if}
    </section>

    <section class="table-card" aria-label={t('desk.capacity.segmentsTitle')}>
      <h2>{t('desk.capacity.segmentsTitle')}</h2>
      <div class="table-scroll">
        <table class="desk-table" data-testid="capacity-samples-table">
          <thead>
            <tr>
              <th>{t('desk.capacity.colWindow')}</th>
              <th>{t('desk.capacity.colAccountPool')}</th>
              <th class="num">{t('desk.capacity.colDelta')}</th>
              <th class="num">{t('desk.capacity.colStep')}</th>
              <th class="num">{t('desk.capacity.colAttributed')}</th>
              <th class="num">{t('desk.capacity.colImpliedCap')}</th>
              <th>{t('desk.capacity.colConfidence')}</th>
            </tr>
          </thead>
          <tbody>
            {#if result.samples.length === 0}
              <tr>
                <td colspan="7" class="empty-cell">{t('desk.tokens.tableEmpty')}</td>
              </tr>
            {:else}
              {#each result.samples as sample (sample.id)}
                <tr>
                  <td class="nowrap">
                    {formatTimestampRange(sample.windowStartMs, sample.windowEndMs)}
                  </td>
                  <td>
                    <div class="account-pool-cell">
                      <strong>{resolveAccountDisplay(sample.providerId, sample.displayName)}</strong
                      >
                      <span>· {translateMetricLabel(sample.quotaLabel)}</span>
                      {#if sample.plan}
                        <span class="pill">{sample.plan}</span>
                      {/if}
                    </div>
                  </td>
                  <td class="num">
                    <span>
                      {formatStepNumber(sample.startPercent)}% →
                      {formatStepNumber(sample.endPercent)}%
                    </span>
                    <small class="sub-line">+{formatStepNumber(sample.deltaPercent)}%</small>
                  </td>
                  <td class="num">±{formatStepNumber(sample.quantizationStepPercent)}%</td>
                  <td class="num">
                    <strong>{formatUsd(sample.attributedCostUsd)}</strong>
                    <small class="sub-line">
                      {formatCompactTokens(sample.attributedTokens)} tokens
                    </small>
                  </td>
                  <td class="num">
                    <strong>{formatCapUsd(sample.impliedCap100Usd)}</strong>
                    <small class="sub-line">
                      [{formatCapUsd(sample.lowerBoundCap100Usd)},
                      {formatCapUsd(sample.upperBoundCap100Usd)}] ·
                      {formatCompactTokens(sample.impliedCap100Tokens)} tok
                    </small>
                  </td>
                  <td>
                    {#if sample.confidence === 'high'}
                      <span class="conf-badge conf-badge--high">{t('desk.capacity.confHigh')}</span>
                    {:else}
                      <div class="conf-stack">
                        <span class="conf-badge conf-badge--low">{t('desk.capacity.confLow')}</span>
                        {#each sample.lowConfidenceReasons as reason (reason)}
                          <span class="reason-pill">{translateLowConfidenceReason(reason)}</span>
                        {/each}
                      </div>
                    {/if}
                  </td>
                </tr>
              {/each}
            {/if}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</section>

<style>
  .desk-pane {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .desk-pane__header h1 {
    margin: 0;
    font-size: 20px;
    font-weight: 650;
    letter-spacing: -0.015em;
  }

  .desk-pane__header p {
    margin: 4px 0 0;
    color: var(--secondary);
    font-size: 12.5px;
    line-height: 18px;
  }

  .filter-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px;
    padding: 12px 14px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .filter-field {
    display: flex;
    min-width: 140px;
    flex: 1 1 160px;
    flex-direction: column;
    gap: 3px;
  }

  .filter-field > span {
    color: var(--secondary);
    font-size: 10.5px;
    font-weight: 550;
  }

  .filter-field select {
    height: 28px;
    padding: 3px 8px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--tray);
    font-size: 11.5px;
  }

  .desk-btn {
    min-height: 28px;
    padding: 4px 10px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--tray);
    font-size: 11.5px;
    font-weight: 550;
    cursor: pointer;
  }

  .desk-btn:hover {
    background: var(--button-hover);
  }

  .pools-section {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .pools-section h2,
  .chart-card h2,
  .table-card h2 {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
  }

  .pools-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(290px, 1fr));
    gap: 12px;
    transition: opacity 120ms ease;
  }

  .pools-grid--loading {
    opacity: 0.72;
  }

  .pool-card {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 10px;
    padding: 13px 14px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    color: var(--text);
    background: var(--card);
    text-align: left;
    cursor: pointer;
    transition:
      border-color 120ms ease,
      background-color 120ms ease;
  }

  .pool-card:hover {
    background: var(--card-hover);
  }

  .pool-card--selected {
    border-color: var(--meter-fill);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--meter-fill) 35%, transparent);
  }

  .pool-card__top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 8px;
  }

  .pool-card__identity {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 8px;
  }

  .pool-card__identity > span {
    display: flex;
    min-width: 0;
    flex-direction: column;
  }

  .pool-card__identity strong {
    overflow: hidden;
    font-size: 13px;
    font-weight: 650;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pool-card__identity small {
    color: var(--secondary);
    font-size: 11px;
  }

  .pool-card__pills {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 4px;
  }

  .pill {
    padding: 1px 6px;
    border-radius: 999px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 10px;
    font-weight: 600;
  }

  .pill--step {
    color: var(--info);
    background: var(--info-bg);
  }

  .pool-card__cap {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  .cap-caption {
    color: var(--secondary);
    font-size: 10.5px;
    font-weight: 550;
  }

  .cap-values {
    display: flex;
    align-items: baseline;
    gap: 8px;
    font-variant-numeric: tabular-nums;
  }

  .cap-values strong {
    font-size: 21px;
    font-weight: 680;
    letter-spacing: -0.02em;
  }

  .cap-values span {
    color: var(--secondary);
    font-size: 11.5px;
  }

  .cap-bounds {
    color: var(--secondary);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .pool-card__foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--separator);
    color: var(--secondary);
    font-size: 10.5px;
  }

  .chart-card,
  .table-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .chart-card__head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: 10px;
  }

  .chart-card__head p {
    margin: 2px 0 0;
    color: var(--secondary);
    font-size: 11px;
  }

  .trend-readout {
    display: flex;
    align-items: baseline;
    gap: 6px;
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .trend-readout span {
    color: var(--secondary);
  }

  .trend-empty,
  .empty-card {
    padding: 20px;
    border: 1px dashed var(--separator);
    border-radius: 10px;
    text-align: center;
  }

  .trend-empty strong {
    display: block;
    margin-bottom: 4px;
    font-size: 13px;
  }

  .trend-empty p,
  .empty-card p {
    margin: 0;
    color: var(--secondary);
    font-size: 12px;
    line-height: 18px;
  }

  .cap-svg {
    display: block;
    width: 100%;
    height: auto;
  }

  .grid-line {
    stroke: var(--separator);
    stroke-width: 1;
  }

  .axis-label {
    fill: var(--secondary);
    font-size: 10.5px;
  }

  .cap-band {
    fill: color-mix(in srgb, var(--meter-fill) 14%, transparent);
  }

  .whisker-line,
  .whisker-cap {
    stroke: color-mix(in srgb, var(--meter-fill) 58%, var(--secondary));
    stroke-width: 1.5;
  }

  .cap-polyline {
    fill: none;
    stroke: var(--meter-fill);
    stroke-width: 2.2;
    stroke-linejoin: round;
    stroke-linecap: round;
  }

  .cap-dot {
    fill: var(--meter-fill);
    stroke: var(--tray);
    stroke-width: 2;
  }

  .table-scroll {
    overflow-x: auto;
  }

  .desk-table {
    width: 100%;
    border-collapse: collapse;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .desk-table th {
    padding: 7px 8px;
    border-bottom: 1px solid var(--separator);
    color: var(--secondary);
    font-size: 11px;
    font-weight: 600;
    text-align: left;
    white-space: nowrap;
  }

  .desk-table td {
    padding: 8px;
    border-bottom: 1px solid var(--separator);
    vertical-align: middle;
  }

  .desk-table tbody tr:last-child td {
    border-bottom: 0;
  }

  .desk-table .num {
    text-align: right;
    white-space: nowrap;
  }

  .nowrap {
    white-space: nowrap;
  }

  .sub-line {
    display: block;
    color: var(--secondary);
    font-size: 10.5px;
  }

  .account-pool-cell {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 5px;
  }

  .account-pool-cell > span {
    color: var(--secondary);
  }

  .conf-stack {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px;
  }

  .conf-badge {
    display: inline-block;
    padding: 2px 7px;
    border-radius: 999px;
    font-size: 10.5px;
    font-weight: 650;
    white-space: nowrap;
  }

  .conf-badge--high {
    color: #0e8a5f;
    background: rgba(16, 163, 127, 0.14);
  }

  :global(:root[data-theme='dark']) .conf-badge--high {
    color: #34d399;
    background: rgba(16, 163, 127, 0.2);
  }

  .conf-badge--low {
    color: var(--warning);
    background: var(--warning-bg);
  }

  .reason-pill {
    padding: 1px 6px;
    border: 1px solid var(--separator);
    border-radius: 999px;
    color: var(--secondary);
    background: var(--tray);
    font-size: 10px;
    white-space: nowrap;
  }

  .empty-cell {
    padding: 18px;
    color: var(--secondary);
    text-align: center;
  }
</style>
