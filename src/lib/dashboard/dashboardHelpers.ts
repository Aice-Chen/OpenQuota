import { i18n, t, translateMetricLabel } from '../i18n.svelte';
import type { ProviderCatalogIndex } from '../metrics';
import {
  buildEnabledFamilySpendProviders,
  familyAccountLayouts,
  familyPrimaryProviders,
  providerFamily,
  resolveAccountCapsuleLabel,
} from '../multiAccount';
import { projectPace, quotaBarSeverity, type PaceSeverity, type QuotaBarSeverity } from '../pacing';
import { projectSpend } from '../totalSpend';
import type {
  AnalyticsExportPayload,
  AppSettings,
  CapacityEstimateSample,
  DashboardSection,
  ProviderSnapshot,
  ProviderViewState,
  QuotaWindow,
  TokenTrendPoint,
  UsageHistory,
  UsageViewState,
} from '../types';

export type PrimaryDashboardModule = 'overview' | 'tokens' | 'capacity' | 'settings';
export type SettingsSubTab = 'accounts' | 'customize' | 'storage' | 'general';

export function resolveDashboardNavigation(section?: DashboardSection | string | null): {
  module: PrimaryDashboardModule;
  settingsSubTab?: SettingsSubTab;
} {
  if (section === 'customize') {
    return { module: 'settings', settingsSubTab: 'customize' };
  }
  if (
    section === 'tokens' ||
    section === 'capacity' ||
    section === 'settings' ||
    section === 'overview'
  ) {
    return { module: section };
  }
  return { module: 'overview' };
}

const EMPTY_USAGE_HISTORY: UsageHistory = {
  today: null,
  yesterday: null,
  last30Days: null,
  daily: [],
  unknownModels: [],
};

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

export function formatCapUsd(value: number | null | undefined): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return '∞';
  if (value >= 100) return `$${value.toFixed(1)}`;
  return `$${value.toFixed(2)}`;
}

export function formatRatePercent(ratio: number): string {
  if (!Number.isFinite(ratio) || ratio <= 0) return '0.0%';
  return `${(Math.min(1, Math.max(0, ratio)) * 100).toFixed(1)}%`;
}

