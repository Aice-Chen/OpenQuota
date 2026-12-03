import type { ProviderCatalogIndex } from './metrics';
import type {
  AccountDisplayStrategy,
  AppSettings,
  ProviderLayout,
  ProviderSnapshot,
  ProviderViewState,
  UsageHistory,
  UsagePeriod,
  UsageViewState,
} from './types';

export function providerFamily(providerId: string): string {
  const at = providerId.indexOf('@');
  return at > 0 ? providerId.slice(0, at) : providerId;
}

export function isAccountProviderId(providerId: string): boolean {
  return /^[^@]+@[0-9a-f]{8}$/i.test(providerId);
}

export function familyAccountLayouts(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  familyOrId: string,
  onlyEnabled = false,
): ProviderLayout[] {
  const family = providerFamily(familyOrId);
  return settings.providers.filter(
    (item) =>
      providerFamily(item.id) === family &&
      Boolean(catalog.provider(item.id)) &&
      (!onlyEnabled || item.enabled),
  );
}

export function familyPrimaryProviders(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  onlyEnabled: boolean,
): ProviderLayout[] {
  const groups = new Map<string, ProviderLayout[]>();
  for (const item of settings.providers) {
    if (!catalog.provider(item.id)) continue;
    if (onlyEnabled && !item.enabled) continue;
    const family = providerFamily(item.id);
    const list = groups.get(family);
    if (list) list.push(item);
    else groups.set(family, [item]);
  }
  const result: ProviderLayout[] = [];
  for (const [family, group] of groups) {
    result.push(
      group.find((item) => item.id === family && item.enabled) ??
        group.find((item) => item.enabled) ??
        group.find((item) => item.id === family) ??
        group[0],
    );
  }
  return result;
}

export function hasUsageData(usage: UsageHistory | null | undefined): boolean {
  if (!usage) return false;
  return Boolean(usage.today || usage.yesterday || usage.last30Days || usage.daily.length > 0);
}

function mergePeriods(periods: UsagePeriod[]): UsagePeriod | null {
  if (periods.length === 0) return null;
  if (periods.length === 1) return periods[0];
  let tokens = 0;
  let totalCost = 0;
  let anyCost = false;
  let costEstimated = false;
  let estimateComplete = true;
  const unknownSet = new Set<string>();
  for (const p of periods) {
    tokens += p.tokens;
    if (p.estimatedCostUsd !== null) {
      totalCost += p.estimatedCostUsd;
      anyCost = true;
    }
    costEstimated ||= p.costEstimated;
    estimateComplete &&= p.estimateComplete;
    for (const m of p.unknownModels ?? []) unknownSet.add(m);
  }
  return {
    tokens,
    estimatedCostUsd: anyCost ? totalCost : null,
    costEstimated,
    estimateComplete,
    modelBreakdown: periods[0].modelBreakdown ?? null,
    unknownModels: [...unknownSet],
  };
}

export function combineFamilyUsage(
  familyAccounts: ProviderLayout[],
  viewState: UsageViewState,
  emptyUsage: UsageHistory,
): UsageHistory {
  const histories = familyAccounts
    .map((acc) => viewState.providers[acc.id]?.snapshot?.usage)
    .filter((u): u is UsageHistory => Boolean(u) && hasUsageData(u));
  if (histories.length === 0) return emptyUsage;
  if (histories.length === 1) return histories[0];

  const today = mergePeriods(
    histories.map((h) => h.today).filter((p): p is UsagePeriod => Boolean(p)),
  );
  const yesterday = mergePeriods(
    histories.map((h) => h.yesterday).filter((p): p is UsagePeriod => Boolean(p)),
  );
  const last30Days = mergePeriods(
    histories.map((h) => h.last30Days).filter((p): p is UsagePeriod => Boolean(p)),
  );
  const unknownSet = new Set<string>();
  for (const h of histories) {
    for (const m of h.unknownModels) unknownSet.add(m);
  }
  return {
    today,
    yesterday,
    last30Days,
    daily: histories[0].daily,
    unknownModels: [...unknownSet],
  };
}

