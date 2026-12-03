<script lang="ts">
  import { getTokenAnalytics } from '../backend';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText, translateMetricLabel } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import { providerFamily } from '../multiAccount';
  import type {
    AnalyticsTimePreset,
    AppSettings,
    TokenAnalyticsQuery,
    TokenAnalyticsResult,
  } from '../types';
  import {
    formatCompactTokens,
    formatRatePercent,
    formatUsd,
    type DashboardTooltipData,
    type DashboardTooltipRow,
  } from './dashboardHelpers';
  import SegmentedControl from './SegmentedControl.svelte';

  interface Props {
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    preset: AnalyticsTimePreset;
    refreshRevision: number;
    reducedMotion?: boolean;
    onHoverTip?: (event: MouseEvent, tip: DashboardTooltipData | null) => void;
    onLeaveTip?: () => void;
  }

  let {
    catalog,
    settings,
    preset,
    refreshRevision,
    reducedMotion = false,
    onHoverTip,
    onLeaveTip,
  }: Props = $props();

  type ChartMetric = 'cost' | 'tok' | 'mix';
  type PivotKind = 'family' | 'model' | 'tier' | 'pool';

  let chartMetric = $state<ChartMetric>('cost');
  let pivot = $state<PivotKind>('family');
  let openRows = $state<Record<string, boolean>>({});

  let result = $state<TokenAnalyticsResult | null>(null);
  let error = $state<string | null>(null);
  let fetchSequence = 0;

  const currentQuery = $derived<TokenAnalyticsQuery>({
    preset,
    customStartMs: null,
    customEndMs: null,
    families: [],
    accountIds: [],
    quotaPools: [],
    models: [],
    reasoningEfforts: [],
    includeUnattributed: true,
  });

  const feesSignature = $derived(JSON.stringify(settings.subscriptionMonthlyCents ?? {}));

  $effect(() => {
    const query = currentQuery;
    void refreshRevision;
    void feesSignature;
    const seq = ++fetchSequence;
    error = null;
    void getTokenAnalytics(query)
      .then((next) => {
        if (seq !== fetchSequence) return;
        result = next;
      })
      .catch((cause) => {
        if (seq !== fetchSequence) return;
        error =
          typeof cause === 'string'
            ? translateBackendText(cause)
            : cause instanceof Error && cause.message
              ? translateBackendText(cause.message)
              : t('desk.tokens.loadFailed');
      });
  });

  function resolveFamilyName(familyId: string): string {
    const clean = providerFamily(familyId);
    if (catalog.provider(clean)) {
      return catalog.displayName(clean, settings.providerNames);
    }
    return clean;
  }

  function familyCssColor(familyId: string): string {
    const clean = providerFamily(familyId);
    return `var(--provider-${clean}, var(--provider))`;
  }

  const summary = $derived(result?.summary ?? null);

  const mixSegments = $derived.by(() => {
    if (!summary) return { read: 0, write: 0, input: 0, output: 0 };
    const total =
      summary.cacheReadTokens +
      summary.cacheWriteTokens +
      summary.uncachedInputTokens +
      summary.outputTokens;
    if (total <= 0) return { read: 0, write: 0, input: 0, output: 0 };
    return {
      read: (summary.cacheReadTokens / total) * 100,
      write: (summary.cacheWriteTokens / total) * 100,
      input: (summary.uncachedInputTokens / total) * 100,
      output: (summary.outputTokens / total) * 100,
    };
  });

  const activeSeries = $derived.by(() => {
    if (!result) return [];
    if (result.trendSeries && result.trendSeries.length > 0) {
      return result.trendSeries;
    }
    const useHourly = preset === 'current5h' || preset === 'today';
    return useHourly ? result.hourlySeries : result.dailySeries;
  });

  const pivotOptions = $derived([
    { value: 'family', label: t('desk.usage.pivotFamily') },
    { value: 'model', label: t('desk.usage.pivotModel') },
    { value: 'tier', label: t('desk.usage.pivotTier') },
    { value: 'pool', label: t('desk.usage.pivotPool') },
  ]);

  const pivotColumnLabel = $derived(
    pivotOptions.find((o) => o.value === pivot)?.label ?? t('desk.usage.pivotFamily'),
  );

  const familyShares = $derived.by(() => {
    const rows = result?.byAccount ?? [];
    if (rows.length === 0) return [];
    const entries: Array<{ familyId: string; cost: number; tok: number }> = [];
    const byFamily: Record<string, { familyId: string; cost: number; tok: number }> =
      Object.create(null);
    for (const r of rows) {
      const fid = providerFamily(r.familyId);
      let cur = byFamily[fid];
      if (!cur) {
        cur = { familyId: fid, cost: 0, tok: 0 };
        byFamily[fid] = cur;
        entries.push(cur);
      }
      cur.cost += r.estimatedCostUsd;
      cur.tok += r.totalTokens;
    }
    const list = entries.map((v) => ({
      familyId: v.familyId,
      name: resolveFamilyName(v.familyId),
      color: familyCssColor(v.familyId),
      cost: v.cost,
      tok: v.tok,
    }));
    list.sort((a, b) => b.cost - a.cost || b.tok - a.tok);
    const sumCost = list.reduce((s, x) => s + x.cost, 0);
    const sumTok = list.reduce((s, x) => s + x.tok, 0);
    return list.map((x) => ({
      ...x,
      costRatio: sumCost > 0 ? x.cost / sumCost : 0,
      tokRatio: sumTok > 0 ? x.tok / sumTok : 0,
    }));
  });

  const chartModel = $derived.by(() => {
    const pts = activeSeries;
    const H = 124;
    if (pts.length === 0) {
      return {
        yTop: '0',
        yMid: '0',
        barWidthCss: 'min(20px, 66%)',
        xLabels: [] as Array<{ left: string; text: string }>,
        cols: [],
      };
    }

    const barWidthCss = pts.length <= 14 ? 'min(28px, max(3px, 56%))' : 'min(20px, max(3px, 66%))';

    const vals = pts.map((p) => (chartMetric === 'cost' ? p.estimatedCostUsd : p.totalTokens));
    const rawMax = Math.max(...vals, 0);
    const maxVal = rawMax > 0 ? rawMax * 1.12 : 1;
    const yTop =
      chartMetric === 'cost'
        ? formatUsd(maxVal, maxVal >= 10 ? 0 : 2)
        : formatCompactTokens(maxVal);
    const yMid =
      chartMetric === 'cost'
        ? formatUsd(maxVal / 2, maxVal >= 10 ? 0 : 2)
        : formatCompactTokens(maxVal / 2);

    const familyOrder = familyShares.map((f) => f.familyId);

    const cols = pts.map((p) => {
      const isFuture = Boolean(p.isFuture);
      const val = chartMetric === 'cost' ? p.estimatedCostUsd : p.totalTokens;
      const totalPx =
        !isFuture && rawMax > 0 && val > 0 ? Math.max(2, Math.round((val / maxVal) * H)) : 0;
      let segments: Array<{ height: number; color: string }> = [];
      let tipRows: DashboardTooltipRow[] = [];

      if (totalPx > 0) {
        if (chartMetric === 'mix') {
          const sum =
            p.cacheReadTokens + p.cacheWriteTokens + p.uncachedInputTokens + p.outputTokens || 1;
          const parts = [
            {
              r: p.cacheReadTokens / sum,
              c: 'var(--desk-k1)',
              lbl: t('desk.usage.cacheRead'),
              v: p.cacheReadTokens,
            },
            {
              r: p.cacheWriteTokens / sum,
              c: 'var(--desk-k2)',
              lbl: t('desk.usage.cacheWrite'),
              v: p.cacheWriteTokens,
            },
            {
              r: p.uncachedInputTokens / sum,
              c: 'var(--desk-k3)',
              lbl: t('desk.usage.input'),
              v: p.uncachedInputTokens,
            },
            {
              r: p.outputTokens / sum,
              c: 'var(--desk-k4)',
              lbl: t('desk.usage.output'),
              v: p.outputTokens,
            },
          ].filter((x) => x.v > 0);
          segments = parts.map((x) => ({
            height: Math.max(2, Math.round(totalPx * x.r)),
            color: x.c,
          }));
          tipRows = parts.map((x) => ({
            label: x.lbl,
            value: formatCompactTokens(x.v),
          }));
        } else {
          const sliceList: Array<{ familyId: string; cost: number; tok: number }> = [];
          const sliceByFam: Record<string, { familyId: string; cost: number; tok: number }> =
            Object.create(null);
          for (const rawSlice of p.byFamily ?? []) {
            const fid = providerFamily(rawSlice.familyId);
            let cur = sliceByFam[fid];
            if (!cur) {
              cur = { familyId: fid, cost: 0, tok: 0 };
              sliceByFam[fid] = cur;
              sliceList.push(cur);
            }
            cur.cost += rawSlice.estimatedCostUsd;
            cur.tok += rawSlice.totalTokens;
          }
          const activeSlices = sliceList
            .filter((s) => (chartMetric === 'cost' ? s.cost > 0 : s.tok > 0))
            .sort((a, b) => {
              const ia = familyOrder.indexOf(a.familyId);
              const ib = familyOrder.indexOf(b.familyId);
              const ra = ia === -1 ? 999 : ia;
              const rb = ib === -1 ? 999 : ib;
              return ra - rb || a.familyId.localeCompare(b.familyId);
            });
          const bucketSum = activeSlices.reduce(
            (sum, s) => sum + (chartMetric === 'cost' ? s.cost : s.tok),
            0,
          );

          if (activeSlices.length > 0 && bucketSum > 0) {
            segments = activeSlices.map((s) => {
              const ratio = (chartMetric === 'cost' ? s.cost : s.tok) / bucketSum;
              return {
                height: Math.max(2, Math.round(totalPx * ratio)),
                color: familyCssColor(s.familyId),
              };
            });
            tipRows = activeSlices.map((s) => ({
              label: resolveFamilyName(s.familyId),
              value: chartMetric === 'cost' ? formatUsd(s.cost) : formatCompactTokens(s.tok),
            }));
          } else {
            segments = [{ height: totalPx, color: 'var(--meter-fill)' }];
            tipRows = [
              {
                label: chartMetric === 'cost' ? t('desk.usage.cost') : 'Token',
                value:
                  chartMetric === 'cost'
                    ? formatUsd(p.estimatedCostUsd)
                    : formatCompactTokens(p.totalTokens),
              },
            ];
          }
        }
      } else if (!isFuture) {
        tipRows = [
          {
            label: chartMetric === 'cost' ? t('desk.usage.cost') : 'Token',
            value: chartMetric === 'cost' ? '$0.00' : '0',
          },
        ];
      }

      const tip: DashboardTooltipData | null = !isFuture ? { title: p.label, rows: tipRows } : null;

      return { label: p.label, isFuture, segments, tip };
    });

    const xLabels: Array<{ left: string; text: string }> = [];
    const hasShortLabels = pts.some((p) => Boolean(p.shortLabel));
    if (hasShortLabels) {
      pts.forEach((p, idx) => {
        if (p.shortLabel) {
          xLabels.push({
            left: `${((idx + 0.5) / pts.length) * 100}%`,
            text: p.shortLabel,
          });
        }
      });
    } else if (pts.length === 1) {
      xLabels.push({ left: '50%', text: pts[0].label });
    } else if (pts.length >= 2) {
      xLabels.push({ left: `${(0.5 / pts.length) * 100}%`, text: pts[0].label });
      if (pts.length >= 5) {
        const mid = Math.floor((pts.length - 1) / 2);
        xLabels.push({ left: `${((mid + 0.5) / pts.length) * 100}%`, text: pts[mid].label });
      }
      xLabels.push({
        left: `${((pts.length - 0.5) / pts.length) * 100}%`,
        text: pts[pts.length - 1].label,
      });
    }

    return { yTop, yMid, barWidthCss, xLabels, cols };
  });

  const familyTree = $derived.by(() => {
    const accRows = result?.byAccount ?? [];
    const accModRows = result?.byAccountModel ?? [];
    if (accRows.length === 0) return [];

    const totalCost = accRows.reduce((s, r) => s + r.estimatedCostUsd, 0);
    const totalTok = accRows.reduce((s, r) => s + r.totalTokens, 0);

    type FamBucket = {
      familyId: string;
      name: string;
      color: string;
      cost: number;
      tok: number;
      prompt: number;
      read: number;
      accounts: typeof accRows;
    };
    const famList: FamBucket[] = [];
    const famById: Record<string, FamBucket> = Object.create(null);

    for (const acc of accRows) {
      const fid = providerFamily(acc.familyId);
      let entry = famById[fid];
      if (!entry) {
        entry = {
          familyId: fid,
          name: resolveFamilyName(fid),
          color: familyCssColor(fid),
          cost: 0,
          tok: 0,
          prompt: 0,
          read: 0,
          accounts: [],
        };
        famById[fid] = entry;
        famList.push(entry);
      }
      entry.cost += acc.estimatedCostUsd;
      entry.tok += acc.totalTokens;
      const pTok = acc.uncachedInputTokens + acc.cacheWriteTokens + acc.cacheReadTokens;
      entry.prompt += pTok;
      entry.read += acc.cacheReadTokens;
      entry.accounts.push(acc);
    }

    return famList
      .slice()
      .sort((a, b) => b.cost - a.cost || b.tok - a.tok)
      .map((f) => {
        const pct =
          totalCost > 0
            ? Math.round((f.cost / totalCost) * 100)
            : totalTok > 0
              ? Math.round((f.tok / totalTok) * 100)
              : 0;

        return {
          ...f,
          hit: f.prompt > 0 ? `${Math.round((f.read / f.prompt) * 100)}%` : '0%',
          pct: Math.min(100, Math.max(pct > 0 ? 2 : 0, pct)),
          children: f.accounts
            .slice()
            .sort((a, b) => {
              if (a.isUnattributed !== b.isUnattributed) return a.isUnattributed ? 1 : -1;
              return b.estimatedCostUsd - a.estimatedCostUsd || b.totalTokens - a.totalTokens;
            })
            .map((a) => {
              const aPct =
                totalCost > 0
                  ? Math.round((a.estimatedCostUsd / totalCost) * 100)
                  : totalTok > 0
                    ? Math.round((a.totalTokens / totalTok) * 100)
                    : 0;
              const customName = settings.accountNames?.[a.accountId]?.trim();
              const displayName = a.isUnattributed
                ? t('desk.usage.unattributed')
                : customName || a.displayName;
              const ownModels = accModRows
                .filter((m) => m.accountId === a.accountId)
                .slice()
                .sort(
                  (x, y) =>
                    y.estimatedCostUsd - x.estimatedCostUsd || y.totalTokens - x.totalTokens,
                );
              return {
                id: a.accountId,
                name: displayName,
                plan: a.plan,
                active: a.isActiveAccount,
                hatch: a.isUnattributed,
                hit: `${Math.round(a.cacheHitRate * 100)}%`,
                tok: formatCompactTokens(a.totalTokens),
                cost: formatUsd(a.estimatedCostUsd),
                pct: Math.min(100, Math.max(aPct > 0 ? 2 : 0, aPct)),
                models: ownModels.map((m) => ({
                  name: m.model,
                  hit:
                    m.promptTokens > 0
                      ? `${Math.round((m.cacheReadTokens / m.promptTokens) * 100)}%`
                      : '0%',
                  tok: formatCompactTokens(m.totalTokens),
                  cost: formatUsd(m.estimatedCostUsd),
                })),
              };
            }),
        };
      });
  });

  const flatPivotRows = $derived.by(() => {
    if (pivot === 'family' || !result) return [];
    const modRows = result.byModel;
    const accRows = result.byAccount;

    type PivotBucket = {
      key: string;
      name: string;
      color: string;
      cost: number;
      tok: number;
      prompt: number;
      read: number;
    };
    const bucketList: PivotBucket[] = [];
    const bucketByKey: Record<string, PivotBucket> = Object.create(null);
    const addBucket = (
      key: string,
      name: string,
      color: string,
      cost: number,
      tok: number,
      prompt: number,
      read: number,
    ) => {
      let cur = bucketByKey[key];
      if (!cur) {
        cur = { key, name, color, cost: 0, tok: 0, prompt: 0, read: 0 };
        bucketByKey[key] = cur;
        bucketList.push(cur);
      }
      cur.cost += cost;
      cur.tok += tok;
      cur.prompt += prompt;
      cur.read += read;
    };

    if (pivot === 'model') {
      for (const m of modRows) {
        const fid = providerFamily(m.familyId);
        addBucket(
          `${fid}::${m.model}`,
          m.model,
          familyCssColor(fid),
          m.estimatedCostUsd,
          m.totalTokens,
          m.uncachedInputTokens + m.cacheWriteTokens + m.cacheReadTokens,
          m.cacheReadTokens,
        );
      }
    } else if (pivot === 'tier') {
      const hasPlans = accRows.some((a) => Boolean(a.plan));
      if (hasPlans) {
        for (const a of accRows) {
          if (a.isUnattributed) continue;
          const fid = providerFamily(a.familyId);
          const tierName = a.plan || 'Standard';
          addBucket(
            `${fid}::${tierName}`,
            `${tierName} · ${resolveFamilyName(fid)}`,
            familyCssColor(fid),
            a.estimatedCostUsd,
            a.totalTokens,
            a.uncachedInputTokens + a.cacheWriteTokens + a.cacheReadTokens,
            a.cacheReadTokens,
          );
        }
      } else {
        for (const m of modRows) {
          const fid = providerFamily(m.familyId);
          const effort = m.reasoningEffort || 'standard';
          addBucket(
            `${fid}::${effort}`,
            `${effort} · ${resolveFamilyName(fid)}`,
            familyCssColor(fid),
            m.estimatedCostUsd,
            m.totalTokens,
            m.uncachedInputTokens + m.cacheWriteTokens + m.cacheReadTokens,
            m.cacheReadTokens,
          );
        }
      }
    } else {
      for (const m of modRows) {
        const fid = providerFamily(m.familyId);
        const poolLbl = translateMetricLabel(m.quotaPool || 'default');
        addBucket(
          `${fid}::${m.quotaPool}`,
          `${resolveFamilyName(fid)} · ${poolLbl}`,
          familyCssColor(fid),
          m.estimatedCostUsd,
          m.totalTokens,
          m.uncachedInputTokens + m.cacheWriteTokens + m.cacheReadTokens,
          m.cacheReadTokens,
        );
      }
    }

    const list = bucketList.sort((a, b) => b.cost - a.cost || b.tok - a.tok);
    const sumCost = list.reduce((s, x) => s + x.cost, 0);
    const sumTok = list.reduce((s, x) => s + x.tok, 0);

    return list.map((x) => {
      const pct =
        sumCost > 0
          ? Math.round((x.cost / sumCost) * 100)
          : sumTok > 0
            ? Math.round((x.tok / sumTok) * 100)
            : 0;
      return {
        key: x.key,
        name: x.name,
        color: x.color,
        hit: x.prompt > 0 ? `${Math.round((x.read / x.prompt) * 100)}%` : '0%',
        tok: formatCompactTokens(x.tok),
        cost: formatUsd(x.cost),
        pct: Math.min(100, Math.max(pct > 0 ? 2 : 0, pct)),
      };
    });
  });

  function isRowOpen(key: string, defaultOpen = false): boolean {
    if (key in openRows) return Boolean(openRows[key]);
    return defaultOpen;
  }

  function toggleRow(key: string, defaultOpen = false) {
    openRows = {
      ...openRows,
      [key]: !isRowOpen(key, defaultOpen),
    };
  }
