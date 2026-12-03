import { i18n, translateMetricLabel } from '../i18n.svelte';
import type { ProviderCatalogIndex } from '../metrics';
import {
  familyAccountLayouts,
  familyPrimaryProviders,
  providerFamily,
  resolveAccountDefaultIdentifier,
} from '../multiAccount';
import { accountCustomName } from '../providerNames';
import type {
  AnalyticsExportPayload,
  AppSettings,
  CapacityEstimateSample,
  CapacityPoolSummary,
  DashboardSection,
  MetricLayout,
  ProviderLink,
  ProviderSnapshot,
  ProviderViewState,
  QuotaWindow,
  UsageViewState,
  ValueMetric,
} from '../types';

export type PrimaryDashboardModule = 'quotas' | 'usage' | 'capacity' | 'services' | 'settings';

export function resolveDashboardNavigation(section?: DashboardSection | string | null): {
  module: PrimaryDashboardModule;
  serviceProviderId?: string;
} {
  const trimmed = section?.trim();
  if (!trimmed) return { module: 'quotas' };

  if (trimmed.startsWith('services:') || trimmed.startsWith('provider:')) {
    const rawId = trimmed.slice(trimmed.indexOf(':') + 1).trim();
    return {
      module: 'services',
      serviceProviderId: rawId ? providerFamily(rawId) : undefined,
    };
  }

  switch (trimmed) {
    case 'quotas':
    case 'overview':
      return { module: 'quotas' };
    case 'usage':
    case 'tokens':
      return { module: 'usage' };
    case 'capacity':
      return { module: 'capacity' };
    case 'services':
    case 'customize':
      return { module: 'services' };
    case 'settings':
      return { module: 'settings' };
    default:
      return { module: 'quotas' };
  }
}

const compactTokenFormatter = new Intl.NumberFormat('en-US', {
  notation: 'compact',
  maximumFractionDigits: 1,
});

const integerFormatter = new Intl.NumberFormat('en-US', {
  maximumFractionDigits: 0,
});

export function formatCompactTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '0';
  if (value < 1_000) return String(Math.round(value));
  return compactTokenFormatter.format(value);
}

export function formatExactTokens(value: number): string {
  if (!Number.isFinite(value) || value <= 0) return '0';
  return integerFormatter.format(Math.round(value));
}

export function formatUsd(value: number | null | undefined, minimumFractionDigits = 2): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  if (value > 0 && value < 0.01) {
    return `$${value.toFixed(4)}`;
  }
  return new Intl.NumberFormat('en-US', {
    style: 'currency',
    currency: 'USD',
    minimumFractionDigits,
    maximumFractionDigits: Math.max(minimumFractionDigits, 2),
  }).format(value);
}

export function formatShortCapUsd(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '—';
  if (value >= 20) return `$${Math.round(value)}`;
  if (value >= 1) return `$${value.toFixed(2)}`;
  return `$${value.toFixed(2)}`;
}

export function formatRatePercent(ratio: number, digits = 1): string {
  if (!Number.isFinite(ratio) || ratio <= 0) return digits === 0 ? '0%' : '0.0%';
  const pct = Math.min(100, Math.max(0, ratio * 100));
  return `${pct.toFixed(digits)}%`;
}

export function formatCompactDuration(milliseconds: number): string {
  const totalMinutes = Math.max(1, Math.round(milliseconds / 60_000));
  const days = Math.floor(totalMinutes / 1_440);
  const hours = Math.floor((totalMinutes % 1_440) / 60);
  const minutes = totalMinutes % 60;
  if (days > 0) {
    return hours > 0 ? `${days}d ${hours}h` : `${days}d`;
  }
  if (hours > 0) {
    return minutes > 0 ? `${hours}h ${minutes}m` : `${hours}h`;
  }
  return `${minutes}m`;
}

export function formatCycleShortDate(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '—';
  const d = new Date(ms);
  const mo = String(d.getMonth() + 1).padStart(2, '0');
  const da = String(d.getDate()).padStart(2, '0');
  return `${mo}/${da}`;
}

