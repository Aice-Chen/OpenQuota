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

export function miniHubBrandColor(providerId: string, isLight: boolean): string {
  const family = providerFamily(providerId);
  const table = isLight ? LIGHT_BRAND_RING_COLORS : DARK_BRAND_RING_COLORS;
  return table[family] ?? (isLight ? '#1689ef' : '#2997ff');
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

export function formatMiniHubResetLabel(
  quota: QuotaWindow,
  isSessionWindow: boolean,
  now: number,
): string | null {
  if (isFreshSessionWindow(quota, now, isSessionWindow)) {
    return t('quota.notStarted');
  }
  if (!quota.resetsAt) {
    return null;
  }
  const target = Date.parse(quota.resetsAt);
  if (!Number.isFinite(target)) {
    return null;
  }
  const diffSeconds = Math.max(0, Math.floor((target - now) / 1000));
  if (diffSeconds < 60) {
    return t('minihub.resetsSoon');
  }
  const duration = formatMiniHubCompactDuration(diffSeconds);
  return t('minihub.resetAfter', { duration });
}

export interface SelectedMiniHubQuota {
  quota: QuotaWindow;
  isSessionWindow: boolean;
  shortLabel: string;
}

export function selectPrimaryMiniHubQuota(
  provider: ProviderLayout,
  snapshot: ProviderSnapshot,
  catalog: ProviderCatalogIndex,
): SelectedMiniHubQuota | null {
  if (snapshot.quotas.length === 0) {
    return null;
  }
  const byId = new Map(snapshot.quotas.map((q) => [q.id, q]));
  const enabledMetrics = provider.metrics.filter((m) => m.enabled);
  const orderedCandidates = [
    ...enabledMetrics.filter((m) => m.pinned),
    ...enabledMetrics.filter((m) => !m.pinned && m.section === 'alwaysVisible'),
    ...enabledMetrics.filter((m) => !m.pinned && m.section !== 'alwaysVisible'),
  ];

  for (const layout of orderedCandidates) {
    const def = catalog.metric(layout.id);
    if (!def) continue;
    if (def.source.kind === 'quota' || def.source.kind === 'quotaOrValue') {
      const matched = byId.get(def.source.sourceId);
      if (matched) {
        return {
          quota: matched,
          isSessionWindow: def.source.sessionWindow,
          shortLabel: translateMetricLabel(matched.label),
        };
      }
    }
  }

  const fallback = snapshot.quotas[0];
  return {
    quota: fallback,
    isSessionWindow: false,
    shortLabel: translateMetricLabel(fallback.label),
  };
}

export interface MiniHubDialItem {
  id: string;
  displayName: string;
  selectedAccountId: string;
  capsules: AccountCapsuleInfo[];
  activeAccountLabel: string | null;
  remainingPercent: number | null;
  dialNumber: string;
  severity: QuotaBarSeverity;
  ringColor: string;
  arcFillDashArray: string;
  sublineText: string;
  refreshing: boolean;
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
    const displayName = catalog.displayName(provider.id, settings.providerNames);
    const familyAccounts = familyAccountLayouts(settings, catalog, provider.id, true);
    const capsules = buildFamilyAccountCapsules(
      familyAccounts,
      provider,
      displayName,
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

    const primary = selectPrimaryMiniHubQuota(provider, snapshot, catalog);
    if (!primary) {
      const hasError = Boolean(state?.error && !state?.snapshot);
      const severity: QuotaBarSeverity = hasError ? 'warning' : 'normal';
      return {
        id: provider.id,
        displayName,
        selectedAccountId,
        capsules,
        activeAccountLabel,
        remainingPercent: null,
        dialNumber: refreshing && !state?.snapshot ? '…' : hasError ? '!' : '—',
        severity,
        ringColor: hasError ? 'var(--mh-amber)' : miniHubBrandColor(provider.id, isLight),
        arcFillDashArray: `0 ${MINIHUB_ARC_GAP_CAPACITY}`,
        sublineText:
          refreshing && !state?.snapshot
            ? t('dashboard.refreshing')
            : hasError
              ? t('minihub.error')
              : t('common.noData'),
        refreshing,
      };
    }

    const used = Math.min(100, Math.max(0, primary.quota.usedPercent));
    const remainingPercent = Math.round(Math.max(0, 100 - used));
    const severity = quotaBarSeverity(primary.quota);
    const ringColor =
      severity === 'critical'
        ? 'var(--mh-red)'
        : severity === 'warning'
          ? 'var(--mh-amber)'
          : miniHubBrandColor(provider.id, isLight);
    const fillLength = ((MINIHUB_ARC_SWEEP_LENGTH * remainingPercent) / 100).toFixed(2);
    const resetLabel = formatMiniHubResetLabel(primary.quota, primary.isSessionWindow, now);
    const sublineText = resetLabel ? `${primary.shortLabel} · ${resetLabel}` : primary.shortLabel;

    return {
      id: provider.id,
      displayName,
      selectedAccountId,
      capsules,
      activeAccountLabel,
      remainingPercent,
      dialNumber: String(remainingPercent),
      severity,
      ringColor,
      arcFillDashArray: `${fillLength} ${MINIHUB_ARC_GAP_CAPACITY}`,
      sublineText,
      refreshing,
    };
  });
}