/**
 * Builds one consolidated `{ id, usage }` entry per enabled provider family for
 * cross-provider spend aggregation (Tray Today Summary, Desktop Overview KPIs).
 *
 * Rules:
 * 1. Only enabled accounts (`onlyEnabled = true`) can contribute usage.
 * 2. Accounts whose catalog definition declares `localUsageSourceNote !== null` own an
 *    explicit usage source (e.g. primary family slot, isolated Cage profile, saved CLI dir).
 * 3. Secondary account slots with `localUsageSourceNote === null` share the family's host
 *    log and do NOT get summed on top of an enabled explicit-source account; at most one
 *    enabled shared-replica slot is used as a fallback when no explicit-source account in
 *    that family is enabled with usage data.
 */
export function buildEnabledFamilySpendProviders(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  viewState: UsageViewState,
  emptyUsage: UsageHistory,
): Array<{ id: string; usage: UsageHistory }> {
  const enabledFamilies = familyPrimaryProviders(settings, catalog, true);
  return enabledFamilies.map((primary) => {
    const familyId = providerFamily(primary.id);
    const enabledAccounts = familyAccountLayouts(settings, catalog, familyId, true);
    const seenHistories: UsageHistory[] = [];
    const explicitSourceAccounts: ProviderLayout[] = [];
    let fallbackSharedAccount: ProviderLayout | null = null;

    for (const account of enabledAccounts) {
      const accountUsage = viewState.providers[account.id]?.snapshot?.usage;
      if (!accountUsage || !hasUsageData(accountUsage)) continue;
      if (seenHistories.includes(accountUsage)) continue;

      const sourceNote = catalog.provider(account.id)?.localUsageSourceNote ?? null;
      if (sourceNote !== null || !isAccountProviderId(account.id)) {
        seenHistories.push(accountUsage);
        explicitSourceAccounts.push(account);
      } else if (!fallbackSharedAccount) {
        fallbackSharedAccount = account;
      }
    }

    const contributingAccounts =
      explicitSourceAccounts.length > 0
        ? explicitSourceAccounts
        : fallbackSharedAccount
          ? [fallbackSharedAccount]
          : [];

    return {
      id: familyId,
      usage: combineFamilyUsage(contributingAccounts, viewState, emptyUsage),
    };
  });
}

export function mergeAccountSnapshotWithFamilyUsage(
  selectedSnapshot: ProviderSnapshot,
  canonicalSnapshot: ProviderSnapshot | null | undefined,
): ProviderSnapshot {
  if (
    hasUsageData(selectedSnapshot.usage) ||
    !canonicalSnapshot ||
    !hasUsageData(canonicalSnapshot.usage)
  ) {
    return selectedSnapshot;
  }
  return {
    ...selectedSnapshot,
    usage: canonicalSnapshot.usage,
  };
}

export function primaryQuotaSourceIds(
  familyLayout: ProviderLayout,
  catalog: ProviderCatalogIndex,
): Set<string> {
  const ids = new Set<string>();
  for (const metric of familyLayout.metrics) {
    if (!metric.enabled || metric.section !== 'alwaysVisible') continue;
    const def = catalog.metric(metric.id);
    if (def?.source.kind === 'quota' || def?.source.kind === 'quotaOrValue') {
      ids.add(def.source.sourceId);
    }
  }
  return ids;
}

export function accountRemainingPercent(
  snapshot: ProviderSnapshot | null | undefined,
  preferredSourceIds?: Set<string>,
): number | null {
  if (!snapshot || snapshot.quotas.length === 0) return null;
  const percentQuotas = snapshot.quotas.filter((q) => q.format === 'percent');
  if (percentQuotas.length === 0) return null;

  const preferred =
    preferredSourceIds && preferredSourceIds.size > 0
      ? percentQuotas.filter((q) => preferredSourceIds.has(q.id))
      : [];
  const pool = preferred.length > 0 ? preferred : percentQuotas;
  const minRemaining = Math.min(
    ...pool.map((q) => Math.max(0, Math.min(100, 100 - q.usedPercent))),
  );
  return Math.round(minRemaining);
}

export interface AccountCapsuleInfo {
  id: string;
  label: string;
  remainingPercent: number | null;
  activeAccount: boolean;
  hasError: boolean;
  refreshing: boolean;
  earliestResetMs: number | null;
}