export function formatCycleDateTime(ms: number, periodSeconds: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return '—';
  const d = new Date(ms);
  const mo = String(d.getMonth() + 1).padStart(2, '0');
  const da = String(d.getDate()).padStart(2, '0');
  if (periodSeconds > 0 && periodSeconds <= 86_400) {
    const hh = String(d.getHours()).padStart(2, '0');
    const mm = String(d.getMinutes()).padStart(2, '0');
    return `${mo}/${da} ${hh}:${mm}`;
  }
  return `${mo}/${da}`;
}

export function triggerExportDownload(payload: AnalyticsExportPayload): boolean {
  if (typeof document === 'undefined' || typeof URL === 'undefined' || !URL.createObjectURL) {
    return false;
  }
  const blob = new Blob([payload.content], { type: payload.mimeType });
  const url = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = url;
  anchor.download = payload.filename;
  anchor.style.display = 'none';
  document.body.appendChild(anchor);
  anchor.click();
  document.body.removeChild(anchor);
  setTimeout(() => URL.revokeObjectURL(url), 1_000);
  return true;
}

/* =========================================================
   Structured Tooltip Data (Zero HTML Injection)
   ========================================================= */
export interface DashboardTooltipRow {
  label: string;
  value?: string;
}

export interface DashboardTooltipData {
  title: string;
  rows?: DashboardTooltipRow[];
}

/* =========================================================
   Quotas Page (Scheme B) View Model Builder
   ========================================================= */
export interface InlineKvTag {
  id: string;
  label: string;
  shortValue: string;
  expiringSoon: boolean;
  tooltip: DashboardTooltipData | null;
}

export type ResetCreditSeverity = 'zero' | 'normal' | 'warning' | 'critical';

export interface AccountResetCreditsTag {
  label: string;
  count: number;
  expiriesAt: string[];
  severity: ResetCreditSeverity;
}

export interface AccountBarItem {
  id: string;
  quota: QuotaWindow;
  isSessionWindow: boolean;
  draggable: boolean;
}

export interface QuotaAccountRowModel {
  accountId: string;
  customRemark: string;
  defaultEmailLabel: string;
  accountName: string;
  plan: string | null;
  activeAccount: boolean;
  refreshing: boolean;
  error: string | null;
  errorKind: ProviderViewState['errorKind'];
  primaryBars: AccountBarItem[];
  secondaryBars: AccountBarItem[];
  kvs: InlineKvTag[];
  resetCredits: AccountResetCreditsTag | null;
}

export interface QuotaFamilySectionModel {
  familyId: string;
  familyName: string;
  links: ProviderLink[];
  linkTargetProviderId: string;
  accounts: QuotaAccountRowModel[];
}

function formatDollarPair(used: number, limit: number | null): string {
  const u = `$${used.toFixed(2)}`;
  if (limit !== null && Number.isFinite(limit) && limit > 0) {
    const l = Number.isInteger(limit) ? `$${limit}` : `$${limit.toFixed(2)}`;
    return `${u} / ${l}`;
  }
  return u;
}

function buildValueMetricTag(metric: ValueMetric, now: number): InlineKvTag | null {
  if (metric.values.length === 0) return null;
  const label = translateMetricLabel(metric.label);
  const primary = metric.values[0];
  let shortValue: string;
  if (primary.kind === 'dollars') {
    const second = metric.values[1];
    shortValue =
      second && second.kind === 'dollars'
        ? formatDollarPair(primary.number, second.number)
        : `$${primary.number.toFixed(2)}`;
  } else {
    shortValue = String(Math.round(primary.number));
  }

  let expiringSoon = false;
  const rows: DashboardTooltipRow[] = [];
  metric.expiriesAt.forEach((iso, idx) => {
    const ms = Date.parse(iso);
    if (Number.isFinite(ms) && ms > now) {
      const rem = ms - now;
      if (rem <= 7 * 86_400_000) expiringSoon = true;
      rows.push({ label: `#${idx + 1}`, value: formatCompactDuration(rem) });
    }
  });

  return {
    id: metric.id,
    label,
    shortValue,
    expiringSoon,
    tooltip: rows.length > 0 ? { title: label, rows } : null,
  };
}