export function formatStepNumber(value: number): string {
  if (!Number.isFinite(value)) return '0';
  const rounded = Math.round(value * 10) / 10;
  return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(1);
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

export interface WindowPacingEvaluation {
  hasCycleData: boolean;
  elapsedSeconds: number;
  remainingSeconds: number;
  burnRateLabel: string | null;
  projectionLabel: string | null;
  severity: PaceSeverity;
  barSeverity: QuotaBarSeverity;
  tone: 'neutral' | 'positive' | 'warning' | 'critical';
}

export function evaluateQuotaPacing(window: QuotaWindow, now: number): WindowPacingEvaluation {
  const barSeverity = quotaBarSeverity(window);
  if (window.format !== 'percent' || !window.resetsAt || window.periodSeconds <= 0) {
    return {
      hasCycleData: false,
      elapsedSeconds: 0,
      remainingSeconds: 0,
      burnRateLabel: null,
      projectionLabel: null,
      severity: 'level',
      barSeverity,
      tone: 'neutral',
    };
  }

  const resetMs = Date.parse(window.resetsAt);
  if (!Number.isFinite(resetMs) || resetMs <= now) {
    const spent = Math.round(100 - Math.min(100, Math.max(0, window.usedPercent))) <= 0;
    return {
      hasCycleData: false,
      elapsedSeconds: window.periodSeconds,
      remainingSeconds: 0,
      burnRateLabel: null,
      projectionLabel: spent ? t('desk.overview.projSpent') : null,
      severity: spent ? 'spent' : 'level',
      barSeverity,
      tone: spent ? 'critical' : 'neutral',
    };
  }

  const remainingSeconds = Math.max(0, (resetMs - now) / 1_000);
  const elapsedSeconds = Math.max(
    0,
    Math.min(window.periodSeconds, window.periodSeconds - remainingSeconds),
  );
  const used = Math.min(100, Math.max(0, window.usedPercent));
  const pace = projectPace(window, now);

  let burnRateLabel: string | null = null;
  if (used <= 0) {
    burnRateLabel = t('desk.overview.burnIdle');
  } else if (elapsedSeconds >= 60) {
    if (window.periodSeconds <= 86_400) {
      const perHour = used / (elapsedSeconds / 3_600);
      const formatted = (perHour >= 10 ? perHour.toFixed(1) : perHour.toFixed(2)).replace(
        /\.?0+$/,
        '',
      );
      burnRateLabel = t('desk.overview.burnPerHour', { rate: formatted });
    } else {
      const perDay = used / (elapsedSeconds / 86_400);
      const formatted = (perDay >= 10 ? perDay.toFixed(1) : perDay.toFixed(2)).replace(
        /\.?0+$/,
        '',
      );
      burnRateLabel = t('desk.overview.burnPerDay', { rate: formatted });
    }
  }

  if (pace.severity === 'spent' || Math.round(100 - used) <= 0) {
    return {
      hasCycleData: true,
      elapsedSeconds,
      remainingSeconds,
      burnRateLabel,
      projectionLabel: t('desk.overview.projSpent'),
      severity: 'spent',
      barSeverity,
      tone: 'critical',
    };
  }

  if (used <= 0) {
    return {
      hasCycleData: true,
      elapsedSeconds,
      remainingSeconds,
      burnRateLabel,
      projectionLabel: t('desk.overview.projRemaining', { percent: 100 }),
      severity: pace.severity,
      barSeverity,
      tone: 'neutral',
    };
  }

  const minCalibrationSeconds = Math.max(60, window.periodSeconds * 0.01);
  if (elapsedSeconds < minCalibrationSeconds) {
    return {
      hasCycleData: true,
      elapsedSeconds,
      remainingSeconds,
      burnRateLabel,
      projectionLabel: t('desk.overview.projCalibrating'),
      severity: 'level',
      barSeverity,
      tone: 'neutral',
    };
  }

  const progress = Math.min(1, Math.max(0.0001, elapsedSeconds / window.periodSeconds));
  const projectedUsed = pace.projectedUsedPercent ?? used / progress;

  if (pace.severity === 'runningOut' || projectedUsed > 100) {
    const cycleStartMs = resetMs - window.periodSeconds * 1_000;
    const estimatedRunOutMs = pace.runOutAt ?? cycleStartMs + (elapsedSeconds * 1_000 * 100) / used;
    if (Number.isFinite(estimatedRunOutMs) && estimatedRunOutMs < resetMs - 60_000) {
      const earlyMs = Math.max(60_000, resetMs - estimatedRunOutMs);
      return {
        hasCycleData: true,
        elapsedSeconds,
        remainingSeconds,
        burnRateLabel,
        projectionLabel: t('desk.overview.projRunOutEarly', {
          duration: formatCompactDuration(earlyMs),
        }),
        severity: 'runningOut',
        barSeverity,
        tone: 'critical',
      };
    }
    return {
      hasCycleData: true,
      elapsedSeconds,
      remainingSeconds,
      burnRateLabel,
      projectionLabel: t('desk.overview.projHitLimit'),
      severity: 'runningOut',
      barSeverity,
      tone: 'critical',
    };
  }

  const remainPct = Math.max(0, Math.min(100, Math.round(100 - projectedUsed)));
  return {
    hasCycleData: true,
    elapsedSeconds,
    remainingSeconds,
    burnRateLabel,
    projectionLabel: t('desk.overview.projRemaining', { percent: remainPct }),
    severity: pace.severity,
    barSeverity,
    tone: pace.severity === 'close' ? 'warning' : 'positive',
  };
}

export interface OverviewAccountCardItem {
  accountId: string;
  familyId: string;
  familyName: string;
  accountSubtitle: string | null;
  displayTitle: string;
  activeAccount: boolean;
  plan: string | null;
  view: ProviderViewState | undefined;
  snapshot: ProviderSnapshot | null;
  refreshing: boolean;
  stale: boolean;
  error: string | null;
}

export interface OverviewSummaryModel {
  todayCostUsd: number;
  todayTokens: number;
  days30CostUsd: number;
  days30Tokens: number;
  enabledAccountCount: number;
  activeAccountCount: number;
  enabledFamilyCount: number;
  mostConstrained: {
    remainingPercent: number;
    usedPercent: number;
    accountTitle: string;
    windowLabel: string;
    severity: QuotaBarSeverity;
  } | null;
  accounts: OverviewAccountCardItem[];
}

export function buildOverviewSummary(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  viewState: UsageViewState,
): OverviewSummaryModel {
  const enabledFamilies = familyPrimaryProviders(settings, catalog, true);
  const spendProviders = buildEnabledFamilySpendProviders(
    settings,
    catalog,
    viewState,
    EMPTY_USAGE_HISTORY,
  );

  const todayCost = projectSpend(spendProviders, 'today', 'cost').centerValue ?? 0;
  const todayTokens = projectSpend(spendProviders, 'today', 'tokens').centerValue ?? 0;
  const days30Cost = projectSpend(spendProviders, 'last30Days', 'cost').centerValue ?? 0;
  const days30Tokens = projectSpend(spendProviders, 'last30Days', 'tokens').centerValue ?? 0;

  const accounts: OverviewAccountCardItem[] = [];
  let mostConstrained: OverviewSummaryModel['mostConstrained'] = null;

  for (const primary of enabledFamilies) {
    const familyId = providerFamily(primary.id);
    const familyName = catalog.displayName(familyId, settings.providerNames);
    const familyAccounts = familyAccountLayouts(settings, catalog, familyId, true);
    familyAccounts.forEach((layout, index) => {
      const view = viewState.providers[layout.id];
      const snapshot = view?.snapshot ?? null;
      const capsuleLabel = resolveAccountCapsuleLabel(
        layout.id,
        index,
        familyName,
        settings,
        view,
        catalog,
      );
      const showSubtitle = familyAccounts.length > 1 || capsuleLabel !== '#1';
      const accountSubtitle = showSubtitle ? capsuleLabel : null;
      const displayTitle = accountSubtitle ? `${familyName} · ${accountSubtitle}` : familyName;

      accounts.push({
        accountId: layout.id,
        familyId,
        familyName,
        accountSubtitle,
        displayTitle,
        activeAccount: Boolean(view?.activeAccount),
        plan: snapshot?.plan ?? null,
        view,
        snapshot,
        refreshing: Boolean(view?.refreshing),
        stale: Boolean(view?.stale),
        error: view?.error ?? null,
      });

      for (const quota of snapshot?.quotas ?? []) {
        if (quota.format !== 'percent') continue;
        const used = Math.min(100, Math.max(0, quota.usedPercent));
        const remaining = Math.round(Math.max(0, 100 - used));
        if (!mostConstrained || remaining < mostConstrained.remainingPercent) {
          mostConstrained = {
            remainingPercent: remaining,
            usedPercent: Math.round(used),
            accountTitle: displayTitle,
            windowLabel: translateMetricLabel(quota.label),
            severity: quotaBarSeverity(quota),
          };
        }
      }
    });
  }

  return {
    todayCostUsd: todayCost,
    todayTokens,
    days30CostUsd: days30Cost,
    days30Tokens: days30Tokens,
    enabledAccountCount: accounts.length,
    activeAccountCount: accounts.filter((item) => item.activeAccount).length,
    enabledFamilyCount: enabledFamilies.length,
    mostConstrained,
    accounts,
  };
}

const QUOTA_POOL_LABELS: Record<string, { en: string; zh: string }> = {
  claude_gpt: { en: 'Claude / GPT Pool', zh: 'Claude / GPT 池' },
  gemini_pro: { en: 'Gemini Pro Pool', zh: 'Gemini Pro 池' },
  gemini_flash: { en: 'Gemini Flash Pool', zh: 'Gemini Flash 池' },
  antigravity_other: { en: 'Antigravity Other', zh: 'Antigravity 其他' },
  session_weekly: { en: 'Session & Weekly', zh: '5h / 周限额池' },
  codex_main: { en: 'Codex Primary', zh: 'Codex 主池' },
  spark: { en: 'Codex Spark', zh: 'Codex Spark 池' },
};

export function formatQuotaPoolLabel(poolId: string): string {
  const entry = QUOTA_POOL_LABELS[poolId];
  if (!entry) return poolId;
  return i18n.locale === 'zh-CN' ? entry.zh : entry.en;
}

const EFFORT_LABELS: Record<string, { en: string; zh: string }> = {
  xhigh: { en: 'xhigh', zh: '超高 (xhigh)' },
  high: { en: 'high', zh: '高 (high)' },
  medium: { en: 'medium', zh: '中 (medium)' },
  low: { en: 'low', zh: '低 (low)' },
  thinking: { en: 'thinking', zh: '思考 (thinking)' },
  fast: { en: 'fast', zh: '极速 (fast)' },
  standard: { en: 'standard', zh: '标准 (standard)' },
};

export function formatReasoningEffortLabel(effort: string): string {
  const entry = EFFORT_LABELS[effort];
  if (!entry) return effort || 'standard';
  return i18n.locale === 'zh-CN' ? entry.zh : entry.en;
}

export function translateLowConfidenceReason(reason: string): string {
  switch (reason) {
    case 'delta_under_20pct':
      return t('desk.capacity.reason.delta_under_20pct');
    case 'single_quantization_step':
      return t('desk.capacity.reason.single_quantization_step');
    case 'unattributed_gap':
      return t('desk.capacity.reason.unattributed_gap');
    case 'no_local_usage':
      return t('desk.capacity.reason.no_local_usage');
    case 'ambiguous_quota_scope':
      return t('desk.capacity.reason.ambiguous_quota_scope');
    case 'coarse_daily_log':
      return t('desk.capacity.reason.coarse_daily_log');
    case 'inferred_time_span':
      return t('desk.capacity.reason.inferred_time_span');
    case 'missing_reset_anchor':
      return t('desk.capacity.reason.missing_reset_anchor');
    default:
      return reason;
  }
}

export function formatTimestampRange(startMs: number, endMs: number): string {
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs)) return '—';
  const locale = i18n.locale === 'zh-CN' ? 'zh-CN' : 'en-US';
  const start = new Date(startMs);
  const end = new Date(endMs);
  const sameDay =
    start.getFullYear() === end.getFullYear() &&
    start.getMonth() === end.getMonth() &&
    start.getDate() === end.getDate();
  const dateTimeFmt = new Intl.DateTimeFormat(locale, {
    month: 'short',
    day: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
    hour12: false,
  });
  if (sameDay) {
    const endTimeFmt = new Intl.DateTimeFormat(locale, {
      hour: '2-digit',
      minute: '2-digit',
      hour12: false,
    });
    return `${dateTimeFmt.format(start)} → ${endTimeFmt.format(end)}`;
  }
  return `${dateTimeFmt.format(start)} → ${dateTimeFmt.format(end)}`;
}

