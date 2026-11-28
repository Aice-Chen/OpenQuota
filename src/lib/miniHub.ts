import { t, translateMetricLabel } from './i18n.svelte';
import type { ProviderCatalogIndex } from './metrics';
import {
  buildFamilyAccountCapsules,
  familyAccountLayouts,
  familyPrimaryProviders,
  mergeAccountSnapshotWithFamilyUsage,
  providerFamily,
  selectDisplayedAccountId,
  type AccountCapsuleInfo,
} from './multiAccount';
import { isFreshSessionWindow, quotaBarSeverity, type QuotaBarSeverity } from './pacing';
import type {
  AppSettings,
  ProviderLayout,
  ProviderSnapshot,
  QuotaWindow,
  UsageHistory,
  UsageViewState,
} from './types';

export const MINIHUB_ARC_SWEEP_LENGTH = 68.98;
export const MINIHUB_ARC_GAP_CAPACITY = 96;
export const MINIHUB_INITIAL_HOVER_DWELL_MS = 300;
export const MINIHUB_WARM_SWITCH_DWELL_MS = 100;
export const MINIHUB_DIAL_LEAVE_GRACE_MS = 130;

const emptyUsage: UsageHistory = {
  today: null,
  yesterday: null,
  last30Days: null,
  daily: [],
  unknownModels: [],
};