function computeResetSeverity(
  count: number,
  expiriesAt: string[],
  now: number,
): ResetCreditSeverity {
  if (count <= 0) return 'zero';
  let best: ResetCreditSeverity = 'normal';
  for (const iso of expiriesAt) {
    const ms = Date.parse(iso);
    if (!Number.isFinite(ms)) continue;
    const rem = ms - now;
    if (rem <= 48 * 3_600_000) return 'critical';
    if (rem <= 7 * 86_400_000) best = 'warning';
  }
  return best;
}

function extractAccountMetrics(
  familyMetrics: MetricLayout[],
  snapshot: ProviderSnapshot | null,
  catalog: ProviderCatalogIndex,
  familyId: string,
  now: number,
): {
  primaryBars: AccountBarItem[];
  secondaryBars: AccountBarItem[];
  kvs: InlineKvTag[];
  resetCredits: AccountResetCreditsTag | null;
} {
  if (!snapshot) {
    return { primaryBars: [], secondaryBars: [], kvs: [], resetCredits: null };
  }

  const quotaMap = new Map(snapshot.quotas.map((q) => [q.id, q]));
  const valueMap = new Map(snapshot.valueMetrics.map((v) => [v.id, v]));
  const pinnedBars: AccountBarItem[] = [];
  const expBars: AccountBarItem[] = [];
  const kvs: InlineKvTag[] = [];
  let resetCredits: AccountResetCreditsTag | null = null;

  const familyDef = catalog.provider(familyId);
  const staticQuotaIds = new Set<string>();
  for (const def of familyDef?.metrics ?? []) {
    if (def.source.kind === 'quota' || def.source.kind === 'quotaOrValue') {
      staticQuotaIds.add(def.source.sourceId);
    }
  }
  for (const layout of familyMetrics) {
    const def = catalog.metric(layout.id);
    if (def && (def.source.kind === 'quota' || def.source.kind === 'quotaOrValue')) {
      staticQuotaIds.add(def.source.sourceId);
    }
  }

  for (const layout of familyMetrics) {
    if (!layout.enabled) continue;
    const def = catalog.metric(layout.id);
    if (!def) continue;

    if (def.source.kind === 'quota' || def.source.kind === 'quotaOrValue') {
      const q = quotaMap.get(def.source.sourceId);
      if (q) {
        if (q.format === 'dollars') {
          if (q.usedValue !== null) {
            kvs.push({
              id: layout.id,
              label: translateMetricLabel(q.label),
              shortValue: formatDollarPair(q.usedValue, q.limitValue),
              expiringSoon: false,
              tooltip: null,
            });
          }
        } else {
          const item: AccountBarItem = {
            id: layout.id,
            quota: q,
            isSessionWindow: def.source.sessionWindow,
            draggable: true,
          };
          if (layout.section === 'alwaysVisible') pinnedBars.push(item);
          else expBars.push(item);
        }
        continue;
      }
      if (def.source.kind === 'quotaOrValue') {
        const vm = valueMap.get(def.source.sourceId);
        if (vm) {
          const tag = buildValueMetricTag(vm, now);
          if (tag) kvs.push(tag);
        }
      }
    } else if (def.source.kind === 'value') {
      if (def.source.sourceId === 'rateLimitResets') {
        const vm = valueMap.get('rateLimitResets');
        if (vm) {
          const count = vm.values[0]
            ? Math.max(0, Math.round(vm.values[0].number))
            : vm.expiriesAt.length;
          resetCredits = {
            label: translateMetricLabel(vm.label || def.label),
            count,
            expiriesAt: vm.expiriesAt,
            severity: computeResetSeverity(count, vm.expiriesAt, now),
          };
        } else if (familyId === 'codex') {
          resetCredits = {
            label: translateMetricLabel(def.label),
            count: 0,
            expiriesAt: [],
            severity: 'zero',
          };
        }
        continue;
      }
      const vm = valueMap.get(def.source.sourceId);
      if (vm) {
        const tag = buildValueMetricTag(vm, now);
        if (tag) kvs.push(tag);
      }
    }
  }

  if (familyDef?.dynamicQuotas) {
    for (const q of snapshot.quotas) {
      if (staticQuotaIds.has(q.id)) continue;
      if (q.format === 'dollars') {
        if (q.usedValue !== null) {
          kvs.push({
            id: `dyn:${q.id}`,
            label: translateMetricLabel(q.label),
            shortValue: formatDollarPair(q.usedValue, q.limitValue),
            expiringSoon: false,
            tooltip: null,
          });
        }
      } else {
        const item: AccountBarItem = {
          id: `dyn:${q.id}`,
          quota: q,
          isSessionWindow: q.periodSeconds > 0 && q.periodSeconds <= 5 * 3_600,
          draggable: false,
        };
        if (pinnedBars.length < 2) pinnedBars.push(item);
        else expBars.push(item);
      }
    }
  }

  return {
    primaryBars: pinnedBars,
    secondaryBars: expBars,
    kvs,
    resetCredits,
  };
}