export function formatShortDateSpan(
  earliestMs: number | null,
  latestMs: number | null,
): string | null {
  if (earliestMs === null || latestMs === null) return null;
  const locale = i18n.locale === 'zh-CN' ? 'zh-CN' : 'en-US';
  const fmt = new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  });
  return `${fmt.format(new Date(earliestMs))} – ${fmt.format(new Date(latestMs))}`;
}

export function isoDateOffset(daysAgo: number): string {
  const d = new Date(Date.now() - daysAgo * 86_400_000);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  return `${yyyy}-${mm}-${dd}`;
}

export function formatLastUpdatedLabel(value: string | undefined, now: number): string {
  if (!value) return t('dashboard.lastUpdateUnavailable');
  const parsed = Date.parse(value);
  if (!Number.isFinite(parsed)) return t('dashboard.lastUpdateUnavailable');
  const diffMinutes = Math.max(0, Math.floor((now - parsed) / 60_000));
  if (diffMinutes < 1) return t('dashboard.lastUpdatedMoments');
  if (diffMinutes < 60) return t('dashboard.lastUpdatedMinutes', { minutes: diffMinutes });
  const hours = Math.floor(diffMinutes / 60);
  const minutes = diffMinutes % 60;
  return minutes > 0
    ? t('dashboard.lastUpdatedHoursMinutes', { hours, minutes })
    : t('dashboard.lastUpdatedHours', { hours });
}

