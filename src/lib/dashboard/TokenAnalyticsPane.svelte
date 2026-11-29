<script lang="ts">
  import { exportTokenAnalytics, getTokenAnalytics } from '../backend';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import type {
    AnalyticsExportFormat,
    AnalyticsFilterOption,
    AnalyticsTimePreset,
    AppSettings,
    TokenAnalyticsQuery,
    TokenAnalyticsResult,
  } from '../types';
  import {
    buildTokenChartGeometry,
    formatCompactTokens,
    formatExactTokens,
    formatQuotaPoolLabel,
    formatRatePercent,
    formatReasoningEffortLabel,
    formatUsd,
    isoDateOffset,
    triggerExportDownload,
  } from './dashboardHelpers';

  interface Props {
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    refreshRevision: number;
  }

  let { catalog, settings, refreshRevision }: Props = $props();

  const PRESETS: AnalyticsTimePreset[] = [
    'current5h',
    'current7d',
    'today',
    '7d',
    '30d',
    '90d',
    '365d',
    'custom',
  ];

  let preset = $state<AnalyticsTimePreset>('30d');
  let customStartDate = $state('');
  let customEndDate = $state('');
  let selectedFamily = $state('');
  let selectedAccount = $state('');
  let selectedPool = $state('');
  let selectedModel = $state('');
  let selectedEffort = $state('');
  let includeUnattributed = $state(true);

  let granularity = $state<'hourly' | 'daily'>('daily');
  let chartMetric = $state<'tokens' | 'cost'>('tokens');
  let hoveredIndex = $state<number | null>(null);

  let result = $state<TokenAnalyticsResult | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let exportingFormat = $state<AnalyticsExportFormat | null>(null);
  let exportMessage = $state<string | null>(null);

  let fetchSequence = 0;

  function presetLabel(value: AnalyticsTimePreset): string {
    switch (value) {
      case 'current5h':
        return t('desk.tokens.preset.current5h');
      case 'current7d':
        return t('desk.tokens.preset.current7d');
      case 'today':
        return t('desk.tokens.preset.today');
      case '7d':
        return t('desk.tokens.preset.7d');
      case '30d':
        return t('desk.tokens.preset.30d');
      case '90d':
        return t('desk.tokens.preset.90d');
      case '365d':
        return t('desk.tokens.preset.365d');
      case 'custom':
        return t('desk.tokens.preset.custom');
    }
  }

  function selectPreset(next: AnalyticsTimePreset) {
    preset = next;
    if (next === 'custom' && (!customStartDate || !customEndDate)) {
      customStartDate = isoDateOffset(7);
      customEndDate = isoDateOffset(0);
    }
    if (next === 'current5h' || next === 'today') {
      granularity = 'hourly';
    } else if (next !== 'custom') {
      granularity = 'daily';
    }
  }

  function resetFilters() {
    preset = '30d';
    customStartDate = '';
    customEndDate = '';
    selectedFamily = '';
    selectedAccount = '';
    selectedPool = '';
    selectedModel = '';
    selectedEffort = '';
    includeUnattributed = true;
    granularity = 'daily';
  }

  const currentQuery = $derived.by<TokenAnalyticsQuery>(() => {
    const customStartMs =
      preset === 'custom' && customStartDate ? Date.parse(`${customStartDate}T00:00:00`) : null;
    const customEndMs =
      preset === 'custom' && customEndDate ? Date.parse(`${customEndDate}T23:59:59.999`) : null;
    return {
      preset,
      customStartMs: Number.isFinite(customStartMs) ? customStartMs : null,
      customEndMs: Number.isFinite(customEndMs) ? customEndMs : null,
      families: selectedFamily ? [selectedFamily] : [],
      accountIds: selectedAccount ? [selectedAccount] : [],
      quotaPools: selectedPool ? [selectedPool] : [],
      models: selectedModel ? [selectedModel] : [],
      reasoningEfforts: selectedEffort ? [selectedEffort] : [],
      includeUnattributed,
    };
  });

  const subscriptionFeesSignature = $derived(
    JSON.stringify(settings.subscriptionMonthlyCents ?? {}),
  );

  $effect(() => {
    const query = currentQuery;
    void refreshRevision;
    void subscriptionFeesSignature;
    const seq = ++fetchSequence;
    loading = true;
    error = null;
    void getTokenAnalytics(query)
      .then((next) => {
        if (seq !== fetchSequence) return;
        result = next;
        hoveredIndex = null;
      })
      .catch((cause) => {
        if (seq !== fetchSequence) return;
        error =
          typeof cause === 'string'
            ? translateBackendText(cause)
            : cause instanceof Error && cause.message
              ? translateBackendText(cause.message)
              : t('desk.tokens.loadFailed');
      })
      .finally(() => {
        if (seq === fetchSequence) loading = false;
      });
  });

  function resolveFamilyName(familyId: string, fallback?: string): string {
    if (catalog.provider(familyId)) {
      return catalog.displayName(familyId, settings.providerNames);
    }
    return fallback || familyId;
  }

  function formatAccountOptionLabel(option: AnalyticsFilterOption): string {
    if (option.isUnattributed) {
      const fam = option.familyId ? resolveFamilyName(option.familyId) : '';
      return fam
        ? `${fam} · ${t('desk.tokens.unattributedBucket')}`
        : t('desk.tokens.unattributedBucket');
    }
    const custom = settings.accountNames?.[option.id]?.trim();
    if (custom) return custom;
    return option.label;
  }

  const filteredAccountOptions = $derived.by(() => {
    const all = result?.availableFilters.accounts ?? [];
    if (!selectedFamily) return all;
    return all.filter((opt) => !opt.familyId || opt.familyId === selectedFamily);
  });

  const activeSeries = $derived(
    granularity === 'hourly' ? (result?.hourlySeries ?? []) : (result?.dailySeries ?? []),
  );

  const chartGeometry = $derived(buildTokenChartGeometry(activeSeries));

  const hasChartData = $derived(
    activeSeries.some((p) => p.totalTokens > 0 || p.estimatedCostUsd > 0),
  );

  const compositionSegments = $derived.by(() => {
    const s = result?.summary;
    if (!s || s.totalTokens <= 0) {
      return { uncached: 0, write: 0, read: 0, output: 0 };
    }
    const total = Math.max(
      1,
      s.uncachedInputTokens + s.cacheWriteTokens + s.cacheReadTokens + s.outputTokens,
    );
    return {
      uncached: (s.uncachedInputTokens / total) * 100,
      write: (s.cacheWriteTokens / total) * 100,
      read: (s.cacheReadTokens / total) * 100,
      output: (s.outputTokens / total) * 100,
    };
  });

  const hoveredPoint = $derived(
    hoveredIndex !== null && hoveredIndex >= 0 && hoveredIndex < activeSeries.length
      ? activeSeries[hoveredIndex]
      : null,
  );

  async function handleExport(format: AnalyticsExportFormat) {
    if (exportingFormat) return;
    exportingFormat = format;
    exportMessage = null;
    error = null;
    try {
      const payload = await exportTokenAnalytics(currentQuery, format);
      triggerExportDownload(payload);
      exportMessage = t('desk.tokens.exportDone', { filename: payload.filename });
    } catch (cause) {
      error =
        typeof cause === 'string'
          ? translateBackendText(cause)
          : cause instanceof Error && cause.message
            ? translateBackendText(cause.message)
            : t('desk.tokens.exportFailed');
    } finally {
      exportingFormat = null;
    }
  }