export function buildQuotaSections(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  viewState: UsageViewState,
  now: number,
): QuotaFamilySectionModel[] {
  const primaries = familyPrimaryProviders(settings, catalog, true);
  const sections: QuotaFamilySectionModel[] = [];

  for (const primary of primaries) {
    const familyId = providerFamily(primary.id);
    const familyName = catalog.displayName(familyId, settings.providerNames);
    const familyDef = catalog.provider(familyId);
    const accountLayouts = familyAccountLayouts(settings, catalog, familyId, true);
    if (accountLayouts.length === 0) continue;

    const accountRows: QuotaAccountRowModel[] = accountLayouts.map((acc, index) => {
      const view = viewState.providers[acc.id];
      const snapshot = view?.snapshot ?? null;
      const customRemark = accountCustomName(settings, acc.id);
      const defaultEmailLabel = resolveAccountDefaultIdentifier(
        acc.id,
        index,
        familyName,
        view,
        catalog,
      );
      const { primaryBars, secondaryBars, kvs, resetCredits } = extractAccountMetrics(
        primary.metrics,
        snapshot,
        catalog,
        familyId,
        now,
      );
      return {
        accountId: acc.id,
        customRemark,
        defaultEmailLabel,
        accountName: customRemark || defaultEmailLabel,
        plan: snapshot?.plan ?? null,
        activeAccount: Boolean(view?.activeAccount ?? accountLayouts.length === 1),
        refreshing: Boolean(view?.refreshing),
        error: view?.error ?? null,
        errorKind: view?.errorKind ?? null,
        primaryBars,
        secondaryBars,
        kvs,
        resetCredits,
      };
    });

    const activeAcc = accountRows.find((a) => a.activeAccount) ?? accountRows[0];
    sections.push({
      familyId,
      familyName,
      links: familyDef?.links ?? [],
      linkTargetProviderId: activeAcc?.accountId ?? primary.id,
      accounts: accountRows,
    });
  }

  return sections;
}

/* =========================================================
   Capacity Page (Scheme C) Evaluation & Non-Gradient Geometry
   ========================================================= */
export type CapacityTrendState = 'up' | 'down' | 'flat' | 'pending';

export interface CapacityCyclePoint {
  dateLabel: string;
  fullLabel: string;
  capUsd: number;
  usedPct: number;
  shareLabel: string;
  spentUsd: number;
  isCurrent: boolean;
}

export interface EvaluatedCapacityPool {
  key: string;
  providerId: string;
  familyId: string;
  accountName: string;
  quotaId: string;
  poolLabel: string;
  plan: string | null;
  activeAccount: boolean;
  isIdle: boolean;
  monthlyFeeUsd: number | null;
  estUsd: number | null;
  rangeNote: string | null;
  curSpentUsd: number | null;
  curSpentApproximate: boolean;
  curUsedPct: number | null;
  prevMeanUsd: number | null;
  deltaPct: number;
  state: CapacityTrendState;
  points: CapacityCyclePoint[];
}

const TREND_NOISE_THRESHOLD_PCT = 5.0;

function escapePrefixRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function cleanCapacityPoolLabel(
  rawQuotaLabel: string,
  familyId: string,
  familyName?: string,
): string {
  const translated = translateMetricLabel(rawQuotaLabel).trim();
  const cleanFamily = providerFamily(familyId);
  const prefixes = new Set<string>();
  if (cleanFamily === 'codex') {
    prefixes.add('Codex');
    prefixes.add('ChatGPT');
  } else if (cleanFamily === 'claude') {
    prefixes.add('Claude');
  }
  if (familyName?.trim()) {
    prefixes.add(familyName.trim());
  }
  for (const prefix of prefixes) {
    const stripped = translated
      .replace(new RegExp(`^${escapePrefixRegExp(prefix)}\\s*[·—-]\\s*`, 'i'), '')
      .trim();
    if (stripped && stripped !== translated) {
      return stripped;
    }
  }
  return translated;
}

export interface CapacityServiceFilterOption {
  familyId: string;
  familyName: string;
  accountCount: number;
}

export function buildCapacityServiceFilterOptions(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
): {
  options: CapacityServiceFilterOption[];
  totalAccounts: number;
} {
  const primaries = familyPrimaryProviders(settings, catalog, true);
  const options: CapacityServiceFilterOption[] = [];
  let totalAccounts = 0;

  for (const primary of primaries) {
    const familyId = providerFamily(primary.id);
    if (!catalog.supportsSpend(familyId)) continue;
    const accounts = familyAccountLayouts(settings, catalog, familyId, true);
    if (accounts.length === 0) continue;
    const familyName = catalog.displayName(familyId, settings.providerNames);
    options.push({
      familyId,
      familyName,
      accountCount: accounts.length,
    });
    totalAccounts += accounts.length;
  }

  return { options, totalAccounts };
}