export function triggerExportDownload(payload: AnalyticsExportPayload): void {
  if (typeof URL === 'undefined' || typeof URL.createObjectURL !== 'function') {
    return;
  }
  const blob = new Blob([payload.content], { type: payload.mimeType });
  const objectUrl = URL.createObjectURL(blob);
  const anchor = document.createElement('a');
  anchor.href = objectUrl;
  anchor.download = payload.filename;
  anchor.rel = 'noopener';
  anchor.style.display = 'none';
  document.body.appendChild(anchor);
  const isJsdom = typeof navigator !== 'undefined' && /jsdom/i.test(navigator.userAgent ?? '');
  if (isJsdom) {
    anchor.addEventListener('click', (event) => event.preventDefault(), { once: true });
  }
  anchor.click();
  anchor.remove();
  setTimeout(() => {
    URL.revokeObjectURL?.(objectUrl);
  }, 0);
}

export interface StackedBarColumn {
  index: number;
  point: TokenTrendPoint;
  x: number;
  barWidth: number;
  segments: Array<{
    key: 'uncached' | 'write' | 'read' | 'output';
    y: number;
    height: number;
    value: number;
  }>;
  costRect: {
    y: number;
    height: number;
  };
}

export interface TokenChartGeometry {
  columns: StackedBarColumn[];
  maxTokens: number;
  maxCostUsd: number;
  plotLeft: number;
  plotRight: number;
  plotTop: number;
  plotBottom: number;
  plotWidth: number;
  plotHeight: number;
  xTicks: Array<{ x: number; label: string }>;
}