</script>

{#if error}
  <div class="du-err" role="alert">
    <Icon name="alert-circle" size={13} strokeWidth={2} />
    <span>{error}</span>
  </div>
{/if}

<div class="du-stat-strip">
  <button
    type="button"
    class="du-st-cell"
    class:on={chartMetric === 'cost'}
    onclick={() => (chartMetric = 'cost')}
  >
    <div class="du-st-lbl">{t('desk.usage.cost')}</div>
    <div class="du-st-val">
      <b>{summary ? formatUsd(summary.estimatedCostUsd) : '$0.00'}</b>
      {#if summary?.subscriptionMultiplier !== null && summary?.subscriptionMultiplier !== undefined}
        <span
          class="du-mult"
          role="presentation"
          onmouseenter={(e) =>
            summary.subscriptionMonthlyFeeUsd &&
            onHoverTip?.(e, {
              title: `$${Math.round(summary.subscriptionMonthlyFeeUsd)}/${t('desk.common.monthShort')}`,
            })}
          onmouseleave={() => onLeaveTip?.()}
        >
          {summary.subscriptionMultiplier.toFixed(1)}×
        </span>
      {/if}
    </div>
  </button>

  <button
    type="button"
    class="du-st-cell"
    class:on={chartMetric === 'tok'}
    onclick={() => (chartMetric = 'tok')}
  >
    <div class="du-st-lbl">Token</div>
    <div class="du-st-val">
      <b>{summary ? formatCompactTokens(summary.totalTokens) : '0'}</b>
    </div>
  </button>

  <div class="du-st-cell">
    <div class="du-st-lbl">{t('desk.usage.cacheHit')}</div>
    <div class="du-st-val">
      <b>{summary ? formatRatePercent(summary.cacheHitRate, 1) : '0.0%'}</b>
    </div>
  </div>

  <button
    type="button"
    class="du-st-cell"
    class:on={chartMetric === 'mix'}
    onclick={() => (chartMetric = 'mix')}
  >
    <div class="du-st-lbl">{t('desk.usage.mix')}</div>
    <div class="du-cbar">
      <i style={`width:${mixSegments.read}%;background:var(--desk-k1)`}></i>
      <i style={`width:${mixSegments.write}%;background:var(--desk-k2)`}></i>
      <i style={`width:${mixSegments.input}%;background:var(--desk-k3)`}></i>
      <i style={`width:${mixSegments.output}%;background:var(--desk-k4)`}></i>
    </div>
    <div class="du-cleg">
      <span>
        <span>{t('desk.usage.cacheRead')}</span>
        <b>{summary ? formatCompactTokens(summary.cacheReadTokens) : '0'}</b>
      </span>
      <span>
        <span>{t('desk.usage.cacheWrite')}</span>
        <b>{summary ? formatCompactTokens(summary.cacheWriteTokens) : '0'}</b>
      </span>
      <span>
        <span>{t('desk.usage.input')}</span>
        <b>{summary ? formatCompactTokens(summary.uncachedInputTokens) : '0'}</b>
      </span>
      <span>
        <span>{t('desk.usage.output')}</span>
        <b>{summary ? formatCompactTokens(summary.outputTokens) : '0'}</b>
      </span>
    </div>
  </button>
</div>

<div class="du-chart-card">
  <div class="du-chart-grid">
    <div class="du-yax">
      <span class="top">{chartModel.yTop}</span>
      <span class="mid">{chartModel.yMid}</span>
      <span class="bot">0</span>
    </div>
    <div class="du-plot">
      <i class="du-gl" style="top:0"></i>
      <i class="du-gl" style="top:50%"></i>
      <i class="du-gl" style="top:calc(100% - 1px)"></i>
      <div class="du-cols">
        {#each chartModel.cols as col, idx (idx)}
          <div
            class="du-col"
            class:future={col.isFuture}
            role="presentation"
            onmouseenter={(e) => col.tip && onHoverTip?.(e, col.tip)}
            onmouseleave={() => onLeaveTip?.()}
          >
            {#if col.segments.length > 0}
              <div class="du-stk" style={`width:${chartModel.barWidthCss}`}>
                {#each col.segments as seg, sIdx (sIdx)}
                  <i
                    class="du-seg-b"
                    class:top={sIdx === col.segments.length - 1}
                    style={`height:${seg.height}px;background:${seg.color}`}
                  ></i>
                {/each}
              </div>
            {:else if col.isFuture}
              <i class="du-future-tick" style={`width:${chartModel.barWidthCss}`}></i>
            {:else}
              <i class="du-zero-tick" style={`width:${chartModel.barWidthCss}`}></i>
            {/if}
          </div>
        {/each}
      </div>
    </div>
    <div class="du-xax">
      {#each chartModel.xLabels as xl, idx (idx)}
        <span style={`left:${xl.left}`}>{xl.text}</span>
      {/each}
    </div>
  </div>
</div>

<div class="du-list-card">
  <div class="du-pivot-bar">
    <SegmentedControl
      options={pivotOptions}
      value={pivot}
      onChange={(next) => (pivot = next as PivotKind)}
      role="tablist"
      {reducedMotion}
    />
  </div>

  <div class="du-head">
    <span>{pivotColumnLabel}</span>
    <span class="du-r">{t('desk.usage.colHit')}</span>
    <span class="du-r">Token</span>
    <span class="du-r">{t('desk.usage.cost')}</span>
  </div>

  {#if pivot === 'family'}
    {#if familyTree.length === 0}
      <div class="du-empty">{t('desk.tokens.tableEmpty')}</div>
    {:else}
      {#each familyTree as f, fIdx (f.familyId)}
        {@const fOpen = isRowOpen(`fam:${f.familyId}`, fIdx === 0)}
        <div>
          <div
            class="du-row click"
            role="button"
            tabindex="0"
            aria-expanded={fOpen}
            onclick={() => toggleRow(`fam:${f.familyId}`, fIdx === 0)}
            onkeydown={(e) => {
              if (e.key === 'Enter' || e.key === ' ') {
                e.preventDefault();
                toggleRow(`fam:${f.familyId}`, fIdx === 0);
              }
            }}
          >
            <div class="du-row-id">
              <span class="du-chev" class:open={fOpen}>
                <Icon name="chevron-right" size={11} strokeWidth={2.2} />
              </span>
              <i class="du-dot" style={`background:${f.color}`}></i>
              <strong>{f.name}</strong>
            </div>
            <span class="du-r du-sec">{f.hit}</span>
            <span class="du-r du-sec">{formatCompactTokens(f.tok)}</span>
            <strong class="du-r">{formatUsd(f.cost)}</strong>
            <div class="du-bar du-bar--fam">
              <i style={`width:${f.pct}%;background:${f.color}`}></i>
            </div>
          </div>

          {#if fOpen}
            <div class="du-children">
              {#each f.children as c (c.id)}
                {@const hasModels = c.models.length > 0}
                {@const cOpen = hasModels && isRowOpen(`acc:${c.id}`, false)}
                <div>
                  <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
                  <div
                    class="du-row"
                    class:click={hasModels}
                    role={hasModels ? 'button' : undefined}
                    tabindex={hasModels ? 0 : undefined}
                    aria-expanded={hasModels ? cOpen : undefined}
                    onclick={() => hasModels && toggleRow(`acc:${c.id}`, false)}
                    onkeydown={(e) => {
                      if (hasModels && (e.key === 'Enter' || e.key === ' ')) {
                        e.preventDefault();
                        toggleRow(`acc:${c.id}`, false);
                      }
                    }}
                  >
                    <div class="du-row-id">
                      <span
                        class="du-chev"
                        class:open={cOpen}
                        style={hasModels ? '' : 'visibility:hidden'}
                      >
                        <Icon name="chevron-right" size={10} strokeWidth={2.2} />
                      </span>
                      <strong class="du-acc-nm" class:muted={c.hatch}>{c.name}</strong>
                      {#if c.plan}
                        <span class="du-plan">{c.plan}</span>
                      {/if}
                      {#if c.active}
                        <i class="du-act-dot" aria-hidden="true"></i>
                      {/if}
                    </div>
                    <span class="du-r du-sec">{c.hit}</span>
                    <span class="du-r du-sec">{c.tok}</span>
                    <strong class="du-r">{c.cost}</strong>
                    <div class="du-bar du-bar--acc">
                      <i
                        class:hatch={c.hatch}
                        style={`width:${c.pct}%;color:${f.color};background:${f.color}`}
                      ></i>
                    </div>
                  </div>

                  {#if cOpen}
                    <div class="du-children">
                      {#each c.models as m (m.name)}
                        <div class="du-row du-row--model">
                          <span class="du-model-nm">{m.name}</span>
                          <span class="du-r du-ter">{m.hit}</span>
                          <span class="du-r du-sec">{m.tok}</span>
                          <span class="du-r du-strong">{m.cost}</span>
                        </div>
                      {/each}
                    </div>
                  {/if}
                </div>
              {/each}
            </div>
          {/if}
        </div>
      {/each}
    {/if}
  {:else if flatPivotRows.length === 0}
    <div class="du-empty">{t('desk.tokens.tableEmpty')}</div>
  {:else}
    {#each flatPivotRows as r (r.key)}
      <div class="du-row">
        <div class="du-row-id">
          <i class="du-dot" style={`background:${r.color}`}></i>
          <strong>{r.name}</strong>
        </div>
        <span class="du-r du-sec">{r.hit}</span>
        <span class="du-r du-sec">{r.tok}</span>
        <strong class="du-r">{r.cost}</strong>
        <div class="du-bar du-bar--flat">
          <i style={`width:${r.pct}%;background:${r.color}`}></i>
        </div>
      </div>
    {/each}
  {/if}
</div>

<style>
  .du-err {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 8px 12px;
    border: 1px solid var(--error-border);
    border-radius: 9px;
    color: var(--error);
    background: var(--error-bg);
    font-size: 11.5px;
  }

  .du-stat-strip {
    display: grid;
    grid-template-columns: 1fr 1fr 0.82fr 1.48fr;
    gap: 6px;
    padding: 6px;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .du-st-cell {
    position: relative;
    display: flex;
    min-width: 0;
    flex-direction: column;
    justify-content: space-between;
    padding: 9px 14px 10px;
    border: 0;
    border-radius: 8px;
    color: inherit;
    background: transparent;
    text-align: left;
  }

  button.du-st-cell {
    cursor: pointer;
  }

  button.du-st-cell:hover {
    background: var(--desk-card-hover);
  }

  .du-st-cell.on {
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
  }

  .du-st-cell.on::after {
    position: absolute;
    right: 14px;
    bottom: 0;
    left: 14px;
    height: 2px;
    border-radius: 2px;
    background: var(--meter-fill);
    content: '';
  }

  .du-st-lbl {
    color: var(--secondary);
    font-size: 11px;
    line-height: 14px;
  }

  .du-st-val {
    display: flex;
    align-items: baseline;
    gap: 8px;
    margin-top: 4px;
  }

  .du-st-val b {
    font-size: 19px;
    font-weight: 650;
    font-variant-numeric: tabular-nums;
    line-height: 1.15;
  }

  .du-mult {
    color: var(--desk-ok);
    font-size: 11px;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  .du-cbar {
    display: flex;
    height: 6.5px;
    gap: 2px;
    margin-top: 5px;
    overflow: hidden;
    border-radius: 99px;
    background: var(--meter-track);
  }

  .du-cbar i {
    display: block;
    height: 100%;
  }

  .du-cleg {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 2px 14px;
    margin-top: 5px;
    color: var(--secondary);
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }

  .du-cleg > span {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 6px;
  }

  .du-cleg b {
    color: var(--text);
    font-weight: 600;
  }

  .du-chart-card {
    padding: 14px 16px 11px;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .du-chart-grid {
    display: grid;
    grid-template-columns: 44px minmax(0, 1fr);
    column-gap: 10px;
    row-gap: 6px;
  }

  .du-yax {
    position: relative;
    height: 124px;
    color: var(--tertiary);
    font-size: 10px;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .du-yax span {
    position: absolute;
    right: 0;
    line-height: 1;
  }

  .du-yax span.top {
    top: 0;
    transform: translateY(0);
  }

  .du-yax span.mid {
    top: 50%;
    transform: translateY(-50%);
  }

  .du-yax span.bot {
    bottom: 0;
    transform: translateY(0);
  }

  .du-plot {
    position: relative;
    height: 124px;
  }

  .du-gl {
    position: absolute;
    right: 0;
    left: 0;
    height: 1px;
    background: var(--separator);
  }

  .du-cols {
    position: absolute;
    inset: 0;
    display: flex;
    align-items: stretch;
  }

  .du-col {
    position: relative;
    display: flex;
    min-width: 0;
    flex: 1;
    align-items: flex-end;
    justify-content: center;
  }

  .du-col:not(.future):hover {
    border-radius: 4px 4px 0 0;
    background: var(--button-hover);
  }

  .du-col.future {
    pointer-events: none;
  }

  .du-stk {
    display: flex;
    flex-direction: column-reverse;
    gap: 1.5px;
  }

  .du-zero-tick {
    display: block;
    height: 2px;
    margin-bottom: 1px;
    border-radius: 99px;
    background: var(--separator);
    opacity: 0.85;
  }

  .du-future-tick {
    display: block;
    height: 1.5px;
    margin-bottom: 1px;
    border-radius: 99px;
    background: var(--separator);
    opacity: 0.35;
  }

  .du-seg-b {
    display: block;
    width: 100%;
  }

  .du-seg-b.top {
    border-radius: 3px 3px 0 0;
  }

  .du-xax {
    position: relative;
    grid-column: 2;
    height: 15px;
    color: var(--tertiary);
    font-size: 10px;
    font-variant-numeric: tabular-nums;
  }

  .du-xax span {
    position: absolute;
    transform: translateX(-50%);
    white-space: nowrap;
  }

  .du-list-card {
    padding: 10px 6px 8px;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .du-pivot-bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 10px 8px;
  }

  .du-head {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 56px 78px 84px;
    column-gap: 16px;
    align-items: center;
    padding: 2px 10px 6px;
    color: var(--tertiary);
    font-size: 11px;
  }

  .du-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 56px 78px 84px;
    column-gap: 16px;
    align-items: center;
    padding: 7.5px 10px;
    border-radius: 8px;
    font-variant-numeric: tabular-nums;
  }

  .du-row.click {
    cursor: pointer;
  }

  .du-row.click:hover {
    background: var(--desk-card-hover);
  }

  .du-row--model {
    padding-top: 5px;
    padding-bottom: 5px;
    font-size: 11.5px;
  }

  .du-row-id {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 7px;
  }

  .du-chev {
    display: inline-grid;
    width: 11px;
    flex-shrink: 0;
    color: var(--tertiary);
    place-items: center;
    transition: transform 130ms ease;
  }

  .du-chev.open {
    transform: rotate(90deg);
  }

  .du-dot {
    width: 8px;
    height: 8px;
    flex-shrink: 0;
    border-radius: 50%;
  }

  .du-acc-nm {
    font-weight: 500;
  }

  .du-acc-nm.muted {
    color: var(--secondary);
  }

  .du-model-nm {
    overflow: hidden;
    padding-left: 18px;
    color: var(--secondary);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .du-plan {
    display: inline-flex;
    height: 18px;
    flex-shrink: 0;
    align-items: center;
    padding: 0 6.5px;
    border-radius: 99px;
    color: var(--secondary);
    background: rgba(128, 128, 136, 0.13);
    font-size: 10.5px;
    font-weight: 500;
    line-height: 1;
  }

  .du-act-dot {
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .du-r {
    text-align: right;
  }

  .du-sec {
    color: var(--secondary);
  }

  .du-ter {
    color: var(--tertiary);
  }

  .du-strong {
    font-weight: 600;
  }

  .du-bar {
    grid-column: 1 / -1;
    height: 4px;
    margin: 5.5px 0 0 0;
    overflow: hidden;
    border-radius: 99px;
    background: var(--meter-track);
  }

  .du-bar--fam {
    margin-left: 33px;
  }

  .du-bar--acc {
    margin-left: 18px;
  }

  .du-bar--flat {
    margin-left: 15px;
  }

  .du-bar i {
    display: block;
    height: 100%;
    border-radius: 99px;
  }

  .du-bar i.hatch {
    background-color: transparent !important;
    background-image: repeating-linear-gradient(
      135deg,
      currentColor 0 1.6px,
      transparent 1.6px 3.8px
    ) !important;
  }

  .du-children {
    display: flex;
    flex-direction: column;
    gap: 1px;
    margin-left: 16px;
    padding-left: 10px;
    border-left: 1px solid var(--separator);
  }

  .du-empty {
    padding: 16px 10px;
    color: var(--tertiary);
    font-size: 12px;
    text-align: center;
  }
</style>