export function resolveAccountCapsuleLabel(
  accountId: string,
  index: number,
  familyDisplayName: string,
  settings: AppSettings,
  view: ProviderViewState | undefined,
  catalog: ProviderCatalogIndex,
): string {
  const customAccount = settings.accountNames?.[accountId]?.trim();
  if (customAccount) {
    return customAccount;
  }
  if (isAccountProviderId(accountId)) {
    const legacyCustom = settings.providerNames[accountId]?.trim();
    if (legacyCustom && legacyCustom !== familyDisplayName) {
      return legacyCustom;
    }
  }
  const runtimeLabel = view?.accountLabel?.trim();
  if (runtimeLabel) return runtimeLabel;

  const canonicalDefaultName =
    catalog.provider(providerFamily(accountId))?.displayName?.trim() ?? familyDisplayName;
  const defName = catalog.provider(accountId)?.displayName?.trim();
  if (defName && defName !== familyDisplayName && defName !== canonicalDefaultName) {
    const stripped = defName
      .replace(new RegExp(`^${escapeRegExp(canonicalDefaultName)}\\s*[—·-]\\s*`, 'i'), '')
      .replace(new RegExp(`^${escapeRegExp(familyDisplayName)}\\s*[—·-]\\s*`, 'i'), '')
      .trim();
    if (stripped) return stripped;
    return defName;
  }
  return `#${index + 1}`;
}