export function evaluateCapacityPool(
  pool: CapacityPoolSummary,
  allSamples: CapacityEstimateSample[],
  settings: AppSettings,
  viewState: UsageViewState,
  catalog?: ProviderCatalogIndex,
): EvaluatedCapacityPool {
  const cleanFamily = providerFamily(pool.familyId);
  const familyName = catalog?.provider(cleanFamily)
    ? catalog.displayName(cleanFamily, settings.providerNames)
    : undefined;
  const view = viewState.providers[pool.providerId];
  const customAccName = accountCustomName(settings, pool.providerId);
  const rawDisplay = pool.displayName.trim();
  const strippedDisplay = familyName
    ? rawDisplay
        .replace(new RegExp(`^${escapePrefixRegExp(familyName)}\\s*[·—-]\\s*`, 'i'), '')
        .trim()
    : rawDisplay;
  const accountName =
    customAccName ||
    view?.accountEmail?.trim() ||
    view?.accountLabel?.trim() ||
    strippedDisplay ||
    rawDisplay;
  const poolLabel = cleanCapacityPoolLabel(pool.quotaLabel, cleanFamily, familyName);
  const liveQuota = view?.snapshot?.quotas.find((q) => q.id === pool.quotaId);
  const feeCents =
    settings.subscriptionMonthlyCents?.[pool.providerId] ??
    settings.subscriptionMonthlyCents?.[pool.familyId];
  const monthlyFeeUsd = feeCents && feeCents > 0 ? Math.round(feeCents) / 100 : null;

  const highSeries = pool.trendSeries.filter((s) => s.confidence === 'high');
  const poolSamples = allSamples
    .filter((s) => s.providerId === pool.providerId && s.quotaId === pool.quotaId)
    .sort((a, b) => a.windowEndMs - b.windowEndMs);

  const latestHigh = highSeries.at(-1) ?? null;
  const latestAny = pool.latestEstimate ?? poolSamples.at(-1) ?? null;
  const estSource = latestHigh ?? latestAny;
  const estUsd =
    latestHigh?.impliedCap100Usd ??
    pool.medianHighConfidenceCap100Usd ??
    latestAny?.impliedCap100Usd ??
    null;

  let rangeNote: string | null = null;
  if (estSource && Number.isFinite(estSource.lowerBoundCap100Usd)) {
    const lo = formatShortCapUsd(estSource.lowerBoundCap100Usd);
    if (estSource.upperBoundCap100Usd !== null && Number.isFinite(estSource.upperBoundCap100Usd)) {
      rangeNote = `${lo}–${formatShortCapUsd(estSource.upperBoundCap100Usd)}`;
    } else {
      rangeNote = `≥ ${lo}`;
    }
  }

  const rawUsedPct = liveQuota?.usedPercent ?? pool.currentUsedPercent;
  const curUsedPct =
    rawUsedPct !== null && rawUsedPct !== undefined && Number.isFinite(rawUsedPct)
      ? Math.round(Math.min(100, Math.max(0, rawUsedPct)))
      : null;

  let curSpentUsd: number | null = null;
  let curSpentApproximate = false;
  if (
    pool.currentCycleCostUsd !== null &&
    pool.currentCycleCostUsd !== undefined &&
    Number.isFinite(pool.currentCycleCostUsd)
  ) {
    curSpentUsd = pool.currentCycleCostUsd;
  } else if (curUsedPct === 0) {
    curSpentUsd = 0;
  } else if (estUsd !== null && curUsedPct !== null) {
    curSpentUsd = (estUsd * curUsedPct) / 100;
    curSpentApproximate = true;
  }

  let state: CapacityTrendState = 'pending';
  let prevMeanUsd: number | null = null;
  let deltaPct = 0;

  if (highSeries.length >= 2 && latestHigh) {
    const prior = highSeries.slice(0, -1);
    const mean = prior.reduce((acc, s) => acc + s.impliedCap100Usd, 0) / prior.length;
    if (mean > 0) {
      prevMeanUsd = mean;
      deltaPct = ((latestHigh.impliedCap100Usd - mean) / mean) * 100;
      if (deltaPct <= -TREND_NOISE_THRESHOLD_PCT) {
        state = 'down';
      } else if (deltaPct >= TREND_NOISE_THRESHOLD_PCT) {
        state = 'up';
      } else {
        state = 'flat';
      }
    }
  }

  const sourceSeries = highSeries.length >= 2 ? highSeries.slice(-8) : poolSamples.slice(-6);
  const currentLabel = i18n.locale === 'zh-CN' ? '当前' : 'Now';
  const points: CapacityCyclePoint[] = sourceSeries.map((s, idx) => {
    const isLast = idx === sourceSeries.length - 1;
    const isActiveCycle = Boolean(pool.currentResetsAt && s.cycleResetsAt === pool.currentResetsAt);
    const startRounded = Math.round(s.startPercent);
    const endRounded = Math.round(s.endPercent);
    const deltaRounded = Math.round(s.deltaPercent);
    return {
      dateLabel: isLast && isActiveCycle ? currentLabel : formatCycleShortDate(s.windowEndMs),
      fullLabel: formatCycleDateTime(s.windowEndMs, s.periodSeconds || pool.periodSeconds),
      capUsd: s.impliedCap100Usd,
      usedPct: deltaRounded,
      shareLabel: startRounded > 0 ? `${startRounded}→${endRounded}%` : `${deltaRounded}%`,
      spentUsd: s.attributedCostUsd,
      isCurrent: isLast,
    };
  });

  const isIdle =
    points.length === 0 &&
    estUsd === null &&
    (curUsedPct === null || curUsedPct <= 0) &&
    (curSpentUsd === null || curSpentUsd <= 0);

  return {
    key: `${pool.providerId}::${pool.quotaId}`,
    providerId: pool.providerId,
    familyId: pool.familyId,
    accountName,
    quotaId: pool.quotaId,
    poolLabel,
    plan: liveQuota ? (view?.snapshot?.plan ?? pool.plan) : pool.plan,
    activeAccount: Boolean(view?.activeAccount),
    isIdle,
    monthlyFeeUsd,
    estUsd,
    rangeNote,
    curSpentUsd,
    curSpentApproximate,
    curUsedPct,
    prevMeanUsd,
    deltaPct,
    state,
    points,
  };
}
