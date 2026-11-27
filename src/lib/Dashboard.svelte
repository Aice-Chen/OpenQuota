<script lang="ts">
  import { onDestroy, tick } from 'svelte';
  import { flip } from 'svelte/animate';
  import { scale, slide } from 'svelte/transition';
  import { reorderFlip, slideMotion, springMotion } from './motion';
  import {
    buildFamilyAccountCapsules,
    combineFamilyUsage,
    familyAccountLayouts,
    familyPrimaryProviders,
    mergeAccountSnapshotWithFamilyUsage,
    providerFamily,
    reorderProviderFamilies,
    selectDisplayedAccountId,
    withFamilyEnabled,
  } from './multiAccount';
  import { pointerReorder } from './pointerReorder';
  import ProviderIcon from './ProviderIcon.svelte';
  import ProviderLinks from './ProviderLinks.svelte';
  import ProviderNoticeRow from './ProviderNoticeRow.svelte';
  import Icon from './Icon.svelte';
  import {
    t,
    translateBackendText,
    translateMetricLabel,
    translateUpdateFailure,
  } from './i18n.svelte';
  import MetricRenderer from './MetricRenderer.svelte';
  import QuotaMetric from './QuotaMetric.svelte';
  import TotalSpend from './TotalSpend.svelte';
  import type { SpendProjection } from './totalSpend';
  import type { ProviderCatalogIndex } from './metrics';
  import { canRenameProvider } from './providerNames';
  import type {
    AppSettings,
    MetricLayout,
    ProviderLayout,
    ProviderSnapshot,
    UpdateProgress,
    UpdateFailure,
    UsageHistory,
    UsageViewState,
    UpdateStatus,
  } from './types';

  interface Props {
    viewState: UsageViewState;
    settings: AppSettings;
    now: number;
    catalog: ProviderCatalogIndex;
    renamableProviderIds: string[];
    onSettingsChange: (settings: AppSettings) => void;
    onCustomizationChange: (settings: AppSettings) => void;
    onReorderStart: () => void;
    onReorderEnd: (moved: boolean, cancelled?: boolean) => void;
    onCustomize: () => void;
    onOpenProviderCustomize: (providerId: string) => void;
    onRenameProvider: (providerId: string) => void;
    onRenameAccount?: (accountId: string) => void;
    onShare: (providerId: string, accountProviderId?: string) => void;
    onShareTotal: (projection: SpendProjection) => boolean | Promise<boolean>;
    onRefresh: (providerId: string) => void | Promise<void>;
    onOpenProviderLink: (providerId: string, linkIndex: number) => void;
    onContentMorph: () => void;
    reducedMotion: boolean;
    updateStatus: UpdateStatus | null;
    installingUpdate: boolean;
    updateProgress: UpdateProgress | null;
    updateError: UpdateFailure | null;
    onInstallUpdate: () => void;
    onOpenUpdatePage: () => void;
  }
  let {
    viewState,
    settings,
    now,
    catalog,
    renamableProviderIds,
    onSettingsChange,
    onCustomizationChange,
    onReorderStart,
    onReorderEnd,
    onCustomize,
    onOpenProviderCustomize,
    onRenameProvider,
    onRenameAccount,
    onShare,
    onShareTotal,
    onRefresh,
    onOpenProviderLink,
    onContentMorph,
    reducedMotion,
    updateStatus,
    installingUpdate,
    updateProgress,
    updateError,
    onInstallUpdate,
    onOpenUpdatePage,
  }: Props = $props();
  const metricDefinition = (id: string) => catalog.metric(id);
  const providerDisplayName = (id: string) => catalog.displayName(id, settings.providerNames);
  const providerSupportsSpend = (id: string) => catalog.supportsSpend(id);
  const emptyUsage: UsageHistory = {
    today: null,
    yesterday: null,
    last30Days: null,
    daily: [],
    unknownModels: [],
  };
  function emptyProviderSnapshot(providerId: string): ProviderSnapshot {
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
  async function retryProvider(event: MouseEvent, providerId: string, refreshing: boolean) {
    if (refreshing) return;
    const button = event.currentTarget as HTMLButtonElement;
    const providerSection = button.closest<HTMLElement>('.provider-section');
    await onRefresh(providerId);
    await tick();
    if (!button.isConnected) providerSection?.focus({ preventScroll: true });
  }
  let providerMenu = $state<{ id: string; accountId: string; x: number; y: number } | null>(null);
  let metricMenu = $state<{ providerId: string; metricId: string; x: number; y: number } | null>(
    null,
  );
  let manualAccountIds = $state<Record<string, string>>({});
  let demandMorphing = $state(false);
  let demandMorphTimer: ReturnType<typeof setTimeout> | undefined;
  const enabledProviders = $derived(familyPrimaryProviders(settings, catalog, true));
  const dashboardProviders = $derived(
    enabledProviders.map((provider) => {
      const familyAccounts = familyAccountLayouts(settings, catalog, provider.id, true);
      const capsules = buildFamilyAccountCapsules(
        familyAccounts,
        provider,
        providerDisplayName(provider.id),
        settings,
        viewState,
        catalog,
      );
      const selectedAccountId =
        selectDisplayedAccountId(
          capsules,
          settings.accountDisplay,
          manualAccountIds[provider.id],
        ) ?? provider.id;
      const state = viewState.providers[selectedAccountId];
      const canonicalSnapshot = viewState.providers[provider.id]?.snapshot;
      const rawSnapshot = state?.snapshot ?? emptyProviderSnapshot(selectedAccountId);
      const snapshot =
        selectedAccountId !== provider.id
          ? mergeAccountSnapshotWithFamilyUsage(rawSnapshot, canonicalSnapshot)
          : rawSnapshot;
      const familyRefreshing = capsules.some((c) => c.refreshing) || Boolean(state?.refreshing);
      const definition = catalog.provider(provider.id);
      const selectedDefinition = catalog.provider(selectedAccountId) ?? definition;
      const staticQuotaIds = new Set(
        (definition?.metrics ?? [])
          .map((metric) =>
            metric.source.kind === 'quota' || metric.source.kind === 'quotaOrValue'
              ? metric.source.sourceId
              : null,
          )
          .filter((sourceId): sourceId is string => sourceId !== null),
      );
      const hasSnapshot = Boolean(state?.snapshot);
      const snapshotQuotaIds = new Set(snapshot.quotas.map((quota) => quota.id));
      const snapshotValueIds = new Set(snapshot.valueMetrics.map((metric) => metric.id));
      const snapshotStatusIds = new Set(snapshot.statusMetrics.map((metric) => metric.id));
      const hideAbsentMetric = (metricId: string) => {
        if (!hasSnapshot) {
          return false;
        }
        const metricDef = catalog.metric(metricId);
        if (metricDef?.source.kind === 'quota') {
          if (
            snapshot.quotas.length === 0 &&
            snapshot.valueMetrics.length === 0 &&
            snapshot.statusMetrics.length === 0
          ) {
            return false;
          }
          return !snapshotQuotaIds.has(metricDef.source.sourceId);
        }
        if (metricDef?.source.kind === 'quotaOrValue') {
          return (
            !snapshotQuotaIds.has(metricDef.source.sourceId) &&
            !snapshotValueIds.has(metricDef.source.sourceId)
          );
        }
        if (metricDef?.source.kind === 'value') {
          return !snapshotValueIds.has(metricDef.source.sourceId);
        }
        if (metricDef?.source.kind === 'status') {
          return !snapshotStatusIds.has(metricDef.source.sourceId);
        }
        return false;
      };
      const dynamicQuotas = definition?.dynamicQuotas
        ? snapshot.quotas.filter((quota) => !staticQuotaIds.has(quota.id))
        : [];
      return {
        provider,
        selectedAccountId,
        capsules,
        familyRefreshing,
        state,
        snapshot,
        alwaysMetrics: provider.metrics.filter(
          (metric) =>
            metric.enabled && metric.section === 'alwaysVisible' && !hideAbsentMetric(metric.id),
        ),
        dynamicQuotas,
        demandMetrics: provider.metrics.filter(
          (metric) =>
            metric.enabled && metric.section === 'onDemand' && !hideAbsentMetric(metric.id),
        ),
        links: selectedDefinition?.links ?? [],
      };
    }),
  );
  const providerUsage = $derived(
    enabledProviders
      .filter((provider) => providerSupportsSpend(provider.id))
      .map((provider) => {
        const familyAccounts = familyAccountLayouts(settings, catalog, provider.id);
        return {
          id: provider.id,
          usage: combineFamilyUsage(familyAccounts, viewState, emptyUsage),
        };
      }),
  );

  function refreshFamily(providerId: string) {
    const accounts = familyAccountLayouts(settings, catalog, providerId);
    if (accounts.length === 0) {
      void onRefresh(providerId);
      return;
    }
    for (const acc of accounts) {
      void onRefresh(acc.id);
    }
  }

  function updateProvider(next: ProviderLayout, customization = true) {
    const changed = {
      ...settings,
      providers: settings.providers.map((item) => (item.id === next.id ? next : item)),
    };
    (customization ? onCustomizationChange : onSettingsChange)(changed);
  }
  function toggleDemandMetrics(provider: ProviderLayout) {
    window.clearTimeout(demandMorphTimer);
    demandMorphing = !reducedMotion;
    if (demandMorphing) {
      demandMorphTimer = window.setTimeout(
        () => (demandMorphing = false),
        slideMotion(false).duration + 34,
      );
    }
    onContentMorph();
    updateProvider({ ...provider, expanded: !provider.expanded }, false);
  }
  onDestroy(() => window.clearTimeout(demandMorphTimer));
  function reorderProvider(draggedId: string, targetId: string) {
    const next = reorderProviderFamilies(settings, catalog, draggedId, targetId);
    if (next) onCustomizationChange(next);
  }
  function reorderMetric(
    draggedMetricId: string,
    providerId: string,
    targetMetricId: string,
    targetSection: MetricLayout['section'],
  ) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (!provider || draggedMetricId === targetMetricId) return;
    const metrics = [...provider.metrics];
    const from = metrics.findIndex((metric) => metric.id === draggedMetricId);
    const to = metrics.findIndex((metric) => metric.id === targetMetricId);
    if (from < 0 || to < 0) return;
    const [source] = metrics.splice(from, 1);
    const moved = { ...source, section: targetSection };
    metrics.splice(to, 0, moved);
    updateProvider({ ...provider, metrics });
  }
  function reorderMetricToTarget(
    draggedMetricId: string,
    providerId: string,
    targetMetricId: string,
  ) {
    if (targetMetricId === 'section:onDemand') {
      moveMetricIntoSection(draggedMetricId, providerId, 'onDemand');
      return;
    }
    const target = settings.providers
      .find((provider) => provider.id === providerId)
      ?.metrics.find((metric) => metric.id === targetMetricId);
    if (target) reorderMetric(draggedMetricId, providerId, targetMetricId, target.section);
  }
  function moveMetricIntoSection(
    draggedMetricId: string,
    providerId: string,
    section: MetricLayout['section'],
  ) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (!provider) return;
    const metrics = [...provider.metrics];
    const from = metrics.findIndex((metric) => metric.id === draggedMetricId);
    if (from < 0) return;
    const [source] = metrics.splice(from, 1);
    const lastInSection = metrics.reduce(
      (last, metric, index) => (metric.section === section ? index : last),
      -1,
    );
    const insertAt =
      lastInSection >= 0 ? lastInSection + 1 : section === 'alwaysVisible' ? 0 : metrics.length;
    metrics.splice(insertAt, 0, { ...source, section });
    updateProvider({ ...provider, metrics });
  }
  function openProviderMenu(event: MouseEvent, providerId: string, accountId = providerId) {
    event.preventDefault();
    metricMenu = null;
    const focusFirstItem = event.button !== 2;
    const provider = settings.providers.find((item) => item.id === providerId);
    const menuHeight = provider && canRenameProvider(provider.id, renamableProviderIds) ? 204 : 174;
    providerMenu = {
      id: providerId,
      accountId,
      x: Math.max(6, Math.min(event.clientX, window.innerWidth - 196)),
      y: Math.max(6, Math.min(event.clientY, window.innerHeight - menuHeight)),
    };
    queueMicrotask(() => focusContextMenu(focusFirstItem));
  }
  function openMetricMenu(event: MouseEvent, providerId: string, metricId: string) {
    event.preventDefault();
    event.stopPropagation();
    providerMenu = null;
    const focusFirstItem = event.button !== 2;
    metricMenu = {
      providerId,
      metricId,
      x: Math.max(6, Math.min(event.clientX, window.innerWidth - 196)),
      y: Math.max(6, Math.min(event.clientY, window.innerHeight - 154)),
    };
    queueMicrotask(() => focusContextMenu(focusFirstItem));
  }
  function focusContextMenu(focusFirstItem: boolean) {
    const menu = document.querySelector<HTMLElement>('.context-menu');
    if (focusFirstItem) menu?.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus();
    else menu?.focus({ preventScroll: true });
  }
  function handleContextMenuKey(event: KeyboardEvent) {
    const menu = event.currentTarget as HTMLElement;
    const items = [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
    if (event.key === 'Escape') {
      event.preventDefault();
      event.stopPropagation();
      providerMenu = null;
      metricMenu = null;
      return;
    }
    if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key) || items.length === 0) return;
    event.preventDefault();
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    const next =
      event.key === 'Home'
        ? 0
        : event.key === 'End'
          ? items.length - 1
          : event.key === 'ArrowDown'
            ? current < 0
              ? 0
              : (current + 1) % items.length
            : current < 0
              ? items.length - 1
              : (current - 1 + items.length) % items.length;
    items[next].focus();
  }
  function patchMetric(providerId: string, metricId: string, patch: Partial<MetricLayout>) {
    const provider = settings.providers.find((item) => item.id === providerId);
    if (!provider) return;
    updateProvider({
      ...provider,
      metrics: provider.metrics.map((metric) =>
        metric.id === metricId ? { ...metric, ...patch } : metric,
      ),
    });
    metricMenu = null;
  }
  function hideProvider(providerId: string) {
    onCustomizationChange(withFamilyEnabled(settings, providerFamily(providerId), false));
    providerMenu = null;
  }
  function dismissDetection() {
    onSettingsChange({ ...settings, detectionNoticeDismissed: true });
  }
  function stalenessTooltip(refreshedAt: string) {
    const elapsedSeconds = Math.max(0, Math.floor((now - Date.parse(refreshedAt)) / 1000));
    if (!Number.isFinite(elapsedSeconds)) return t('dashboard.lastUpdateUnavailable');
    if (elapsedSeconds < 60) return t('dashboard.lastUpdatedMoments');
    const minutes = Math.floor(elapsedSeconds / 60);
    if (minutes < 60) return t('dashboard.lastUpdatedMinutes', { minutes });
    const hours = Math.floor(minutes / 60);
    const remainingMinutes = minutes % 60;
    return remainingMinutes
      ? t('dashboard.lastUpdatedHoursMinutes', { hours, minutes: remainingMinutes })
      : t('dashboard.lastUpdatedHours', { hours });
  }