function escapeRegExp(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function buildFamilyAccountCapsules(
  familyAccounts: ProviderLayout[],
  familyLayout: ProviderLayout,
  familyDisplayName: string,
  settings: AppSettings,
  viewState: UsageViewState,
  catalog: ProviderCatalogIndex,
): AccountCapsuleInfo[] {
  const preferredIds = primaryQuotaSourceIds(familyLayout, catalog);
  return familyAccounts.map((acc, index) => {
    const view = viewState.providers[acc.id];
    const snapshot = view?.snapshot;
    const resetTimes = (snapshot?.quotas ?? [])
      .map((q) => (q.resetsAt ? Date.parse(q.resetsAt) : Number.NaN))
      .filter((ms) => Number.isFinite(ms));
    return {
      id: acc.id,
      label: resolveAccountCapsuleLabel(acc.id, index, familyDisplayName, settings, view, catalog),
      remainingPercent: accountRemainingPercent(snapshot, preferredIds),
      activeAccount: Boolean(view?.activeAccount),
      hasError: Boolean(view?.error),
      refreshing: Boolean(view?.refreshing),
      earliestResetMs: resetTimes.length > 0 ? Math.min(...resetTimes) : null,
    };
  });
}

export function selectDisplayedAccountId(
  capsules: AccountCapsuleInfo[],
  strategy: AccountDisplayStrategy | undefined,
  manualAccountId?: string | null,
): string | null {
  if (capsules.length === 0) return null;
  if (manualAccountId && capsules.some((c) => c.id === manualAccountId)) {
    return manualAccountId;
  }
  const mode = strategy ?? 'first';
  if (mode === 'first') {
    return capsules[0].id;
  }
  if (mode === 'active') {
    return capsules.find((c) => c.activeAccount)?.id ?? capsules[0].id;
  }

  const available = capsules.filter((c) => c.remainingPercent !== null && c.remainingPercent > 0);
  if (available.length > 0) {
    return available.reduce((best, item) =>
      (item.remainingPercent ?? 101) < (best.remainingPercent ?? 101) ? item : best,
    ).id;
  }

  const exhausted = capsules.filter((c) => c.remainingPercent !== null && c.remainingPercent <= 0);
  if (exhausted.length > 0) {
    return exhausted.reduce((best, item) => {
      if (item.earliestResetMs === null) return best;
      if (best.earliestResetMs === null) return item;
      return item.earliestResetMs < best.earliestResetMs ? item : best;
    }).id;
  }

  return capsules[0].id;
}

export function withFamilyEnabled(
  settings: AppSettings,
  family: string,
  enabled: boolean,
): AppSettings {
  return {
    ...settings,
    providers: settings.providers.map((item) =>
      providerFamily(item.id) === family ? { ...item, enabled } : item,
    ),
  };
}

export function reorderProviderFamilies(
  settings: AppSettings,
  catalog: ProviderCatalogIndex,
  draggedId: string,
  targetId: string,
): AppSettings | null {
  const draggedFamily = providerFamily(draggedId);
  const targetFamily = providerFamily(targetId);
  if (draggedFamily === targetFamily) return null;
  const enabledPrimary = familyPrimaryProviders(settings, catalog, true);
  const from = enabledPrimary.findIndex((p) => providerFamily(p.id) === draggedFamily);
  const to = enabledPrimary.findIndex((p) => providerFamily(p.id) === targetFamily);
  if (from < 0 || to < 0) return null;
  const [moved] = enabledPrimary.splice(from, 1);
  enabledPrimary.splice(to, 0, moved);
  const orderedFamilies = enabledPrimary.map((p) => providerFamily(p.id));
  const byFamily = new Map<string, ProviderLayout[]>();
  const remaining: ProviderLayout[] = [];
  for (const item of settings.providers) {
    const fam = providerFamily(item.id);
    if (orderedFamilies.includes(fam) && item.enabled) {
      const list = byFamily.get(fam);
      if (list) list.push(item);
      else byFamily.set(fam, [item]);
    } else {
      remaining.push(item);
    }
  }
  return {
    ...settings,
    providers: [...orderedFamilies.flatMap((fam) => byFamily.get(fam) ?? []), ...remaining],
  };
}

export function resolveAccountDefaultIdentifier(
  accountId: string,
  index: number,
  familyDisplayName: string,
  view: ProviderViewState | undefined,
  catalog: ProviderCatalogIndex,
): string {
  const runtimeEmail = view?.accountEmail?.trim();
  if (runtimeEmail) return runtimeEmail;

  const runtimeLabel = view?.accountLabel?.trim();
  if (runtimeLabel) return runtimeLabel;

  const familyId = providerFamily(accountId);
  const canonicalDefaultName = catalog.provider(familyId)?.displayName?.trim() ?? familyDisplayName;
  const defName = catalog.provider(accountId)?.displayName?.trim();
  if (defName && defName !== familyDisplayName && defName !== canonicalDefaultName) {
    const stripped = defName
      .replace(new RegExp(`^${escapeRegExp(canonicalDefaultName)}\\s*[—·-]\\s*`, 'i'), '')
      .replace(new RegExp(`^${escapeRegExp(familyDisplayName)}\\s*[—·-]\\s*`, 'i'), '')
      .trim();
    if (stripped) return stripped;
    return defName;
  }

  if (catalog.supportsApiKeyConfiguration(familyId)) {
    return 'API Key';
  }
  return index === 0 ? familyDisplayName : `#${index + 1}`;
}

export function reorderFamilyAccounts(
  settings: AppSettings,
  family: string,
  draggedId: string,
  targetId: string,
): AppSettings | null {
  const targetFamily = providerFamily(family);
  if (draggedId === targetId) return null;
  const indices: number[] = [];
  settings.providers.forEach((item, idx) => {
    if (providerFamily(item.id) === targetFamily) indices.push(idx);
  });
  const fromPos = indices.findIndex((idx) => settings.providers[idx].id === draggedId);
  const toPos = indices.findIndex((idx) => settings.providers[idx].id === targetId);
  if (fromPos < 0 || toPos < 0) return null;

  const familyItems = indices.map((idx) => settings.providers[idx]);
  const [moved] = familyItems.splice(fromPos, 1);
  familyItems.splice(toPos, 0, moved);

  const providers = [...settings.providers];
  indices.forEach((providerIdx, orderIdx) => {
    providers[providerIdx] = familyItems[orderIdx];
  });
  return { ...settings, providers };
}

export function moveFamilyAccount(
  settings: AppSettings,
  family: string,
  accountId: string,
  direction: -1 | 1,
): AppSettings {
  const indices: number[] = [];
  settings.providers.forEach((item, idx) => {
    if (providerFamily(item.id) === family) indices.push(idx);
  });
  const pos = indices.findIndex((idx) => settings.providers[idx].id === accountId);
  const nextPos = pos + direction;
  if (pos < 0 || nextPos < 0 || nextPos >= indices.length) return settings;

  const providers = [...settings.providers];
  const fromIdx = indices[pos];
  const toIdx = indices[nextPos];
  const temp = providers[fromIdx];
  providers[fromIdx] = providers[toIdx];
  providers[toIdx] = temp;
  return { ...settings, providers };
}
