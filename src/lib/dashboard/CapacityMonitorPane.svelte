<script lang="ts">
  import { slide } from 'svelte/transition';
  import { getCapacityAnalytics } from '../backend';
  import Icon from '../Icon.svelte';
  import { t, translateBackendText } from '../i18n.svelte';
  import type { ProviderCatalogIndex } from '../metrics';
  import { slideMotion } from '../motion';
  import {
    familyAccountLayouts,
    familyPrimaryProviders,
    providerFamily,
    resolveAccountDefaultIdentifier,
  } from '../multiAccount';
  import ProviderIcon from '../ProviderIcon.svelte';
  import { accountCustomName } from '../providerNames';
  import type {
    AppSettings,
    CapacityAnalyticsResult,
    CapacityPoolSummary,
    UsageViewState,
  } from '../types';
  import {
    evaluateCapacityPool,
    formatShortCapUsd,
    formatUsd,
    type DashboardTooltipData,
    type EvaluatedCapacityPool,
  } from './dashboardHelpers';

  interface Props {
    catalog: ProviderCatalogIndex;
    settings: AppSettings;
    viewState: UsageViewState;
    refreshRevision: number;
    selectedFamily?: string;
    reducedMotion?: boolean;
    onHoverTip?: (event: MouseEvent, tip: DashboardTooltipData | null) => void;
    onLeaveTip?: () => void;
  }

  let {
    catalog,
    settings,
    viewState,
    refreshRevision,
    selectedFamily = 'all',
    reducedMotion = false,
    onHoverTip,
    onLeaveTip,
  }: Props = $props();

  let result = $state<CapacityAnalyticsResult | null>(null);
  let userSelectedKey = $state<string | null>(null);
  let idleDrawerOpen = $state(false);
  let error = $state<string | null>(null);
  let fetchSequence = 0;

  interface AccountCardGroup {
    providerId: string;
    accountName: string;
    plan: string | null;
    activeAccount: boolean;
    items: EvaluatedCapacityPool[];
  }

  interface FamilyCardGroup {
    familyId: string;
    familyName: string;
    accounts: AccountCardGroup[];
  }

  $effect(() => {
    void refreshRevision;
    const seq = ++fetchSequence;
    error = null;
    void getCapacityAnalytics({})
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
              : t('desk.capacity.loadFailed');
      });
  });

  function resolveFamilyName(familyId: string): string {
    const clean = providerFamily(familyId);
    if (catalog.provider(clean)) {
      return catalog.displayName(clean, settings.providerNames);
    }
    return clean;
  }

  function isSpendCapableFamily(familyId: string): boolean {
    const clean = providerFamily(familyId);
    if (!catalog.provider(clean)) return true;
    return catalog.supportsSpend(clean);
  }

  const allPools = $derived.by<EvaluatedCapacityPool[]>(() => {
    const recorded = result?.pools ?? [];
    const samples = result?.samples ?? [];
    const ordered: EvaluatedCapacityPool[] = [];
    const seenKeys: Record<string, boolean> = Object.create(null);

    for (const pool of recorded) {
      if (!isSpendCapableFamily(pool.familyId)) continue;
      const ev = evaluateCapacityPool(pool, samples, settings, viewState, catalog);
      if (!seenKeys[ev.key]) {
        seenKeys[ev.key] = true;
        ordered.push(ev);
      }
    }

    const primaries = familyPrimaryProviders(settings, catalog, true);
    for (const primary of primaries) {
      const familyId = providerFamily(primary.id);
      if (!catalog.supportsSpend(familyId)) continue;
      const familyName = resolveFamilyName(familyId);
      const accounts = familyAccountLayouts(settings, catalog, familyId, true);
      accounts.forEach((acc, idx) => {
        const view = viewState.providers[acc.id];
        const snap = view?.snapshot;
        if (!snap) return;
        const customRemark = accountCustomName(settings, acc.id);
        const defaultIdentifier = resolveAccountDefaultIdentifier(
          acc.id,
          idx,
          familyName,
          view,
          catalog,
        );
        for (const q of snap.quotas) {
          if (q.format !== 'percent' || q.estimated) continue;
          const key = `${acc.id}::${q.id}`;
          if (seenKeys[key]) continue;
          const synthetic: CapacityPoolSummary = {
            providerId: acc.id,
            familyId,
            displayName: customRemark || defaultIdentifier,
            quotaId: q.id,
            quotaLabel: q.label,
            plan: snap.plan,
            currentUsedPercent: q.usedPercent,
            currentResetsAt: q.resetsAt,
            periodSeconds: q.periodSeconds,
            quantizationStepPercent: 1,
            latestEstimate: null,
            highConfidenceCount: 0,
            lowConfidenceCount: 0,
            medianHighConfidenceCap100Usd: null,
            medianHighConfidenceCap100Tokens: null,
            trendSeries: [],
          };
          seenKeys[key] = true;
          ordered.push(evaluateCapacityPool(synthetic, samples, settings, viewState, catalog));
        }
      });
    }

    return ordered;
  });

  const filteredPools = $derived(
    selectedFamily === 'all'
      ? allPools
      : allPools.filter((p) => providerFamily(p.familyId) === providerFamily(selectedFamily)),
  );

  function groupPoolsByFamilyAndAccount(pools: EvaluatedCapacityPool[]): FamilyCardGroup[] {
    const orderedFamilies: FamilyCardGroup[] = [];
    const familiesById: Record<string, FamilyCardGroup> = Object.create(null);
    const accountsByKey: Record<string, AccountCardGroup> = Object.create(null);

    for (const item of pools) {
      const fid = providerFamily(item.familyId);
      let famGroup = familiesById[fid];
      if (!famGroup) {
        famGroup = {
          familyId: fid,
          familyName: resolveFamilyName(fid),
          accounts: [],
        };
        familiesById[fid] = famGroup;
        orderedFamilies.push(famGroup);
      }

      const accKey = `${fid}::${item.providerId}`;
      let accGroup = accountsByKey[accKey];
      if (!accGroup) {
        accGroup = {
          providerId: item.providerId,
          accountName: item.accountName,
          plan: item.plan,
          activeAccount: item.activeAccount,
          items: [],
        };
        accountsByKey[accKey] = accGroup;
        famGroup.accounts.push(accGroup);
      } else if (!accGroup.plan && item.plan) {
        accGroup.plan = item.plan;
      }
      accGroup.items.push(item);
    }

    return orderedFamilies;
  }

  const hasAnyActivePool = $derived(filteredPools.some((p) => !p.isIdle));
  const primaryPools = $derived(
    hasAnyActivePool ? filteredPools.filter((p) => !p.isIdle) : filteredPools,
  );
  const idlePools = $derived(hasAnyActivePool ? filteredPools.filter((p) => p.isIdle) : []);

  const groupedActiveFamilies = $derived(groupPoolsByFamilyAndAccount(primaryPools));

  const defaultPool = $derived(
    primaryPools.find((p) => p.state === 'down' || p.state === 'up') ??
      primaryPools.find((p) => p.state === 'flat') ??
      primaryPools.find((p) => p.estUsd !== null) ??
      primaryPools[0] ??
      filteredPools[0] ??
      null,
  );

  const current = $derived(
    (userSelectedKey ? filteredPools.find((p) => p.key === userSelectedKey) : null) ?? defaultPool,
  );

  const chartGeom = $derived.by(() => {
    const W = 476;
    const H = 142;
    const L = 42;
    const R = 14;
    const T = 16;
    const B = 23;
    const pw = W - L - R;
    const ph = H - T - B;

    if (!current || current.points.length === 0) {
      return {
        W,
        H,
        L,
        R,
        T,
        ph,
        lo: 0,
        hi: 100,
        avgY: null as number | null,
        lineD: '',
        color: 'var(--tertiary)',
        nodes: [] as Array<{
          x: number;
          y: number;
          isLast: boolean;
          dateLabel: string;
          tip: DashboardTooltipData;
        }>,
      };
    }

    const vals = current.points.map((pt) => pt.capUsd);
    const refVals =
      current.prevMeanUsd !== null && current.state !== 'pending'
        ? [...vals, current.prevMeanUsd]
        : vals;
    const lo = Math.max(0, Math.floor(Math.min(...refVals) * 0.85));
    const hi = Math.max(lo + 1, Math.ceil(Math.max(...refVals) * 1.09));
    const x = (i: number) => L + (pw * (i + 0.5)) / vals.length;
    const y = (v: number) => T + ph * (1 - (v - lo) / (hi - lo || 1));

    const pend = current.state === 'pending';
    const color = pend
      ? 'var(--tertiary)'
      : current.state === 'down'
        ? 'var(--meter-critical)'
        : current.state === 'up'
          ? 'var(--desk-ok)'
          : 'var(--meter-fill)';

    const lineD =
      vals.length > 1
        ? vals.map((v, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}`).join(' ')
        : '';

    const avgY =
      !pend && current.prevMeanUsd !== null ? Number(y(current.prevMeanUsd).toFixed(1)) : null;

    const nodes = current.points.map((pt, i) => ({
      x: Number(x(i).toFixed(1)),
      y: Number(y(pt.capUsd).toFixed(1)),
      isLast: i === current.points.length - 1,
      dateLabel: pt.dateLabel,
      tip: {
        title: pt.fullLabel,
        rows: [
          { label: t('desk.capacity.colUsed'), value: `$${pt.spentUsd.toFixed(1)}` },
          { label: t('desk.capacity.colShare'), value: pt.shareLabel },
          { label: t('desk.capacity.colCap'), value: formatShortCapUsd(pt.capUsd) },
        ],
      },
    }));

    return { W, H, L, R, T, ph, lo, hi, avgY, lineD, color, nodes };
  });
</script>

{#snippet trendBadge(pool: EvaluatedCapacityPool)}
  {#if pool.state === 'pending'}
    <span class="dc-pill pending">{t('desk.capacity.statePending')}</span>
  {:else if pool.state === 'down'}
    <span class="dc-pill down">
      <Icon name="trend-down" size={11} strokeWidth={2.3} />
      <span>{Math.abs(Math.round(pool.deltaPct))}%</span>
    </span>
  {:else if pool.state === 'up'}
    <span class="dc-pill up">
      <Icon name="trend-up" size={11} strokeWidth={2.3} />
      <span>{Math.round(pool.deltaPct)}%</span>
    </span>
  {:else}
    <span class="dc-pill flat">
      <Icon name="trend-flat" size={11} strokeWidth={2.3} />
      <span>{t('desk.capacity.stateFlat')}</span>
    </span>
  {/if}
{/snippet}

{#if error}
  <div class="dc-err-wrap">
    <div class="dc-err" role="alert">
      <Icon name="alert-circle" size={13} strokeWidth={2} />
      <span>{error}</span>
    </div>
  </div>
{/if}

{#if groupedActiveFamilies.length === 0 || !current}
  <div class="dc-empty-wrap">
    <div class="dc-empty-card">{t('desk.capacity.emptyShort')}</div>
  </div>
{:else}
  <div class="dc-split">
    <div class="dc-left" role="listbox" aria-label={t('desk.nav.capacity')}>
      {#each groupedActiveFamilies as grp (grp.familyId)}
        <div class="dc-fam-group" data-capacity-family={grp.familyId}>
          <div class="dc-fam-title">
            <ProviderIcon providerId={grp.familyId} size={14} />
            <strong>{grp.familyName}</strong>
          </div>

          <div class="dc-acc-stack">
            {#each grp.accounts as acc (acc.providerId)}
              <div class="dc-acc-card" data-capacity-account={acc.providerId}>
                <div class="dc-acc-head">
                  <div class="dc-acc-id">
                    <strong class="dc-acc-nm">{acc.accountName}</strong>
                    {#if acc.activeAccount}
                      <i class="dc-act-dot" aria-hidden="true"></i>
                    {/if}
                  </div>
                  {#if acc.plan}
                    <span class="dc-plan">{acc.plan}</span>
                  {/if}
                </div>

                <div class="dc-acc-pools">
                  {#each acc.items as item (item.key)}
                    <button
                      type="button"
                      role="option"
                      aria-selected={item.key === current.key}
                      class="dc-item"
                      class:on={item.key === current.key}
                      onclick={() => (userSelectedKey = item.key)}
                    >
                      <div class="dc-item-main">
                        <span class="dc-pool-nm">{item.poolLabel}</span>
                        <span class="dc-item-val">
                          {#if item.estUsd !== null}
                            ≈ <b>{formatShortCapUsd(item.estUsd)}</b>
                          {:else}
                            —
                          {/if}
                        </span>
                      </div>
                      {@render trendBadge(item)}
                    </button>
                  {/each}
                </div>
              </div>
            {/each}
          </div>
        </div>
      {/each}

      {#if idlePools.length > 0}
        <div class="dc-idle-sec">
          <button
            type="button"
            class="dc-idle-toggle"
            aria-expanded={idleDrawerOpen}
            onclick={() => (idleDrawerOpen = !idleDrawerOpen)}
          >
            <span class="dc-idle-chev" class:dc-idle-chev--open={idleDrawerOpen}>
              <Icon name="chevron-right" size={11} strokeWidth={2.2} />
            </span>
            <span>{t('desk.capacity.inactivePools', { count: idlePools.length })}</span>
          </button>

          {#if idleDrawerOpen}
            <div class="dc-idle-drawer" transition:slide={slideMotion(reducedMotion)}>
              <div class="dc-idle-card">
                {#each idlePools as item (item.key)}
                  <button
                    type="button"
                    role="option"
                    aria-selected={item.key === current.key}
                    class="dc-idle-row"
                    class:on={item.key === current.key}
                    onclick={() => (userSelectedKey = item.key)}
                  >
                    <div class="dc-idle-id">
                      <ProviderIcon providerId={item.familyId} size={12.5} />
                      <span>{item.accountName} · {item.poolLabel}</span>
                    </div>
                    <span class="dc-idle-pct">{item.curUsedPct ?? 0}%</span>
                  </button>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/if}
    </div>

    <div class="dc-right">
      {#key current.key}
        <div class="dc-right-inner" class:dc-right-anim={!reducedMotion}>
          <div class="dc-detail-head">
            <div class="dc-detail-id">
              <ProviderIcon providerId={current.familyId} size={17} />
              <strong>
                {resolveFamilyName(current.familyId)} · {current.accountName} · {current.poolLabel}
              </strong>
              {#if current.plan}
                <span class="dc-plan">{current.plan}</span>
              {/if}
            </div>
            {#if current.monthlyFeeUsd !== null}
              <span class="dc-fee">${current.monthlyFeeUsd}/{t('desk.common.monthShort')}</span>
            {/if}
          </div>

          <div class="dc-strip">
            <div class="dc-box">
              <span>{t('desk.capacity.currentCap')}</span>
              <div>
                <strong
                  >{current.estUsd !== null
                    ? `≈ ${formatShortCapUsd(current.estUsd)}`
                    : '—'}</strong
                >
                {#if current.rangeNote}
                  <small>{current.rangeNote}</small>
                {/if}
              </div>
            </div>

            <div class="dc-box">
              <span>{t('desk.capacity.cycleUsed')}</span>
              <div>
                <strong>
                  {current.curSpentUsd !== null
                    ? current.curSpentApproximate
                      ? `≈ ${formatUsd(current.curSpentUsd, 1)}`
                      : formatUsd(current.curSpentUsd, 1)
                    : '—'}
                </strong>
                {#if current.curUsedPct !== null}
                  <small>{current.curUsedPct}%</small>
                {/if}
              </div>
            </div>

            <div class="dc-box">
              <span>{t('desk.capacity.histMean')}</span>
              <div class="dc-box-mean">
                <strong>
                  {current.state === 'pending' || current.prevMeanUsd === null
                    ? '—'
                    : formatShortCapUsd(current.prevMeanUsd)}
                </strong>
                {@render trendBadge(current)}
              </div>
            </div>
          </div>

          <div class="dc-chart-box">
            <svg width="100%" viewBox={`0 0 ${chartGeom.W} ${chartGeom.H}`}>
              <line
                x1={chartGeom.L}
                x2={chartGeom.W - chartGeom.R}
                y1={chartGeom.T}
                y2={chartGeom.T}
                stroke="var(--separator)"
              />
              <line
                x1={chartGeom.L}
                x2={chartGeom.W - chartGeom.R}
                y1={chartGeom.T + chartGeom.ph}
                y2={chartGeom.T + chartGeom.ph}
                stroke="var(--separator)"
              />
              {#if chartGeom.avgY !== null}
                <line
                  x1={chartGeom.L}
                  x2={chartGeom.W - chartGeom.R}
                  y1={chartGeom.avgY}
                  y2={chartGeom.avgY}
                  stroke="var(--desk-pace-tick)"
                  stroke-opacity="0.45"
                  stroke-dasharray="3 3"
                />
              {/if}

              <text
                x={chartGeom.L - 8}
                y={chartGeom.T + 4}
                fill="var(--tertiary)"
                font-size="10"
                text-anchor="end"
              >
                ${chartGeom.hi}
              </text>
              {#if chartGeom.avgY !== null && current.prevMeanUsd !== null}
                <text
                  x={chartGeom.L - 8}
                  y={chartGeom.avgY + 3.5}
                  fill="var(--secondary)"
                  font-size="10"
                  text-anchor="end"
                >
                  {formatShortCapUsd(current.prevMeanUsd)}
                </text>
              {/if}
              <text
                x={chartGeom.L - 8}
                y={chartGeom.T + chartGeom.ph + 4}
                fill="var(--tertiary)"
                font-size="10"
                text-anchor="end"
              >
                ${chartGeom.lo}
              </text>

              {#if chartGeom.lineD}
                <path
                  d={chartGeom.lineD}
                  fill="none"
                  stroke={chartGeom.color}
                  stroke-width="2"
                  stroke-dasharray={current.state === 'pending' ? '4 3' : undefined}
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              {/if}

              {#each chartGeom.nodes as node, idx (idx)}
                <g
                  role="presentation"
                  onmouseenter={(e) => onHoverTip?.(e, node.tip)}
                  onmouseleave={() => onLeaveTip?.()}
                >
                  <line
                    x1={node.x}
                    x2={node.x}
                    y1={node.y}
                    y2={chartGeom.T + chartGeom.ph}
                    stroke="var(--separator)"
                    stroke-dasharray="2 2"
                  />
                  <circle cx={node.x} cy={node.y} r="12" fill="transparent" />
                  <circle
                    cx={node.x}
                    cy={node.y}
                    r={node.isLast ? 4.3 : 3.4}
                    fill={node.isLast ? chartGeom.color : 'var(--desk-subcard)'}
                    stroke={chartGeom.color}
                    stroke-width="2"
                  />
                  <text
                    x={node.x}
                    y={chartGeom.H - 5}
                    fill={node.isLast ? 'var(--text)' : 'var(--tertiary)'}
                    font-size="10"
                    font-weight={node.isLast ? '600' : '400'}
                    text-anchor="middle"
                  >
                    {node.dateLabel}
                  </text>
                </g>
              {/each}
            </svg>
          </div>

          {#if current.points.length > 0}
            <div>
              <div class="dc-hist-head">
                <span>{t('desk.capacity.historyTitle')}</span>
                <span class="dc-r">{t('desk.capacity.colUsed')}</span>
                <span class="dc-r">{t('desk.capacity.colShare')}</span>
                <span class="dc-r">{t('desk.capacity.colCap')}</span>
              </div>
              <div class="dc-hist-card">
                {#each [...current.points].reverse().slice(0, 5) as row, rIdx (rIdx)}
                  <div class="dc-hist-row">
                    <span class="dc-sec">{row.fullLabel}</span>
                    <span class="dc-r dc-sec">${row.spentUsd.toFixed(1)}</span>
                    <span class="dc-r dc-ter">{row.shareLabel}</span>
                    <strong class="dc-r">≈ {formatShortCapUsd(row.capUsd)}</strong>
                  </div>
                {/each}
              </div>
            </div>
          {/if}
        </div>
      {/key}
    </div>
  </div>
{/if}

<style>
  .dc-err-wrap,
  .dc-empty-wrap {
    padding: 16px 24px 0;
  }

  .dc-err {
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

  .dc-empty-card {
    padding: 18px;
    border-radius: 11px;
    background: var(--desk-card);
    color: var(--secondary);
    font-size: 12.5px;
    text-align: center;
  }

  .dc-split {
    display: grid;
    min-height: 0;
    flex: 1;
    grid-template-columns: 276px minmax(0, 1fr);
    column-gap: 16px;
    padding: 16px 24px 24px;
  }

  .dc-left {
    display: flex;
    flex-direction: column;
    gap: 13px;
    padding-right: 2px;
    overflow-y: auto;
  }

  .dc-fam-group {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .dc-fam-title {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 4px;
    font-size: 12.5px;
  }

  .dc-acc-stack {
    display: flex;
    flex-direction: column;
    gap: 7px;
  }

  .dc-acc-card {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 5px;
    border-radius: 11px;
    background: var(--desk-card);
  }

  .dc-acc-head {
    display: flex;
    min-height: 25px;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 4px 9px 5px;
    border-bottom: 1px solid color-mix(in srgb, var(--separator) 72%, transparent);
  }

  .dc-acc-id {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 6px;
  }

  .dc-acc-nm {
    overflow: hidden;
    font-size: 11.5px;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dc-acc-pools {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 2px;
  }

  .dc-item {
    display: flex;
    width: 100%;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 7px 9px;
    border: 0;
    border-radius: 8px;
    color: inherit;
    background: transparent;
    text-align: left;
    cursor: pointer;
    transition: background-color 110ms ease;
  }

  .dc-item:hover {
    background: var(--desk-card-hover);
  }

  .dc-item.on {
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
  }

  .dc-item-main {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 8px;
  }

  .dc-pool-nm {
    overflow: hidden;
    font-size: 12px;
    font-weight: 550;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dc-item-val {
    flex-shrink: 0;
    color: var(--secondary);
    font-size: 11.5px;
    font-variant-numeric: tabular-nums;
  }

  .dc-item-val b {
    color: var(--text);
    font-weight: 600;
  }

  .dc-act-dot {
    width: 6px;
    height: 6px;
    flex-shrink: 0;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .dc-idle-sec {
    display: flex;
    flex-direction: column;
    gap: 5px;
    padding-top: 2px;
  }

  .dc-idle-toggle {
    display: inline-flex;
    align-self: flex-start;
    align-items: center;
    gap: 5px;
    padding: 3px 6px;
    border: 0;
    border-radius: 6px;
    color: var(--tertiary);
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    font-weight: 500;
    cursor: pointer;
    transition:
      color 120ms ease,
      background-color 120ms ease;
  }

  .dc-idle-toggle:hover {
    color: var(--secondary);
    background: var(--button-hover);
  }

  .dc-idle-chev {
    display: inline-flex;
    transition: transform 200ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dc-idle-chev--open {
    transform: rotate(90deg);
  }

  .dc-idle-drawer {
    overflow: hidden;
  }

  .dc-idle-card {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 4px;
    border-radius: 10px;
    background: var(--desk-card);
  }

  .dc-idle-row {
    display: flex;
    width: 100%;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 6px 9px;
    border: 0;
    border-radius: 7px;
    color: var(--secondary);
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    text-align: left;
    cursor: pointer;
    transition:
      color 110ms ease,
      background-color 110ms ease;
  }

  .dc-idle-row:hover {
    color: var(--text);
    background: var(--desk-card-hover);
  }

  .dc-idle-row.on {
    color: var(--text);
    background: var(--desk-subcard);
    box-shadow: inset 0 0 0 1px var(--separator);
  }

  .dc-idle-id {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 6px;
  }

  .dc-idle-id > span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dc-idle-pct {
    flex-shrink: 0;
    color: var(--tertiary);
    font-size: 11px;
    font-variant-numeric: tabular-nums;
  }

  .dc-pill {
    display: inline-flex;
    height: 19px;
    flex-shrink: 0;
    align-items: center;
    gap: 3.5px;
    padding: 0 6.5px;
    border-radius: 99px;
    font-size: 11px;
    font-weight: 600;
    line-height: 1;
    white-space: nowrap;
  }

  .dc-pill.down {
    color: var(--meter-critical);
    background: color-mix(in srgb, var(--meter-critical) 13%, transparent);
  }

  .dc-pill.up {
    color: var(--desk-ok);
    background: color-mix(in srgb, var(--desk-ok) 13%, transparent);
  }

  .dc-pill.flat {
    color: var(--secondary);
    background: rgba(128, 128, 136, 0.11);
    font-weight: 500;
  }

  .dc-pill.pending {
    border: 1px dashed var(--separator);
    color: var(--tertiary);
    font-weight: 500;
  }

  .dc-right {
    display: flex;
    flex-direction: column;
    padding: 16px;
    border-radius: 11px;
    background: var(--desk-card);
    overflow-y: auto;
  }

  .dc-right-inner {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  @keyframes dc-detail-in {
    from {
      opacity: 0;
      transform: translateY(3px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  .dc-right-anim {
    animation: dc-detail-in 150ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .dc-detail-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .dc-detail-id {
    display: flex;
    min-width: 0;
    align-items: center;
    gap: 8px;
    font-size: 14.5px;
  }

  .dc-detail-id strong {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .dc-plan {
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

  .dc-fee {
    color: var(--secondary);
    font-size: 11.5px;
    white-space: nowrap;
  }

  .dc-strip {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 10px;
  }

  .dc-box {
    display: flex;
    flex-direction: column;
    gap: 3px;
    padding: 8.5px 12px;
    border-radius: 8px;
    background: var(--desk-subcard);
  }

  .dc-box > span {
    color: var(--secondary);
    font-size: 11px;
  }

  .dc-box > div {
    display: flex;
    align-items: baseline;
    gap: 7px;
  }

  .dc-box-mean {
    align-items: center !important;
  }

  .dc-box strong {
    font-size: 15px;
    font-weight: 650;
  }

  .dc-box small {
    color: var(--tertiary);
    font-size: 11px;
    font-weight: 400;
  }

  .dc-chart-box {
    padding: 10px 12px 6px;
    border-radius: 11px;
    background: var(--desk-subcard);
  }

  .dc-hist-head {
    display: grid;
    grid-template-columns: 1fr 78px 58px 76px;
    gap: 12px;
    padding: 0 12px 5px;
    color: var(--tertiary);
    font-size: 11px;
  }

  .dc-hist-card {
    overflow: hidden;
    border-radius: 11px;
    background: var(--desk-subcard);
  }

  .dc-hist-row {
    display: grid;
    height: 33px;
    grid-template-columns: 1fr 78px 58px 76px;
    gap: 12px;
    align-items: center;
    padding: 0 12px;
    font-size: 12px;
  }

  .dc-hist-row + .dc-hist-row {
    border-top: 1px solid var(--separator);
  }

  .dc-r {
    text-align: right;
  }

  .dc-sec {
    color: var(--secondary);
  }

  .dc-ter {
    color: var(--tertiary);
  }
</style>