</script>

<svelte:window
  onclick={() => {
    providerMenu = null;
    metricMenu = null;
  }}
  onvisibilitychange={() => {
    if (document.hidden) {
      manualAccountIds = {};
    }
  }}
/>

{#if updateStatus?.available && updateStatus.version !== settings.dismissedUpdateVersion}
  <section class="hint-card update-banner" aria-label={t('dashboard.updateAvailable')}>
    <span class="hint-card__icon"><Icon name="refresh" size={16} strokeWidth={2} /></span>
    <div>
      <strong>{t('dashboard.updateAvailable')}</strong>
      <span>{t('dashboard.updateReady', { version: updateStatus.version ?? '' })}</span>
      {#if updateStatus.body}<details class="update-notes">
          <summary>{t('dashboard.whatsNew')}</summary>
          <p>{updateStatus.body}</p>
        </details>{/if}
      {#if installingUpdate && updateProgress}
        <div
          class="update-progress"
          role="progressbar"
          aria-label={t('dashboard.updateDownloadAria')}
          aria-valuemin="0"
          aria-valuemax="100"
          aria-valuenow={updateProgress.phase === 'installing'
            ? 100
            : (updateProgress.percent ?? undefined)}
        >
          <span
            style:width={`${updateProgress.phase === 'installing' ? 100 : (updateProgress.percent ?? 8)}%`}
          ></span>
        </div>
        <small>
          {updateProgress.phase === 'installing'
            ? t('dashboard.installingUpdate')
            : updateProgress.phase === 'retrying'
              ? t('dashboard.downloadRetrying')
              : updateProgress.percent === null
                ? t('dashboard.downloadingUpdate')
                : t('dashboard.downloadingUpdatePercent', { percent: updateProgress.percent })}
        </small>
      {/if}
      {#if updateError}{@const localizedUpdateError = translateUpdateFailure(updateError)}
        <div class="ui-callout ui-callout--error update-error" role="alert">
          <span class="ui-callout__icon" aria-hidden="true"
            ><Icon name="alert-circle" size={14} strokeWidth={2} /></span
          >
          <span class="ui-callout__body"
            ><strong>{localizedUpdateError.message}</strong><small
              >{localizedUpdateError.action}</small
            ></span
          >
        </div>{/if}
    </div>
    <div class="update-actions">
      <button
        type="button"
        class="update-primary-action"
        onclick={updateStatus.installable ? onInstallUpdate : onOpenUpdatePage}
        disabled={installingUpdate}
        >{updateStatus.installable
          ? installingUpdate
            ? t('app.updating')
            : updateError?.retryable
              ? t('dashboard.tryAgain')
              : t('dashboard.installUpdate')
          : t('dashboard.downloadFromGithub')}</button
      >
      {#if updateStatus.installable && !installingUpdate}
        <button type="button" class="update-release-action" onclick={onOpenUpdatePage}
          >{t('dashboard.viewRelease')}</button
        >
      {/if}
    </div>
    <button
      class="hint-card__dismiss"
      type="button"
      aria-label={t('common.dismiss')}
      onclick={() =>
        onSettingsChange({
          ...settings,
          dismissedUpdateVersion: updateStatus?.version ?? null,
        })}><Icon name="close" size={10} strokeWidth={2.2} /></button
    >
  </section>
{/if}

{#if !settings.detectionNoticeDismissed}
  <section class="detection-card" out:scale={{ start: 0.95, ...springMotion(reducedMotion) }}>
    <div>
      <strong>{t('dashboard.welcomeTitle')}</strong><span>{t('dashboard.welcomeBody')}</span>
    </div>
    <button type="button" onclick={onCustomize}>{t('dashboard.openCustomize')}</button>
    <button
      class="dismiss"
      type="button"
      aria-label={t('common.dismiss')}
      onclick={dismissDetection}><Icon name="close" size={10} strokeWidth={2.2} /></button
    >
  </section>
{/if}

{#if settings.showTotalSpend && providerUsage.length > 0}
  <TotalSpend
    providers={providerUsage}
    {settings}
    {catalog}
    onChange={onSettingsChange}
    onShare={onShareTotal}
  />
{/if}

{#each dashboardProviders as { provider, selectedAccountId, capsules, familyRefreshing, state, snapshot, alwaysMetrics, dynamicQuotas, demandMetrics, links } (provider.id)}
  {@const expandable = demandMetrics.length > 0 || links.length > 0}
  <div
    class="provider-reorder-shell"
    class:provider-reorder-shell--content-morph={demandMorphing}
    animate:flip={reorderFlip(reducedMotion || demandMorphing)}
  >
    <section
      class="provider-section"
      data-provider-id={provider.id}
      data-reorder-group="dashboard-providers"
      data-reorder-id={provider.id}
      role="group"
      tabindex="-1"
      aria-label={t('dashboard.providerAria', { name: providerDisplayName(provider.id) })}
      use:pointerReorder={{
        id: provider.id,
        group: 'dashboard-providers',
        label: providerDisplayName(provider.id),
        gripOnly: true,
        touchGripOnly: true,
        onReorder: (targetId) => reorderProvider(provider.id, targetId),
        onStart: onReorderStart,
        onEnd: onReorderEnd,
      }}
      oncontextmenu={(event) => openProviderMenu(event, provider.id, selectedAccountId)}
    >
      <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
      <header
        class="provider-header"
        class:provider-header--expandable={expandable}
        data-reorder-handle
        role="group"
        aria-label={t('dashboard.dragToReorder', { name: providerDisplayName(provider.id) })}
        onclick={(event) => {
          if (!expandable) return;
          if (
            event.target instanceof Element &&
            event.target.closest('.drag-grip, .provider-warning, button')
          ) {
            return;
          }
          toggleDemandMetrics(provider);
        }}
      >
        <span
          class="drag-grip"
          data-reorder-handle
          data-reorder-touch-handle
          role="button"
          tabindex="0"
          aria-label={t('dashboard.moveItem', { name: providerDisplayName(provider.id) })}
          aria-describedby="reorder-instructions"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
          onclick={(event) => event.stopPropagation()}><Icon name="grip-dots" size={13} /></span
        >
        <span class="provider-mark"><ProviderIcon providerId={provider.id} size={15} /></span>
        <h1>{providerDisplayName(provider.id)}</h1>
        {#if snapshot.plan}<span class="plan">{snapshot.plan}</span>{/if}
        {#if state?.snapshot && state.stale}<span
            class="status-badge"
            data-tooltip={stalenessTooltip(snapshot.refreshedAt)}
            >{t('dashboard.outdated')}<span class="sr-only"
              >. {stalenessTooltip(snapshot.refreshedAt)}</span
            ></span
          >{/if}
        <span
          class="provider-status-slot"
          class:active={Boolean(
            familyRefreshing || (!state?.error && snapshot.warnings.length > 0),
          )}
        >
          {#if familyRefreshing}
            <span class="provider-refreshing" aria-label={t('dashboard.refreshing')}
              ><Icon name="refresh" size={12} strokeWidth={2} /></span
            >
          {:else if snapshot.warnings.length > 0}
            <span
              class="provider-warning"
              role="status"
              data-tooltip={snapshot.warnings.map(translateBackendText).join('\n')}
              aria-label={snapshot.warnings.map(translateBackendText).join(' ')}
              ><Icon name="warning" size={12} strokeWidth={2} /><span class="sr-only"
                >{snapshot.warnings.map(translateBackendText).join(' ')}</span
              ></span
            >
          {/if}
        </span>
        {#if expandable}
          <button
            class="header-expand-toggle"
            type="button"
            aria-expanded={provider.expanded}
            aria-label={provider.expanded ? t('dashboard.showLess') : t('dashboard.showMore')}
            onclick={(event) => {
              event.stopPropagation();
              toggleDemandMetrics(provider);
            }}
          >
            <Icon
              name={provider.expanded ? 'chevron-up' : 'chevron-down'}
              size={12}
              strokeWidth={2.1}
            />
          </button>
        {/if}
      </header>
      <section
        class="provider-card"
        aria-label={t('dashboard.providerUsageAria', { name: providerDisplayName(provider.id) })}
        aria-busy={familyRefreshing ? 'true' : undefined}
      >
        {#if capsules.length > 1}
          {@const capsuleCols = capsules.length > 3 ? 2 : capsules.length}
          {@const rawSelectedCapsuleIndex = capsules.findIndex(
            (capsule) => capsule.id === selectedAccountId,
          )}
          {@const selectedCapsuleIndex = rawSelectedCapsuleIndex >= 0 ? rawSelectedCapsuleIndex : 0}
          {@const selectedCapsuleCol = selectedCapsuleIndex % capsuleCols}
          {@const selectedCapsuleRow = Math.floor(selectedCapsuleIndex / capsuleCols)}
          <div class="account-capsules-shell">
            <div
              class="account-capsules"
              class:multi-row={capsules.length > 3}
              style={`--capsule-cols:${capsuleCols}`}
              role="tablist"
              aria-label={t('accounts.switchAccountAria', {
                provider: providerDisplayName(provider.id),
              })}
            >
              <span
                class="account-capsules__selection"
                style={`transform: translate3d(calc(${selectedCapsuleCol} * (100% + 3px)), calc(${selectedCapsuleRow} * (100% + 3px)), 0)`}
                aria-hidden="true"
              ></span>
              {#each capsules as capsule (capsule.id)}
                <button
                  type="button"
                  role="tab"
                  class="account-capsule"
                  class:selected={capsule.id === selectedAccountId}
                  class:exhausted={capsule.remainingPercent !== null &&
                    capsule.remainingPercent <= 10}
                  class:low={capsule.remainingPercent !== null &&
                    capsule.remainingPercent > 10 &&
                    capsule.remainingPercent <= 25}
                  aria-selected={capsule.id === selectedAccountId}
                  onclick={() => {
                    manualAccountIds = { ...manualAccountIds, [provider.id]: capsule.id };
                  }}
                  oncontextmenu={(event) => {
                    if (!onRenameAccount) return;
                    event.preventDefault();
                    event.stopPropagation();
                    onRenameAccount(capsule.id);
                  }}
                >
                  <span class="account-capsule__label">{capsule.label}</span>
                  <span class="account-capsule__meta">
                    {#if capsule.remainingPercent !== null}
                      <span class="account-capsule__pct">{capsule.remainingPercent}%</span>
                    {:else if capsule.hasError}
                      <span class="account-capsule__pct warn" aria-hidden="true"
                        ><Icon name="alert-circle" size={12} strokeWidth={2.2} /></span
                      >
                    {/if}
                    <span
                      class="account-capsule__dot-slot"
                      title={capsule.activeAccount ? t('accounts.activeBadge') : undefined}
                    >
                      {#if capsule.activeAccount}
                        <i class="account-capsule__dot"></i>
                      {/if}
                    </span>
                  </span>
                </button>
              {/each}
            </div>
          </div>
        {/if}
        {#each snapshot.notices as notice (notice.id)}
          <ProviderNoticeRow {notice} />
        {/each}
        {#if state?.error}
          <div class="ui-callout ui-callout--error provider-error-row">
            <span class="ui-callout__icon" aria-hidden="true"
              ><Icon name="alert-circle" size={14} strokeWidth={2} /></span
            >
            <span class="ui-callout__body"
              ><strong class="provider-error-row__message" role="alert"
                >{translateBackendText(state.error)}</strong
              ></span
            >
            <span class="ui-callout__actions">
              {#if catalog.supportsApiKeyConfiguration(provider.id) && (state.errorKind === 'authentication' || state.errorKind === 'permission' || state.errorKind === 'credentialStorage')}
                <button
                  type="button"
                  aria-label={t('dashboard.configureProvider', {
                    name: providerDisplayName(provider.id),
                  })}
                  onclick={() => onOpenProviderCustomize(provider.id)}
                  >{t('common.configure')}</button
                >
              {/if}
              <button
                type="button"
                aria-label={state.refreshing
                  ? t('dashboard.retryingProvider', { name: providerDisplayName(provider.id) })
                  : t('dashboard.retryProvider', { name: providerDisplayName(provider.id) })}
                aria-disabled={state.refreshing}
                onclick={(event) => void retryProvider(event, selectedAccountId, state.refreshing)}
                >{state.refreshing ? t('common.retrying') : t('common.retry')}</button
              >
            </span>
          </div>
        {/if}
        {#each alwaysMetrics as metric (metric.id)}
          {@const metricLabel = translateMetricLabel(
            metricDefinition(metric.id)?.label ?? metric.id,
          )}
          <div
            class="metric-context-target"
            class:metric-context-target--content-morph={demandMorphing}
            data-reorder-group={`dashboard-metrics:${provider.id}`}
            data-reorder-id={metric.id}
            role="group"
            aria-label={t('dashboard.metricOptionsAria', { label: metricLabel })}
            use:pointerReorder={{
              id: metric.id,
              group: `dashboard-metrics:${provider.id}`,
              label: metricLabel,
              touchGripOnly: true,
              onReorder: (targetId) => reorderMetricToTarget(metric.id, provider.id, targetId),
              onStart: onReorderStart,
              onEnd: onReorderEnd,
            }}
            animate:flip={reorderFlip(reducedMotion || demandMorphing)}
            oncontextmenu={(event) => openMetricMenu(event, provider.id, metric.id)}
          >
            <button
              class="metric-reorder-handle"
              data-reorder-handle
              data-reorder-touch-handle
              type="button"
              aria-label={t('dashboard.moveItem', { name: metricLabel })}
              aria-describedby="reorder-instructions"
              aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
              ><Icon name="grip-lines" size={13} strokeWidth={2} /></button
            >
            <MetricRenderer
              layout={metric}
              {snapshot}
              {settings}
              {now}
              {catalog}
              {onSettingsChange}
            />
          </div>
        {/each}
        {#each dynamicQuotas as quota (quota.id)}
          <QuotaMetric
            {quota}
            {now}
            usageDisplay={settings.usageDisplay}
            resetDisplay={settings.resetDisplay}
            timeFormat={settings.timeFormat}
            alwaysShowPacing={settings.alwaysShowPacing}
            isSessionWindow={quota.periodSeconds <= 5 * 3600}
            onToggleUsage={() =>
              onSettingsChange({
                ...settings,
                usageDisplay: settings.usageDisplay === 'used' ? 'left' : 'used',
              })}
            onToggleReset={() =>
              onSettingsChange({
                ...settings,
                resetDisplay: settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
              })}
          />
        {/each}
        {#if expandable}
          <div
            class="demand-section-anchor"
            data-reorder-group={`dashboard-metrics:${provider.id}`}
            data-reorder-id="section:onDemand"
            aria-hidden="true"
          ></div>
          {#if provider.expanded}
            <div class="demand-metrics" transition:slide={slideMotion(reducedMotion)}>
              <div class="demand-section-divider-wrap" aria-hidden="true">
                <div class="demand-section-divider"></div>
              </div>
              {#each demandMetrics as metric (metric.id)}
                {@const metricLabel = translateMetricLabel(
                  metricDefinition(metric.id)?.label ?? metric.id,
                )}
                <div
                  class="metric-context-target"
                  class:metric-context-target--content-morph={demandMorphing}
                  data-reorder-group={`dashboard-metrics:${provider.id}`}
                  data-reorder-id={metric.id}
                  role="group"
                  aria-label={t('dashboard.metricOptionsAria', { label: metricLabel })}
                  use:pointerReorder={{
                    id: metric.id,
                    group: `dashboard-metrics:${provider.id}`,
                    label: metricLabel,
                    touchGripOnly: true,
                    onReorder: (targetId) =>
                      reorderMetricToTarget(metric.id, provider.id, targetId),
                    onStart: onReorderStart,
                    onEnd: onReorderEnd,
                  }}
                  animate:flip={reorderFlip(reducedMotion || demandMorphing)}
                  oncontextmenu={(event) => openMetricMenu(event, provider.id, metric.id)}
                >
                  <button
                    class="metric-reorder-handle"
                    data-reorder-handle
                    data-reorder-touch-handle
                    type="button"
                    aria-label={t('dashboard.moveItem', { name: metricLabel })}
                    aria-describedby="reorder-instructions"
                    aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown"
                    ><Icon name="grip-lines" size={13} strokeWidth={2} /></button
                  >
                  <MetricRenderer
                    layout={metric}
                    {snapshot}
                    {settings}
                    {now}
                    {catalog}
                    {onSettingsChange}
                  />
                </div>
              {/each}
              {#if links.length > 0}
                <ProviderLinks
                  {links}
                  onOpen={(linkIndex) => onOpenProviderLink(selectedAccountId, linkIndex)}
                />
              {/if}
            </div>
          {/if}
        {/if}
      </section>
    </section>
  </div>
{/each}

{#if providerMenu}
  {@const menuProvider = settings.providers.find((provider) => provider.id === providerMenu?.id)}
  {#if menuProvider}
    <div
      class="context-menu"
      style={`left:${providerMenu.x}px;top:${providerMenu.y}px`}
      role="menu"
      tabindex="-1"
      onkeydown={handleContextMenuKey}
    >
      <button
        class="danger"
        type="button"
        role="menuitem"
        onclick={() => hideProvider(menuProvider.id)}
        ><Icon name="power" size={15} />{t('dashboard.hideProvider', {
          name: providerDisplayName(menuProvider.id),
        })}</button
      >
      <hr />
      <button type="button" role="menuitem" onclick={() => refreshFamily(menuProvider.id)}
        ><Icon name="refresh" size={15} />{t('dashboard.refreshProvider', {
          name: providerDisplayName(menuProvider.id),
        })}</button
      >
      {#if canRenameProvider(menuProvider.id, renamableProviderIds)}
        <button type="button" role="menuitem" onclick={() => onRenameProvider(menuProvider.id)}
          ><Icon name="edit" size={15} />{t('common.renameEllipsis')}</button
        >
      {/if}
      <button type="button" role="menuitem" onclick={() => onOpenProviderCustomize(menuProvider.id)}
        ><Icon name="sliders" size={15} />{t('common.customizeEllipsis')}</button
      >
      <hr />
      <button
        type="button"
        role="menuitem"
        onclick={() => onShare(menuProvider.id, providerMenu?.accountId)}
        ><Icon name="share" size={15} />{t('app.shareScreenshot')}</button
      >
    </div>
  {/if}
{/if}

{#if metricMenu}
  {@const metricProvider = settings.providers.find(
    (provider) => provider.id === metricMenu?.providerId,
  )}
  {@const menuMetric = metricProvider?.metrics.find((metric) => metric.id === metricMenu?.metricId)}
  {#if metricProvider && menuMetric}
    <div
      class="context-menu"
      style={`left:${metricMenu.x}px;top:${metricMenu.y}px`}
      role="menu"
      tabindex="-1"
      onkeydown={handleContextMenuKey}
    >
      <button
        class="danger"
        type="button"
        role="menuitem"
        onclick={() => patchMetric(metricProvider.id, menuMetric.id, { enabled: false })}
        ><Icon name="power" size={15} />{t('common.hide')}</button
      >
      {#if metricDefinition(menuMetric.id)?.pinnable}
        <button
          type="button"
          role="menuitem"
          disabled={!menuMetric.pinned &&
            metricProvider.metrics.filter((metric) => metric.pinned).length >= 2}
          onclick={() =>
            patchMetric(metricProvider.id, menuMetric.id, {
              pinned: !menuMetric.pinned,
            })}
          ><Icon name={menuMetric.pinned ? 'star-filled' : 'star'} size={15} />{menuMetric.pinned
            ? t('dashboard.unstar')
            : t('dashboard.starForMenuBar')}</button
        >
      {/if}
      <hr />
      <button type="button" role="menuitem" onclick={() => refreshFamily(metricProvider.id)}
        ><Icon name="refresh" size={15} />{t('dashboard.refreshProvider', {
          name: providerDisplayName(metricProvider.id),
        })}</button
      >
      <button
        type="button"
        role="menuitem"
        onclick={() => onOpenProviderCustomize(metricProvider.id)}
        ><Icon name="sliders" size={15} />{t('common.customizeEllipsis')}</button
      >
    </div>
  {/if}
{/if}

{#if enabledProviders.length === 0}
  <section class="empty-dashboard">
    <span>{t('dashboard.empty')}</span>
  </section>
{/if}

<style>
  .provider-section:focus-visible {
    border-radius: 9px;
    outline: 2px solid var(--meter-fill);
    outline-offset: 2px;
  }

  :global {
    .provider-header {
      display: flex;
      min-height: 28px;
      align-items: center;
      gap: 7px;
      padding: 0 4px 4px 2px;
    }

    .account-capsules-shell {
      padding: 4px 9px 4px;
    }

    .account-capsules-shell + .metric-context-target .metric {
      padding-top: 6px;
    }

    :root[data-density='compact'] .account-capsules-shell {
      padding: 2px 8px 2px;
    }

    :root[data-density='compact'] .account-capsules-shell + .metric-context-target .metric {
      padding-top: 4px;
    }

    .account-capsules {
      position: relative;
      display: grid;
      grid-template-columns: repeat(var(--capsule-cols, 2), minmax(0, 1fr));
      gap: 3px;
      padding: 3px;
      border-radius: 999px;
      background: var(--meter-track);
    }

    .account-capsules.multi-row {
      border-radius: 10px;
    }

    .account-capsules__selection {
      position: absolute;
      top: 3px;
      left: 3px;
      width: calc((100% - 6px - (var(--capsule-cols, 2) - 1) * 3px) / var(--capsule-cols, 2));
      height: 24px;
      border-radius: 999px;
      background: var(--tray);
      box-shadow: 0 1px 2px rgba(0, 0, 0, 0.12);
      pointer-events: none;
      transition: transform var(--motion-spring);
    }

    :root[data-density='compact'] .account-capsules__selection {
      height: 21px;
    }

    .account-capsules.multi-row .account-capsules__selection {
      border-radius: 7px;
    }

    .account-capsule {
      position: relative;
      z-index: 1;
      display: flex;
      width: 100%;
      min-width: 0;
      height: 24px;
      min-height: 24px;
      box-sizing: border-box;
      align-items: center;
      justify-content: space-between;
      gap: 6px;
      margin: 0;
      padding: 0 9px;
      border: 0;
      border-radius: 999px;
      color: var(--secondary);
      background: transparent;
      font-family: inherit;
      font-size: 11.5px;
      font-weight: 500;
      line-height: 16px;
      cursor: pointer;
      transition: color var(--motion-switch);
    }

    :root[data-density='compact'] .account-capsule {
      height: 21px;
      min-height: 21px;
      padding: 0 8px;
    }

    .account-capsules.multi-row .account-capsule {
      border-radius: 7px;
    }

    .account-capsule:hover:not(.selected) {
      color: var(--text);
    }

    .account-capsule.selected {
      color: var(--text);
      background: transparent;
      box-shadow: none;
      font-weight: 600;
    }

    .account-capsule:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 72%, transparent);
      outline-offset: 1px;
    }

    .account-capsule__label {
      display: block;
      min-width: 0;
      flex: 1 1 auto;
      overflow: hidden;
      font-size: 11.5px;
      line-height: 16px;
      text-align: left;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .account-capsule__meta {
      display: inline-flex;
      flex: 0 0 auto;
      align-items: center;
      gap: 5px;
    }

    .account-capsule__pct {
      display: block;
      color: var(--secondary);
      font-size: 11.5px;
      line-height: 16px;
      font-variant-numeric: tabular-nums;
      transition: color var(--motion-switch);
    }

    .account-capsule__dot-slot {
      display: grid;
      width: 6px;
      height: 6px;
      flex: 0 0 6px;
      place-items: center;
    }

    .account-capsule__dot {
      display: block;
      width: 6px;
      height: 6px;
      border-radius: 50%;
      background: var(--meter-fill);
    }

    .account-capsule.selected .account-capsule__pct {
      color: var(--text);
    }

    .account-capsule.low .account-capsule__pct {
      color: var(--warning);
    }

    .account-capsule.exhausted .account-capsule__pct,
    .account-capsule__pct.warn {
      color: var(--error);
    }

    .account-capsule__pct.warn {
      display: inline-flex;
      align-items: center;
    }

    .provider-header h1 {
      margin: 0;
      font-size: 13.5px;
      font-weight: 600;
      line-height: 18px;
      letter-spacing: 0.01em;
    }

    .plan {
      display: inline-flex;
      height: 17px;
      align-items: center;
      padding: 0 6px;
      border-radius: 999px;
      color: var(--secondary);
      background: color-mix(in srgb, var(--text) 7.5%, transparent);
      font-size: 10.5px;
      font-weight: 500;
      line-height: 1;
      white-space: nowrap;
    }

    .status-badge {
      padding: 2px 6px;
      border-radius: 999px;
      color: var(--warning);
      background: var(--warning-bg);
      font-size: 9px;
      font-weight: 650;
      text-transform: uppercase;
      letter-spacing: 0.04em;
    }

    .provider-mark {
      display: grid;
      margin-left: auto;
      color: var(--secondary);
      place-items: center;
    }

    .provider-status-slot {
      display: grid;
      width: 16px;
      height: 18px;
      flex: 0 0 16px;
      margin-left: auto;
      opacity: 0;
      place-items: center;
    }

    .provider-status-slot.active {
      opacity: 1;
    }

    .provider-header .provider-mark {
      margin-left: 0;
    }

    .provider-warning,
    .provider-refreshing {
      display: grid;
      width: 16px;
      height: 18px;
      flex: 0 0 16px;
      place-items: center;
    }

    .provider-warning {
      color: var(--warning);
      cursor: help;
    }

    .provider-refreshing {
      color: var(--secondary);
      animation: spin 900ms linear infinite;
    }

    .drag-grip {
      display: grid;
      width: 8px;
      grid-template-columns: repeat(2, 2px);
      grid-template-rows: repeat(3, 2px);
      gap: 2px;
      opacity: 0.6;
    }

    .drag-grip i {
      width: 2px;
      height: 2px;
      border-radius: 50%;
      background: var(--tertiary);
    }

    .provider-card {
      padding: 5px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .provider-error-row {
      margin: 4px 9px;
    }

    :root[data-density='compact'] .provider-error-row {
      margin: 3px 8px;
    }

    .demand-section-anchor {
      height: 0;
      margin: 0;
    }

    .demand-section-divider-wrap {
      padding: 4px 9px;
    }

    :root[data-density='compact'] .demand-section-divider-wrap {
      padding: 3px 8px;
    }

    .demand-section-divider {
      height: 1px;
      background: var(--separator);
    }

    .header-expand-toggle {
      display: grid;
      width: 24px;
      height: 18px;
      flex: 0 0 24px;
      margin: 0;
      padding: 0;
      border: 0;
      border-radius: 6px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
      transition:
        background-color 120ms ease,
        color 120ms ease;
    }

    .provider-header--expandable:hover .header-expand-toggle,
    .header-expand-toggle:hover,
    .header-expand-toggle:focus-visible {
      color: var(--text);
      background: var(--button-hover);
    }

    .header-expand-toggle:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 65%, transparent);
      outline-offset: 1px;
    }

    .demand-metrics {
      overflow: hidden;
    }

    .provider-reorder-shell--content-morph {
      transform: none !important;
    }

    .metric-context-target--content-morph {
      transform: none !important;
    }

    .detection-card {
      position: relative;
      display: grid;
      grid-template-columns: 1fr auto;
      gap: 8px;
      margin-bottom: 10px;
      padding: 10px 28px 10px 11px;
      border-radius: 11px;
      background: color-mix(in srgb, var(--provider) 11%, var(--card));
    }

    .hint-card {
      position: relative;
      display: grid;
      grid-template-columns: auto 1fr;
      gap: 3px 10px;
      margin-bottom: 14px;
      padding: 11px 32px 11px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .hint-card__icon {
      display: grid;
      width: 22px;
      height: 22px;
      grid-row: 1 / span 2;
      color: var(--meter-fill);
      place-items: center;
    }

    .hint-card > div {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 2px;
    }

    .hint-card > div > strong {
      font-size: 12px;
    }

    .hint-card > div > span {
      color: var(--secondary);
      font-size: 10px;
      line-height: 13px;
    }

    .update-actions button {
      width: fit-content;
      padding: 4px 8px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: var(--button-hover);
      font-size: 10px;
    }

    .hint-card > .update-actions {
      display: flex;
      grid-column: 2;
      align-items: center;
      flex-direction: row;
      gap: 6px;
      margin-top: 5px;
    }

    .update-actions .update-primary-action {
      color: white;
      background: var(--meter-fill);
      font-weight: 600;
    }

    .update-actions .update-release-action {
      color: var(--secondary);
      background: transparent;
    }

    .update-actions .update-release-action:hover,
    .update-actions .update-release-action:focus-visible {
      color: var(--text);
      background: var(--button-hover);
    }

    .hint-card__dismiss {
      position: absolute;
      top: 5px;
      right: 6px;
      display: grid;
      width: 20px;
      height: 20px;
      padding: 0;
      border: 0;
      border-radius: 5px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
    }

    .hint-card__dismiss:hover,
    .hint-card__dismiss:focus-visible,
    .detection-card .dismiss:hover,
    .detection-card .dismiss:focus-visible {
      outline: none;
      color: var(--text);
      background: var(--button-hover);
    }

    .update-notes {
      margin-top: 3px;
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
    }

    .update-notes summary {
      width: fit-content;
      color: var(--secondary);
      cursor: pointer;
      font-size: 10px;
    }

    .update-notes p {
      max-height: 72px;
      margin: 5px 0 0;
      padding-right: 3px;
      overflow-y: auto;
      white-space: pre-line;
    }

    .update-error {
      margin-top: 5px;
    }

    .update-progress {
      height: 4px;
      margin-top: 4px;
      overflow: hidden;
      border-radius: 999px;
      background: var(--meter-track);
    }

    .update-progress span {
      display: block;
      min-width: 8%;
      height: 100%;
      border-radius: inherit;
      background: var(--meter-fill);
      transition: width 160ms ease;
    }

    .detection-card div {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 2px;
    }

    .detection-card strong {
      font-size: 12px;
    }

    .detection-card span {
      color: var(--secondary);
      font-size: 10px;
      line-height: 14px;
    }

    .detection-card button {
      align-self: center;
      padding: 4px 8px;
      border: 0;
      border-radius: 6px;
      color: white;
      background: var(--provider);
      font-size: 10px;
      cursor: pointer;
    }

    .detection-card .dismiss {
      position: absolute;
      top: 4px;
      right: 4px;
      display: grid;
      width: 20px;
      height: 20px;
      padding: 0;
      border: 0;
      border-radius: 5px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
    }

    .empty-dashboard {
      display: flex;
      min-height: 0;
      align-items: center;
      justify-content: center;
      padding: 24px 16px;
      color: var(--secondary);
      text-align: center;
    }

    .empty-dashboard strong {
      color: var(--text);
      font-size: 13px;
    }

    .empty-dashboard span {
      width: 100%;
      font-size: 12px;
    }

    .provider-header {
      min-height: 22px;
      gap: 6px;
      margin-bottom: 5px;
      padding: 0 2px;
      cursor: grab;
    }

    .provider-header--expandable {
      border-radius: 7px;
      cursor: pointer;
    }

    .provider-header:active,
    .drag-grip:active {
      cursor: grabbing;
    }

    .drag-grip {
      display: inline-flex;
      width: 13px;
      height: 18px;
      flex: 0 0 13px;
      align-items: center;
      justify-content: center;
      opacity: 0.78;
      cursor: grab;
    }

    .provider-header h1 {
      font-size: 13.5px;
      font-weight: 600;
      line-height: 18px;
      letter-spacing: 0.01em;
    }

    .status-badge {
      display: inline-flex;
      align-items: center;
      padding: 0;
      color: var(--tertiary);
      background: transparent;
      font-size: 11px;
      font-weight: 400;
      line-height: 1;
      text-transform: none;
      letter-spacing: 0;
    }

    .provider-mark {
      display: inline-flex;
      width: 15px;
      height: 18px;
      flex: 0 0 15px;
      align-items: center;
      justify-content: center;
      margin-left: 0;
      color: var(--text);
    }

    .provider-card {
      padding: 6px 5px;
      border: 0;
      border-radius: 12px;
    }

    :root[data-density='compact'] .provider-card {
      padding: 4px 4px;
    }

    .detection-card {
      margin-bottom: 14px;
      padding: 10px 30px 10px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .detection-card button {
      color: var(--text);
      background: var(--button-hover);
    }

    .detection-card .dismiss {
      color: var(--secondary);
      background: transparent;
    }

    .metric-context-target {
      position: relative;
      cursor: grab;
    }

    .metric-context-target:active {
      cursor: grabbing;
    }

    .metric-reorder-handle {
      position: absolute;
      top: 50%;
      left: -5px;
      z-index: 2;
      display: grid;
      width: 16px;
      height: 24px;
      padding: 0;
      border: 0;
      border-radius: 8px;
      color: var(--tertiary);
      background: color-mix(in srgb, var(--card) 88%, transparent);
      opacity: 0;
      cursor: grab;
      transform: translateY(-50%);
      place-items: center;
      transition: opacity 140ms ease;
    }

    .metric-context-target:hover > .metric-reorder-handle {
      opacity: 0.82;
    }

    .context-menu {
      position: fixed;
      z-index: 80;
      width: 190px;
      padding: 4px;
      border: 1px solid var(--separator);
      border-radius: 10px;
      background: color-mix(in srgb, var(--tray) 97%, transparent);
      box-shadow: 0 12px 32px rgba(0, 0, 0, 0.3);
      backdrop-filter: blur(18px);
      animation: menu-in 180ms ease-out both;
    }

    .context-menu:focus {
      outline: none;
    }

    .context-menu button {
      display: flex;
      width: 100%;
      align-items: center;
      gap: 8px;
      padding: 6px 8px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: transparent;
      font-size: 11px;
      text-align: left;
    }

    .context-menu button.danger {
      color: var(--meter-critical);
    }

    .context-menu button:not(:disabled):hover,
    .context-menu button:not(:disabled):focus-visible {
      outline: none;
      background: var(--button-hover);
    }

    .context-menu button:disabled {
      opacity: 0.45;
    }

    @keyframes spin {
      to {
        transform: rotate(360deg);
      }
    }
  }
</style>