export function buildTokenChartGeometry(
  series: TokenTrendPoint[],
  svgWidth = 760,
  svgHeight = 220,
): TokenChartGeometry {
  const plotLeft = 56;
  const plotRight = svgWidth - 16;
  const plotTop = 16;
  const plotBottom = svgHeight - 28;
  const plotWidth = plotRight - plotLeft;
  const plotHeight = plotBottom - plotTop;

  const maxTokens = Math.max(
    1,
    ...series.map(
      (p) => p.uncachedInputTokens + p.cacheWriteTokens + p.cacheReadTokens + p.outputTokens,
    ),
  );
  const maxCostUsd = Math.max(0.01, ...series.map((p) => p.estimatedCostUsd));

  if (series.length === 0) {
    return {
      columns: [],
      maxTokens,
      maxCostUsd,
      plotLeft,
      plotRight,
      plotTop,
      plotBottom,
      plotWidth,
      plotHeight,
      xTicks: [],
    };
  }

  const slotWidth = plotWidth / series.length;
  const barWidth = Math.max(3, Math.min(28, slotWidth * 0.72));

  const columns: StackedBarColumn[] = series.map((point, index) => {
    const centerX = plotLeft + slotWidth * (index + 0.5);
    const x = centerX - barWidth / 2;
    const rawParts: Array<{ key: 'uncached' | 'write' | 'read' | 'output'; value: number }> = [
      { key: 'uncached', value: Math.max(0, point.uncachedInputTokens) },
      { key: 'write', value: Math.max(0, point.cacheWriteTokens) },
      { key: 'read', value: Math.max(0, point.cacheReadTokens) },
      { key: 'output', value: Math.max(0, point.outputTokens) },
    ];
    let cursorY = plotBottom;
    const segments: StackedBarColumn['segments'] = [];
    for (const part of rawParts) {
      if (part.value <= 0) continue;
      const height = Math.max(1.5, (part.value / maxTokens) * plotHeight);
      const y = Math.max(plotTop, cursorY - height);
      const clampedHeight = Math.max(0, cursorY - y);
      if (clampedHeight > 0) {
        segments.push({ key: part.key, y, height: clampedHeight, value: part.value });
      }
      cursorY = y;
    }

    const costHeight =
      point.estimatedCostUsd > 0
        ? Math.max(2, (point.estimatedCostUsd / maxCostUsd) * plotHeight)
        : 0;

    return {
      index,
      point,
      x,
      barWidth,
      segments,
      costRect: {
        y: plotBottom - costHeight,
        height: costHeight,
      },
    };
  });

  const tickCount = Math.min(6, series.length);
  const xTicks: Array<{ x: number; label: string }> = [];
  if (tickCount === 1) {
    xTicks.push({ x: plotLeft + plotWidth / 2, label: series[0].label });
  } else {
    for (let i = 0; i < tickCount; i += 1) {
      const idx = Math.round((i * (series.length - 1)) / (tickCount - 1));
      const x = plotLeft + slotWidth * (idx + 0.5);
      xTicks.push({ x, label: series[idx].label });
    }
  }

  return {
    columns,
    maxTokens,
    maxCostUsd,
    plotLeft,
    plotRight,
    plotTop,
    plotBottom,
    plotWidth,
    plotHeight,
    xTicks,
  };
}