function emptySnapshot(providerId: string): ProviderSnapshot {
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

const DARK_BRAND_RING_COLORS: Record<string, string> = {
  claude: '#e48267',
  codex: '#19c39a',
  antigravity: '#5c9dff',
  cursor: '#2997ff',
  copilot: '#8b5cf6',
  devin: '#22d3ee',
  grok: '#a1a1aa',
  kimi: '#3b82f6',
  minimax: '#ec4899',
  opencode: '#34d399',
  openrouter: '#818cf8',
  zai: '#60a5fa',
};

const LIGHT_BRAND_RING_COLORS: Record<string, string> = {
  claude: '#d96c4e',
  codex: '#10a37f',
  antigravity: '#3b82f6',
  cursor: '#1689ef',
  copilot: '#7c3aed',
  devin: '#0891b2',
  grok: '#52525b',
  kimi: '#1783ff',
  minimax: '#e2167e',
  opencode: '#059669',
  openrouter: '#4f46e5',
  zai: '#2563eb',
};

const SHORT_QUOTA_LABELS: Record<string, string> = {
  session: '5h',
  '5-hour': '5h',
  '5h': '5h',
  weekly: 'Week',
  week: 'Week',
  'this week': 'Week',
  monthly: 'Month',
  month: 'Month',
  'this month': 'Month',
  daily: 'Day',
  day: 'Day',
  'claude weekly': 'Claude·W',
  'spark weekly': 'Spark·W',
};

export function miniHubBrandColor(providerId: string, isLight: boolean): string {
  const family = providerFamily(providerId);
  const table = isLight ? LIGHT_BRAND_RING_COLORS : DARK_BRAND_RING_COLORS;
  return table[family] ?? (isLight ? '#1689ef' : '#2997ff');
}

export function miniHubShortQuotaLabel(label: string, providerId?: string): string {
  const trimmed = label.trim();
  const normalized = trimmed.toLowerCase();
  const direct = SHORT_QUOTA_LABELS[normalized];
  if (direct) {
    return direct;
  }
  if (providerId) {
    const family = providerFamily(providerId).toLowerCase();
    const sepMatch = /^([^·]+?)\s*·\s*(.+)$/.exec(trimmed);
    if (sepMatch && sepMatch[1].trim().toLowerCase() === family) {
      const rest = sepMatch[2].trim();
      return SHORT_QUOTA_LABELS[rest.toLowerCase()] ?? translateMetricLabel(rest);
    }
  }
  return translateMetricLabel(trimmed);
}

export function formatMiniHubCompactDuration(remainingSeconds: number): string {
  const clamped = Math.max(0, Math.floor(remainingSeconds));
  const totalMinutes = Math.max(1, Math.floor(clamped / 60));
  if (totalMinutes < 60) {
    return `${totalMinutes}m`;
  }
  const totalHours = Math.floor(totalMinutes / 60);
  const minutes = totalMinutes % 60;
  if (totalHours < 24) {
    return minutes > 0 ? `${totalHours}h ${minutes}m` : `${totalHours}h`;
  }
  const days = Math.floor(totalHours / 24);
  const hours = totalHours % 24;
  return days < 7 && hours > 0 ? `${days}d ${hours}h` : `${days}d`;
}

export function formatMiniHubResetToken(
  quota: QuotaWindow,
  isSessionWindow: boolean,
  now: number,
): string {
  if (isFreshSessionWindow(quota, now, isSessionWindow)) {
    return '—';
  }
  if (!quota.resetsAt) {
    return '';
  }
  const target = Date.parse(quota.resetsAt);
  if (!Number.isFinite(target)) {
    return '';
  }
  const diffSeconds = Math.max(0, Math.floor((target - now) / 1000));
  if (diffSeconds < 60) {
    return '<1m';
  }
  return formatMiniHubCompactDuration(diffSeconds);
}

export interface SelectedMiniHubQuota {
  quota: QuotaWindow;
  isSessionWindow: boolean;
  shortLabel: string;
}

export function selectMiniHubQuotas(
  provider: ProviderLayout,
  snapshot: ProviderSnapshot,
  catalog: ProviderCatalogIndex,
): SelectedMiniHubQuota[] {
  if (snapshot.quotas.length === 0) {
    return [];
  }
  const byId = new Map(snapshot.quotas.map((q) => [q.id, q]));
  const enabledMetrics = provider.metrics.filter((m) => m.enabled);
  const primaryLayouts = [
    ...enabledMetrics.filter((m) => m.pinned),
    ...enabledMetrics.filter((m) => !m.pinned && m.section === 'alwaysVisible'),
  ];

  const collectFrom = (layouts: typeof enabledMetrics): SelectedMiniHubQuota[] => {
    const result: SelectedMiniHubQuota[] = [];
    const seenSourceIds = new Set<string>();
    for (const layout of layouts) {
      if (result.length >= 2) break;
      const def = catalog.metric(layout.id);
      if (!def) continue;
      if (def.source.kind === 'quota' || def.source.kind === 'quotaOrValue') {
        if (seenSourceIds.has(def.source.sourceId)) continue;
        const matched = byId.get(def.source.sourceId);
        if (matched) {
          seenSourceIds.add(def.source.sourceId);
          result.push({
            quota: matched,
            isSessionWindow: def.source.sessionWindow,
            shortLabel: miniHubShortQuotaLabel(matched.label, provider.id),
          });
        }
      }
    }
    return result;
  };

  const primaryMatched = collectFrom(primaryLayouts);
  if (primaryMatched.length > 0) {
    return primaryMatched;
  }

  const fallbackMatched = collectFrom(
    enabledMetrics.filter((m) => !m.pinned && m.section !== 'alwaysVisible'),
  );
  if (fallbackMatched.length > 0) {
    return fallbackMatched;
  }

  return snapshot.quotas.slice(0, 2).map((q) => ({
    quota: q,
    isSessionWindow: false,
    shortLabel: miniHubShortQuotaLabel(q.label, provider.id),
  }));
}

export interface MiniHubQuotaRow {
  id: string;
  shortLabel: string;
  remainingPercent: number;
  periodSeconds: number;
  severity: QuotaBarSeverity;
  barColor: string;
  resetToken: string;
  locked: boolean;
}

export interface MiniHubDialItem {
  id: string;
  ariaName: string;
  selectedAccountId: string;
  capsules: AccountCapsuleInfo[];
  activeAccountLabel: string | null;
  remainingPercent: number | null;
  dialNumber: string;
  severity: QuotaBarSeverity;
  ringColor: string;
  arcFillDashArray: string;
  rows: MiniHubQuotaRow[];
  fallbackText: string | null;
  refreshing: boolean;
}

function colorForSeverity(severity: QuotaBarSeverity, brandColor: string): string {
  if (severity === 'critical') return 'var(--mh-red)';
  if (severity === 'warning') return 'var(--mh-amber)';
  return brandColor;
}

function remainingPercentOf(quota: QuotaWindow): number {
  const used = Math.min(100, Math.max(0, quota.usedPercent));
  return Math.round(Math.max(0, 100 - used));
}

export function buildMiniHubItems(
  settings: AppSettings,
  viewState: UsageViewState,
  catalog: ProviderCatalogIndex,
  manualAccountIds: Record<string, string>,
  now: number,
  isLight: boolean,
): MiniHubDialItem[] {
  const families = familyPrimaryProviders(settings, catalog, true);

  return families.map((provider) => {
    const ariaName = catalog.displayName(provider.id, settings.providerNames);
    const brandColor = miniHubBrandColor(provider.id, isLight);
    const familyAccounts = familyAccountLayouts(settings, catalog, provider.id, true);
    const capsules = buildFamilyAccountCapsules(
      familyAccounts,
      provider,
      ariaName,
      settings,
      viewState,
      catalog,
    );
    const selectedAccountId =
      selectDisplayedAccountId(capsules, settings.accountDisplay, manualAccountIds[provider.id]) ??
      provider.id;
    const state = viewState.providers[selectedAccountId];
    const canonicalSnapshot = viewState.providers[provider.id]?.snapshot;
    const rawSnapshot = state?.snapshot ?? emptySnapshot(selectedAccountId);
    const snapshot =
      selectedAccountId !== provider.id
        ? mergeAccountSnapshotWithFamilyUsage(rawSnapshot, canonicalSnapshot)
        : rawSnapshot;
    const refreshing = capsules.some((c) => c.refreshing) || Boolean(state?.refreshing);
    const activeCapsule = capsules.find((c) => c.id === selectedAccountId);
    const activeAccountLabel = capsules.length > 1 ? (activeCapsule?.label ?? null) : null;

    const selectedQuotas = selectMiniHubQuotas(provider, snapshot, catalog);
    if (selectedQuotas.length === 0) {
      const hasError = Boolean(state?.error && !state?.snapshot);
      const severity: QuotaBarSeverity = hasError ? 'warning' : 'normal';
      return {
        id: provider.id,
        ariaName,
        selectedAccountId,
        capsules,
        activeAccountLabel,
        remainingPercent: null,
        dialNumber: refreshing && !state?.snapshot ? '…' : hasError ? '!' : '—',
        severity,
        ringColor: hasError ? 'var(--mh-amber)' : brandColor,
        arcFillDashArray: `0 ${MINIHUB_ARC_GAP_CAPACITY}`,
        rows: [],
        fallbackText:
          refreshing && !state?.snapshot
            ? t('dashboard.refreshing')
            : hasError
              ? t('minihub.error')
              : t('common.noData'),
        refreshing,
      };
    }

    const baseRows = selectedQuotas.map((entry) => {
      const remainingPercent = remainingPercentOf(entry.quota);
      const severity = quotaBarSeverity(entry.quota);
      return {
        id: entry.quota.id,
        shortLabel: entry.shortLabel,
        remainingPercent,
        periodSeconds: entry.quota.periodSeconds,
        severity,
        resetToken: formatMiniHubResetToken(entry.quota, entry.isSessionWindow, now),
      };
    });

    const rows: MiniHubQuotaRow[] = baseRows.map((current, index) => {
      const lockedByLongerCap = baseRows.some(
        (other, otherIdx) =>
          otherIdx !== index &&
          other.remainingPercent === 0 &&
          other.periodSeconds > current.periodSeconds,
      );
      return {
        ...current,
        locked: lockedByLongerCap,
        barColor: lockedByLongerCap
          ? 'var(--mh-muted)'
          : colorForSeverity(current.severity, brandColor),
      };
    });

    // Scheme 1 dial takeover rule:
    // 1. If any primary window hit 0%, effective usable quota is 0 (critical).
    // 2. If secondary/longer window is in warning/critical (<= 25%) and lower than primary, dial takes over.
    // 3. Otherwise dial tracks primary short window (rows[0]).
    let activeDialRow = rows[0];
    if (rows.length >= 2) {
      const exhaustedRow = rows.find((r) => r.remainingPercent === 0);
      if (exhaustedRow) {
        activeDialRow = exhaustedRow;
      } else if (
        rows[1].remainingPercent <= 25 &&
        rows[1].remainingPercent < rows[0].remainingPercent
      ) {
        activeDialRow = rows[1];
      }
    }

    const remainingPercent = activeDialRow.remainingPercent;
    const severity = activeDialRow.severity;
    const ringColor = colorForSeverity(severity, brandColor);
    const fillLength = ((MINIHUB_ARC_SWEEP_LENGTH * remainingPercent) / 100).toFixed(2);

    return {
      id: provider.id,
      ariaName,
      selectedAccountId,
      capsules,
      activeAccountLabel,
      remainingPercent,
      dialNumber: String(remainingPercent),
      severity,
      ringColor,
      arcFillDashArray: `${fillLength} ${MINIHUB_ARC_GAP_CAPACITY}`,
      rows,
      fallbackText: null,
      refreshing,
    };
  });
}

export function computeRailScrollTarget(params: {
  railClientLeft: number;
  railClientWidth: number;
  currentScrollLeft: number;
  unitClientLeft: number;
  finalUnitWidth: number;
  renderedUnitWidth?: number;
  pointerClientX?: number | null;
}): number {
  const {
    railClientLeft,
    railClientWidth,
    currentScrollLeft,
    unitClientLeft,
    finalUnitWidth,
    renderedUnitWidth,
    pointerClientX,
  } = params;
  if (railClientWidth <= 0) {
    return Math.max(0, Math.round(currentScrollLeft));
  }
  const unitStartInRail = unitClientLeft - railClientLeft + currentScrollLeft;
  const unitEndInRail = unitStartInRail + finalUnitWidth;
  let desired = currentScrollLeft;
  if (unitStartInRail < currentScrollLeft) {
    desired = unitStartInRail;
  } else if (unitEndInRail > currentScrollLeft + railClientWidth) {
    desired = Math.min(unitStartInRail, unitEndInRail - railClientWidth);
  }

  // Never auto-scroll far enough to push the currently rendered active unit out from under a stationary pointer.
  if (pointerClientX != null && Number.isFinite(pointerClientX)) {
    const pointerInRail = pointerClientX - railClientLeft;
    if (pointerInRail >= 0 && pointerInRail <= railClientWidth) {
      const liveWidth = Math.max(46, renderedUnitWidth ?? finalUnitWidth);
      const minKeepUnderPointer = unitStartInRail - pointerInRail;
      const maxKeepUnderPointer = unitStartInRail + liveWidth - pointerInRail;
      desired = Math.min(Math.max(desired, minKeepUnderPointer), maxKeepUnderPointer);
    }
  }

  return Math.max(0, Math.round(desired));
}