</script>

<section class="desk-pane" aria-label={t('desk.tokens.title')}>
  <header class="desk-pane__header">
    <div>
      <h1>{t('desk.tokens.title')}</h1>
      <p>{t('desk.tokens.subtitle')}</p>
    </div>
    <div class="desk-pane__actions">
      <button
        type="button"
        class="desk-btn"
        disabled={exportingFormat !== null}
        onclick={() => void handleExport('csv')}
      >
        <Icon name="share" size={13} strokeWidth={2} />
        <span>
          {exportingFormat === 'csv' ? t('desk.tokens.exporting') : t('desk.tokens.exportCsv')}
        </span>
      </button>
      <button
        type="button"
        class="desk-btn"
        disabled={exportingFormat !== null}
        onclick={() => void handleExport('json')}
      >
        <Icon name="share" size={13} strokeWidth={2} />
        <span>
          {exportingFormat === 'json' ? t('desk.tokens.exporting') : t('desk.tokens.exportJson')}
        </span>
      </button>
    </div>
  </header>

  {#if exportMessage}
    <div class="ui-inline-alert ui-inline-alert--info" role="status">
      <Icon name="check" size={13} strokeWidth={2.2} />
      <span>{exportMessage}</span>
    </div>
  {/if}

  {#if error}
    <div class="ui-inline-alert ui-inline-alert--error" role="alert">
      <Icon name="alert-circle" size={13} strokeWidth={2} />
      <span>{error}</span>
    </div>
  {/if}

  <div class="filter-panel" data-testid="token-filter-bar">
    <div class="preset-strip" role="group" aria-label={t('desk.tokens.presetAria')}>
      {#each PRESETS as item (item)}
        <button
          type="button"
          class="preset-pill"
          class:preset-pill--active={preset === item}
          aria-pressed={preset === item}
          onclick={() => selectPreset(item)}
        >
          {presetLabel(item)}
        </button>
      {/each}

      {#if preset === 'custom'}
        <div class="custom-dates">
          <input
            type="date"
            aria-label={t('desk.tokens.customStart')}
            bind:value={customStartDate}
          />
          <span aria-hidden="true">–</span>
          <input type="date" aria-label={t('desk.tokens.customEnd')} bind:value={customEndDate} />
        </div>
      {/if}
    </div>

    <div class="dimension-row">
      <label class="filter-field">
        <span>{t('desk.tokens.filterFamily')}</span>
        <select
          aria-label={t('desk.tokens.filterFamily')}
          bind:value={selectedFamily}
          onchange={() => {
            if (
              selectedAccount &&
              !filteredAccountOptions.some((item) => item.id === selectedAccount)
            ) {
              selectedAccount = '';
            }
          }}
        >
          <option value="">{t('desk.tokens.filterAllFamilies')}</option>
          {#each result?.availableFilters.families ?? [] as opt (opt.id)}
            <option value={opt.id}>{resolveFamilyName(opt.id, opt.label)}</option>
          {/each}
        </select>
      </label>

      <label class="filter-field">
        <span>{t('desk.tokens.filterAccount')}</span>
        <select aria-label={t('desk.tokens.filterAccount')} bind:value={selectedAccount}>
          <option value="">{t('desk.tokens.filterAllAccounts')}</option>
          {#each filteredAccountOptions as opt (opt.id)}
            <option value={opt.id}>{formatAccountOptionLabel(opt)}</option>
          {/each}
        </select>
      </label>

      <label class="filter-field">
        <span>{t('desk.tokens.filterPool')}</span>
        <select aria-label={t('desk.tokens.filterPool')} bind:value={selectedPool}>
          <option value="">{t('desk.tokens.filterAllPools')}</option>
          {#each result?.availableFilters.quotaPools ?? [] as opt (opt.id)}
            <option value={opt.id}>{formatQuotaPoolLabel(opt.id)}</option>
          {/each}
        </select>
      </label>

      <label class="filter-field">
        <span>{t('desk.tokens.filterModel')}</span>
        <select aria-label={t('desk.tokens.filterModel')} bind:value={selectedModel}>
          <option value="">{t('desk.tokens.filterAllModels')}</option>
          {#each result?.availableFilters.models ?? [] as model (model)}
            <option value={model}>{model}</option>
          {/each}
        </select>
      </label>

      <label class="filter-field">
        <span>{t('desk.tokens.filterEffort')}</span>
        <select aria-label={t('desk.tokens.filterEffort')} bind:value={selectedEffort}>
          <option value="">{t('desk.tokens.filterAllEfforts')}</option>
          {#each result?.availableFilters.reasoningEfforts ?? [] as effort (effort)}
            <option value={effort}>{formatReasoningEffortLabel(effort)}</option>
          {/each}
        </select>
      </label>

      <label class="unattributed-toggle">
        <input type="checkbox" bind:checked={includeUnattributed} />
        <span>{t('desk.tokens.includeUnattributed')}</span>
      </label>

      <button type="button" class="desk-btn desk-btn--compact" onclick={resetFilters}>
        {t('desk.tokens.resetFilters')}
      </button>
    </div>
  </div>

  {#if result}
    {@const s = result.summary}
    {#if s.hasUnattributedUsage}
      <div class="ui-callout ui-callout--info" role="status" data-testid="unattributed-callout">
        <span class="ui-callout__icon" aria-hidden="true">
          <Icon name="about" size={14} strokeWidth={2} />
        </span>
        <span class="ui-callout__body">
          <strong>
            {t('desk.tokens.unattributedCalloutTitle', {
              tokens: formatCompactTokens(s.unattributedTokens),
            })}
          </strong>
          <small>{t('desk.tokens.unattributedCalloutBody')}</small>
        </span>
      </div>
    {/if}

    <div class="metrics-grid" class:metrics-grid--loading={loading}>
      <article class="metric-card metric-card--wide" data-testid="token-composition-card">
        <div class="metric-card__head">
          <span class="metric-card__title">{t('desk.tokens.cardComposition')}</span>
          <span class="metric-card__sub">
            {t('desk.tokens.totalTokensLabel', {
              tokens: formatCompactTokens(s.totalTokens),
              prompt: formatCompactTokens(s.promptTokens),
            })}
          </span>
        </div>

        <div class="comp-bar" aria-hidden="true">
          {#if compositionSegments.uncached > 0}
            <span
              class="comp-seg comp-seg--uncached"
              style={`width: ${compositionSegments.uncached}%`}
            ></span>
          {/if}
          {#if compositionSegments.write > 0}
            <span class="comp-seg comp-seg--write" style={`width: ${compositionSegments.write}%`}
            ></span>
          {/if}
          {#if compositionSegments.read > 0}
            <span class="comp-seg comp-seg--read" style={`width: ${compositionSegments.read}%`}
            ></span>
          {/if}
          {#if compositionSegments.output > 0}
            <span class="comp-seg comp-seg--output" style={`width: ${compositionSegments.output}%`}
            ></span>
          {/if}
        </div>

        <div class="comp-legend">
          <div class="comp-item">
            <span class="comp-dot comp-seg--uncached"></span>
            <div>
              <small>{t('desk.tokens.uncachedInput')}</small>
              <strong title={formatExactTokens(s.uncachedInputTokens)}>
                {formatCompactTokens(s.uncachedInputTokens)}
              </strong>
            </div>
          </div>
          <div class="comp-item">
            <span class="comp-dot comp-seg--write"></span>
            <div>
              <small>{t('desk.tokens.cacheWrite')}</small>
              <strong title={formatExactTokens(s.cacheWriteTokens)}>
                {formatCompactTokens(s.cacheWriteTokens)}
              </strong>
            </div>
          </div>
          <div class="comp-item">
            <span class="comp-dot comp-seg--read"></span>
            <div>
              <small>{t('desk.tokens.cacheRead')}</small>
              <strong title={formatExactTokens(s.cacheReadTokens)}>
                {formatCompactTokens(s.cacheReadTokens)}
              </strong>
            </div>
          </div>
          <div class="comp-item">
            <span class="comp-dot comp-seg--output"></span>
            <div>
              <small>{t('desk.tokens.output')}</small>
              <strong title={formatExactTokens(s.outputTokens)}>
                {formatCompactTokens(s.outputTokens)}
              </strong>
              {#if s.reasoningTokens > 0}
                <em class="reasoning-sub">
                  {t('desk.tokens.reasoningSub', {
                    tokens: formatCompactTokens(s.reasoningTokens),
                  })}
                </em>
              {/if}
            </div>
          </div>
        </div>
      </article>

      <article class="metric-card" data-testid="token-efficiency-card">
        <span class="metric-card__title">{t('desk.tokens.cardEfficiency')}</span>
        <div class="dual-stat">
          <div>
            <small>{t('desk.tokens.cacheHitRate')}</small>
            <strong>{formatRatePercent(s.cacheHitRate)}</strong>
          </div>
          <div>
            <small>{t('desk.tokens.avgContext')}</small>
            <strong>{formatCompactTokens(s.avgContextLength)}</strong>
          </div>
        </div>
        <span class="metric-card__foot">
          {t('desk.tokens.turnCount', { count: formatExactTokens(s.turnCount) })}
        </span>
      </article>

      <article class="metric-card" data-testid="token-cost-card">
        <span class="metric-card__title">{t('desk.tokens.cardCost')}</span>
        <div class="cost-headline">
          <strong>{formatUsd(s.estimatedCostUsd)}</strong>
          {#if s.subscriptionMultiplier !== null}
            <span class="multiplier-pill">
              {t('desk.tokens.multiplierBadge', {
                multiplier: s.subscriptionMultiplier.toFixed(2),
              })}
            </span>
          {/if}
        </div>
        <span class="metric-card__foot">
          {#if s.subscriptionMonthlyFeeUsd !== null}
            {t('desk.tokens.vsMonthlyPlan', { fee: s.subscriptionMonthlyFeeUsd.toFixed(0) })}
          {:else}
            {t('desk.tokens.noMonthlyPlan')}
          {/if}
        </span>
      </article>
    </div>

    <section class="chart-card" aria-label={t('desk.tokens.trendTitle')}>
      <header class="chart-card__header">
        <div class="chart-card__title-group">
          <h2>{t('desk.tokens.trendTitle')}</h2>
          {#if hoveredPoint}
            <span class="chart-readout">
              <strong>{hoveredPoint.label}</strong>
              · {formatCompactTokens(hoveredPoint.totalTokens)} tokens ·
              {formatUsd(hoveredPoint.estimatedCostUsd)}
            </span>
          {/if}
        </div>

        <div class="chart-toggles">
          <div class="seg-control" role="group">
            <button
              type="button"
              class:active={granularity === 'hourly'}
              onclick={() => (granularity = 'hourly')}
            >
              {t('desk.tokens.granularityHourly')}
            </button>
            <button
              type="button"
              class:active={granularity === 'daily'}
              onclick={() => (granularity = 'daily')}
            >
              {t('desk.tokens.granularityDaily')}
            </button>
          </div>

          <div class="seg-control" role="group">
            <button
              type="button"
              class:active={chartMetric === 'tokens'}
              onclick={() => (chartMetric = 'tokens')}
            >
              {t('desk.tokens.modeTokens')}
            </button>
            <button
              type="button"
              class:active={chartMetric === 'cost'}
              onclick={() => (chartMetric = 'cost')}
            >
              {t('desk.tokens.modeCost')}
            </button>
          </div>
        </div>
      </header>

      {#if !hasChartData}
        <p class="chart-empty">{t('desk.tokens.trendEmpty')}</p>
      {:else}
        <div class="svg-wrap">
          <svg
            viewBox="0 0 760 220"
            class="trend-svg"
            role="img"
            aria-label={t('desk.tokens.trendTitle')}
            onmouseleave={() => (hoveredIndex = null)}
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
                {chartMetric === 'tokens'
                  ? formatCompactTokens(chartGeometry.maxTokens * ratio)
                  : formatUsd(chartGeometry.maxCostUsd * ratio)}
              </text>
            {/each}

            {#each chartGeometry.columns as col (col.index)}
              <g
                class="bar-group"
                class:bar-group--muted={hoveredIndex !== null && hoveredIndex !== col.index}
                role="presentation"
                onmouseenter={() => (hoveredIndex = col.index)}
              >
                <rect
                  x={col.x - 2}
                  y={chartGeometry.plotTop}
                  width={col.barWidth + 4}
                  height={chartGeometry.plotHeight}
                  fill="transparent"
                />
                {#if chartMetric === 'tokens'}
                  {#each col.segments as seg (seg.key)}
                    <rect
                      x={col.x}
                      y={seg.y}
                      width={col.barWidth}
                      height={seg.height}
                      rx="1.5"
                      class="svg-seg svg-seg--{seg.key}"
                    />
                  {/each}
                {:else if col.costRect.height > 0}
                  <rect
                    x={col.x}
                    y={col.costRect.y}
                    width={col.barWidth}
                    height={col.costRect.height}
                    rx="2"
                    class="svg-seg svg-seg--cost"
                  />
                {/if}
              </g>
            {/each}

            {#each chartGeometry.xTicks as tick, idx (`${idx}:${tick.label}`)}
              <text
                x={tick.x}
                y={chartGeometry.plotBottom + 18}
                text-anchor="middle"
                class="axis-label"
              >
                {tick.label}
              </text>
            {/each}
          </svg>
        </div>
      {/if}
    </section>

    <section class="table-card" aria-label={t('desk.tokens.byAccountTitle')}>
      <h2>{t('desk.tokens.byAccountTitle')}</h2>
      <div class="table-scroll">
        <table class="desk-table">
          <thead>
            <tr>
              <th>{t('desk.tokens.colAccount')}</th>
              <th>{t('desk.tokens.colPlan')}</th>
              <th class="num">{t('desk.tokens.colUncached')}</th>
              <th class="num">{t('desk.tokens.colCacheWrite')}</th>
              <th class="num">{t('desk.tokens.colCacheRead')}</th>
              <th class="num">{t('desk.tokens.colOutput')}</th>
              <th class="num">{t('desk.tokens.colCacheHit')}</th>
              <th class="num">{t('desk.tokens.colAvgContext')}</th>
              <th class="num">{t('desk.tokens.colCost')}</th>
              <th class="num">{t('desk.tokens.colMultiplier')}</th>
            </tr>
          </thead>
          <tbody>
            {#if result.byAccount.length === 0}
              <tr>
                <td colspan="10" class="empty-cell">{t('desk.tokens.tableEmpty')}</td>
              </tr>
            {:else}
              {#each result.byAccount as row (row.accountId)}
                <tr>
                  <td>
                    <div class="account-cell">
                      <strong>
                        {row.isUnattributed
                          ? `${resolveFamilyName(row.familyId)} · ${t('desk.tokens.unattributedBucket')}`
                          : settings.accountNames?.[row.accountId]?.trim() || row.displayName}
                      </strong>
                      {#if row.isActiveAccount}
                        <span class="mini-badge mini-badge--info"
                          >{t('desk.overview.activeBadge')}</span
                        >
                      {/if}
                      {#if row.isUnattributed}
                        <span class="mini-badge mini-badge--warn"
                          >{t('desk.tokens.unattributedBucket')}</span
                        >
                      {/if}
                    </div>
                  </td>
                  <td>{row.plan ?? '—'}</td>
                  <td class="num">{formatCompactTokens(row.uncachedInputTokens)}</td>
                  <td class="num">{formatCompactTokens(row.cacheWriteTokens)}</td>
                  <td class="num">{formatCompactTokens(row.cacheReadTokens)}</td>
                  <td class="num">{formatCompactTokens(row.outputTokens)}</td>
                  <td class="num">{formatRatePercent(row.cacheHitRate)}</td>
                  <td class="num">{formatCompactTokens(row.avgContextLength)}</td>
                  <td class="num"><strong>{formatUsd(row.estimatedCostUsd)}</strong></td>
                  <td class="num">
                    {row.subscriptionMultiplier !== null
                      ? `${row.subscriptionMultiplier.toFixed(2)}×`
                      : '—'}
                  </td>
                </tr>
              {/each}
            {/if}
          </tbody>
        </table>
      </div>
    </section>

    <section class="table-card" aria-label={t('desk.tokens.byModelTitle')}>
      <h2>{t('desk.tokens.byModelTitle')}</h2>
      <div class="table-scroll">
        <table class="desk-table">
          <thead>
            <tr>
              <th>{t('desk.tokens.colModel')}</th>
              <th>{t('desk.tokens.colFamily')}</th>
              <th>{t('desk.tokens.colPool')}</th>
              <th>{t('desk.tokens.colEffort')}</th>
              <th class="num">{t('desk.tokens.colUncached')}</th>
              <th class="num">{t('desk.tokens.colCacheWrite')}</th>
              <th class="num">{t('desk.tokens.colCacheRead')}</th>
              <th class="num">{t('desk.tokens.colOutput')}</th>
              <th class="num">{t('desk.tokens.colTurns')}</th>
              <th class="num">{t('desk.tokens.colCacheHit')}</th>
              <th class="num">{t('desk.tokens.colCost')}</th>
            </tr>
          </thead>
          <tbody>
            {#if result.byModel.length === 0}
              <tr>
                <td colspan="11" class="empty-cell">{t('desk.tokens.tableEmpty')}</td>
              </tr>
            {:else}
              {#each result.byModel as row (`${row.familyId}:${row.quotaPool}:${row.model}:${row.reasoningEffort}`)}
                <tr>
                  <td><code class="model-code">{row.model}</code></td>
                  <td>{resolveFamilyName(row.familyId)}</td>
                  <td>{formatQuotaPoolLabel(row.quotaPool)}</td>
                  <td>
                    <span class="effort-pill effort-pill--{row.reasoningEffort}">
                      {formatReasoningEffortLabel(row.reasoningEffort)}
                    </span>
                  </td>
                  <td class="num">{formatCompactTokens(row.uncachedInputTokens)}</td>
                  <td class="num">{formatCompactTokens(row.cacheWriteTokens)}</td>
                  <td class="num">{formatCompactTokens(row.cacheReadTokens)}</td>
                  <td class="num">{formatCompactTokens(row.outputTokens)}</td>
                  <td class="num">{formatExactTokens(row.turnCount)}</td>
                  <td class="num">{formatRatePercent(row.cacheHitRate)}</td>
                  <td class="num"><strong>{formatUsd(row.estimatedCostUsd)}</strong></td>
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

  .desk-pane__header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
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

  .desk-pane__actions {
    display: flex;
    flex: 0 0 auto;
    gap: 8px;
  }

  .desk-btn {
    display: inline-flex;
    min-height: 30px;
    align-items: center;
    gap: 6px;
    padding: 5px 11px;
    border: 1px solid var(--separator);
    border-radius: 8px;
    color: var(--text);
    background: var(--card);
    font-size: 12px;
    font-weight: 550;
    cursor: pointer;
  }

  .desk-btn:hover:not(:disabled) {
    background: var(--card-hover);
  }

  .desk-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .desk-btn--compact {
    min-height: 28px;
    padding: 4px 9px;
    font-size: 11.5px;
  }

  .filter-panel {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 12px 14px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .preset-strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .preset-pill {
    min-height: 27px;
    padding: 4px 10px;
    border: 1px solid transparent;
    border-radius: 7px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 11.5px;
    font-weight: 550;
    cursor: pointer;
  }

  .preset-pill:hover {
    color: var(--text);
  }

  .preset-pill--active {
    border-color: transparent;
    color: #fff;
    background: var(--meter-fill);
  }

  .custom-dates {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin-left: 4px;
  }

  .custom-dates input {
    height: 27px;
    padding: 2px 7px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--tray);
    font-size: 11.5px;
  }

  .dimension-row {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 10px;
  }

  .filter-field {
    display: flex;
    min-width: 116px;
    flex: 1 1 116px;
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

  .unattributed-toggle {
    display: inline-flex;
    min-height: 28px;
    align-items: center;
    gap: 6px;
    font-size: 11.5px;
    color: var(--secondary);
    cursor: pointer;
  }

  .metrics-grid {
    display: grid;
    grid-template-columns: 1.55fr 1fr 1fr;
    gap: 12px;
    transition: opacity 120ms ease;
  }

  .metrics-grid--loading {
    opacity: 0.72;
  }

  .metric-card {
    display: flex;
    min-width: 0;
    flex-direction: column;
    justify-content: space-between;
    gap: 8px;
    padding: 14px;
    border: 1px solid var(--separator);
    border-radius: 12px;
    background: var(--card);
  }

  .metric-card__head {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 8px;
  }

  .metric-card__title {
    color: var(--secondary);
    font-size: 11.5px;
    font-weight: 600;
  }

  .metric-card__sub,
  .metric-card__foot {
    color: var(--secondary);
    font-size: 11px;
  }

  .comp-bar {
    display: flex;
    height: 8px;
    overflow: hidden;
    border-radius: 999px;
    background: var(--meter-track);
  }

  .comp-seg--uncached,
  :global(.svg-seg--uncached) {
    background: #2997ff;
    fill: #2997ff;
  }

  .comp-seg--write,
  :global(.svg-seg--write) {
    background: #a855f7;
    fill: #a855f7;
  }

  .comp-seg--read,
  :global(.svg-seg--read) {
    background: #10a37f;
    fill: #10a37f;
  }

  .comp-seg--output,
  :global(.svg-seg--output) {
    background: #de7356;
    fill: #de7356;
  }

  :global(.svg-seg--cost) {
    fill: var(--meter-fill);
  }

  .comp-legend {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px;
  }

  .comp-item {
    display: flex;
    min-width: 0;
    align-items: flex-start;
    gap: 6px;
  }

  .comp-dot {
    width: 8px;
    height: 8px;
    flex: 0 0 8px;
    margin-top: 4px;
    border-radius: 50%;
  }

  .comp-item small {
    display: block;
    color: var(--secondary);
    font-size: 10.5px;
  }

  .comp-item strong {
    display: block;
    font-size: 13px;
    font-weight: 650;
    font-variant-numeric: tabular-nums;
  }

  .reasoning-sub {
    display: block;
    color: var(--secondary);
    font-size: 10px;
    font-style: normal;
  }

  .dual-stat {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  .dual-stat small {
    display: block;
    color: var(--secondary);
    font-size: 10.5px;
  }

  .dual-stat strong {
    font-size: 19px;
    font-weight: 680;
    font-variant-numeric: tabular-nums;
  }

  .cost-headline {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }

  .cost-headline strong {
    font-size: 22px;
    font-weight: 680;
    letter-spacing: -0.02em;
    font-variant-numeric: tabular-nums;
  }

  .multiplier-pill {
    padding: 2px 8px;
    border: 1px solid var(--info-border);
    border-radius: 999px;
    color: var(--info);
    background: var(--info-bg);
    font-size: 11px;
    font-weight: 650;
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

  .chart-card__header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
  }

  .chart-card__title-group {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }

  .chart-card h2,
  .table-card h2 {
    margin: 0;
    font-size: 13.5px;
    font-weight: 650;
  }

  .chart-readout {
    color: var(--secondary);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .chart-readout strong {
    color: var(--text);
  }

  .chart-toggles {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .seg-control {
    display: inline-flex;
    padding: 2px;
    border-radius: 8px;
    background: var(--tray);
  }

  .seg-control button {
    padding: 3px 9px;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: transparent;
    font-size: 11px;
    font-weight: 550;
    cursor: pointer;
  }

  .seg-control button.active {
    color: var(--text);
    background: var(--card-hover);
  }

  .svg-wrap {
    width: 100%;
  }

  .trend-svg {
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

  .bar-group {
    transition: opacity 120ms ease;
  }

  .bar-group--muted {
    opacity: 0.42;
  }

  .chart-empty {
    margin: 0;
    padding: 28px 0;
    color: var(--secondary);
    font-size: 12px;
    text-align: center;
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

  .empty-cell {
    padding: 18px;
    color: var(--secondary);
    text-align: center;
  }

  .account-cell {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
  }

  .mini-badge {
    padding: 1px 6px;
    border-radius: 999px;
    font-size: 10px;
    font-weight: 600;
  }

  .mini-badge--info {
    color: var(--info);
    background: var(--info-bg);
  }

  .mini-badge--warn {
    color: var(--warning);
    background: var(--warning-bg);
  }

  .model-code {
    font-family: ui-monospace, 'Cascadia Code', Consolas, monospace;
    font-size: 11.5px;
  }

  .effort-pill {
    display: inline-block;
    padding: 1px 7px;
    border-radius: 999px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 10.5px;
    font-weight: 600;
  }

  .effort-pill--xhigh,
  .effort-pill--high,
  .effort-pill--thinking {
    color: var(--info);
    background: var(--info-bg);
  }

  .effort-pill--fast {
    color: var(--warning);
    background: var(--warning-bg);
  }
</style>