export interface CapacityChartPoint {
  index: number;
  sample: CapacityEstimateSample;
  x: number;
  yImplied: number;
  yLower: number;
  yUpper: number;
  upperCapped: boolean;
  label: string;
}

export interface CapacityChartGeometry {
  points: CapacityChartPoint[];
  polyline: string;
  bandPolygon: string | null;
  maxUsd: number;
  plotLeft: number;
  plotRight: number;
  plotTop: number;
  plotBottom: number;
  plotHeight: number;
}

export function buildCapacityChartGeometry(
  rawSeries: CapacityEstimateSample[],
  svgWidth = 760,
  svgHeight = 220,
): CapacityChartGeometry {
  const highConfSeries = rawSeries.filter((item) => item.confidence === 'high');
  const plotLeft = 58;
  const plotRight = svgWidth - 20;
  const plotTop = 18;
  const plotBottom = svgHeight - 30;
  const plotWidth = plotRight - plotLeft;
  const plotHeight = plotBottom - plotTop;

  if (highConfSeries.length === 0) {
    return {
      points: [],
      polyline: '',
      bandPolygon: null,
      maxUsd: 100,
      plotLeft,
      plotRight,
      plotTop,
      plotBottom,
      plotHeight,
    };
  }

  const rawMax = Math.max(
    1,
    ...highConfSeries.map((s) =>
      Math.max(s.impliedCap100Usd, s.upperBoundCap100Usd ?? s.impliedCap100Usd * 1.2),
    ),
  );
  const maxUsd = rawMax * 1.12;
  const toY = (usd: number) =>
    plotBottom - (Math.min(maxUsd, Math.max(0, usd)) / maxUsd) * plotHeight;

  const locale = i18n.locale === 'zh-CN' ? 'zh-CN' : 'en-US';
  const dateFmt = new Intl.DateTimeFormat(locale, { month: 'short', day: 'numeric' });

  const points: CapacityChartPoint[] = highConfSeries.map((sample, index) => {
    const x =
      highConfSeries.length === 1
        ? plotLeft + plotWidth / 2
        : plotLeft + (index / (highConfSeries.length - 1)) * plotWidth;
    const upperUsd = sample.upperBoundCap100Usd ?? maxUsd;
    return {
      index,
      sample,
      x,
      yImplied: toY(sample.impliedCap100Usd),
      yLower: toY(sample.lowerBoundCap100Usd),
      yUpper: toY(upperUsd),
      upperCapped: sample.upperBoundCap100Usd === null,
      label: dateFmt.format(new Date(sample.windowEndMs)),
    };
  });

  const polyline = points.map((p) => `${p.x.toFixed(1)},${p.yImplied.toFixed(1)}`).join(' ');
  let bandPolygon: string | null = null;
  if (points.length >= 2) {
    const upperEdge = points.map((p) => `${p.x.toFixed(1)},${p.yUpper.toFixed(1)}`);
    const lowerEdge = [...points].reverse().map((p) => `${p.x.toFixed(1)},${p.yLower.toFixed(1)}`);
    bandPolygon = [...upperEdge, ...lowerEdge].join(' ');
  }

  return {
    points,
    polyline,
    bandPolygon,
    maxUsd,
    plotLeft,
    plotRight,
    plotTop,
    plotBottom,
    plotHeight,
  };
}
