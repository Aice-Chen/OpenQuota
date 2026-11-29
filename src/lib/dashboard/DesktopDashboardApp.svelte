<script lang="ts">
  import { onMount } from 'svelte';
  import {
    getBootstrapState,
    getLogPath,
    getPanelHeightMode,
    onCatalogState,
    onDashboardNavigate,
    onPanelHeightModeChanged,
    onSettingsState,
    onUpdateProgress,
    onUsageState,
    openLogFolder as openSystemLogFolder,
    openNotificationSettings as openSystemNotificationSettings,
    refreshProviderUsage,
    refreshUsage,
    requestNotificationPermission,
    resetAllSettings as resetAllSettingsCommand,
    resetCustomization as resetCustomizationCommand,
    resetProviderCustomization as resetProviderCustomizationCommand,
    setPanelHeightAutomatic,
    setPanelHeightManual,
    takePendingDashboardSection,
    type PanelHeightMode,
  } from '../backend';
  import ConfirmationSheet from '../ConfirmationSheet.svelte';
  import { restoreCustomization } from '../customizationHistory';
  import Icon from '../Icon.svelte';
  import { i18n, t } from '../i18n.svelte';
  import { createListenerRegistry } from '../listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from '../metrics';
  import OpenQuotaMark from '../OpenQuotaMark.svelte';
  import { desktopPlatform } from '../platform';
  import { accountCustomName, withAccountName, withProviderName } from '../providerNames';
  import RenameProviderSheet from '../RenameProviderSheet.svelte';
  import { SettingsController } from '../settingsController.svelte';
  import type { AppSettings, BootstrapState, DashboardSection, UsageViewState } from '../types';
  import { UpdateController } from '../updateController.svelte';
  import { automaticUpdateDelay, UPDATE_CHECK_INTERVAL_MS } from '../updateSchedule';
  import CapacityMonitorPane from './CapacityMonitorPane.svelte';
  import {
    formatLastUpdatedLabel,
    resolveDashboardNavigation,
    type PrimaryDashboardModule,
    type SettingsSubTab,
  } from './dashboardHelpers';
  import OverviewPane from './OverviewPane.svelte';
  import SettingsAndAccountsPane from './SettingsAndAccountsPane.svelte';
  import TokenAnalyticsPane from './TokenAnalyticsPane.svelte';

  const appVersion = import.meta.env.APP_VERSION ?? '0.8.0';
  const emptyView: UsageViewState = { providers: {} };
  const initialNav = resolveDashboardNavigation(
    new URLSearchParams(window.location.search).get('section'),
  );

  let activeModule = $state<PrimaryDashboardModule>(initialNav.module);
  let settingsSubTab = $state<SettingsSubTab>(initialNav.settingsSubTab ?? 'accounts');

  let viewState = $state<UsageViewState>(emptyView);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let refreshRevision = $state(0);
  let loadingBootstrap = $state(true);

  let bannerError = $state<string | null>(null);
  let toastMessage = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  let systemReducedMotion = $state(false);
  let automaticUpdatesReady = $state(false);
  let panelHeightMode = $state<PanelHeightMode>('automatic');

  let customizationHistory = $state<AppSettings[]>([]);
  let customizationGestureStart: AppSettings | null = null;
  let resetCustomizationOpen = $state(false);
  let resetAllSettingsOpen = $state(false);
  let resettingCustomization = $state(false);
  let resettingAllSettings = $state(false);
  let resettingProviderId = $state<string | null>(null);

  let renameTarget = $state<{
    id: string;
    kind: 'provider' | 'account';
    initialValue: string;
  } | null>(null);

  let workspaceEl = $state<HTMLElement>();

  const platform = desktopPlatform();
  const settingsController = new SettingsController((message) => (bannerError = message));
  const settingsState = $derived(settingsController.state);
  const updates = new UpdateController();

  const reducedMotion = $derived(
    systemReducedMotion || Boolean(settingsState?.settings.reduceAnimations),
  );
  const providerStates = $derived(Object.values(viewState.providers));
  const anyRefreshing = $derived(providerStates.some((state) => state.refreshing));
  const lastFullRefresh = $derived(viewState.lastFullRefreshAt ?? undefined);
  const providerDisplayName = (id: string) =>
    catalog.displayName(id, settingsState?.settings.providerNames);

  const NAV_ITEMS: PrimaryDashboardModule[] = ['overview', 'tokens', 'capacity', 'settings'];

  $effect(() => {
    const root = document.documentElement;
    root.toggleAttribute('data-reduced-motion', reducedMotion);
    if (!settingsState) return;
    i18n.setPreference(settingsState.settings.language ?? 'system');
    root.lang = i18n.locale;
    if (settingsState.settings.theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = settingsState.settings.theme;
    root.dataset.density = settingsState.settings.density;
  });

  $effect(() => {
    if (!automaticUpdatesReady || !settingsState?.settings.autoCheckUpdates) return;
    const delay = automaticUpdateDelay(settingsState.settings.lastUpdateCheckAt);
    let interval: ReturnType<typeof setInterval> | undefined;
    const timer = setTimeout(() => {
      void checkForUpdates(false);
      interval = setInterval(() => void checkForUpdates(false), UPDATE_CHECK_INTERVAL_MS);
    }, delay);
    return () => {
      clearTimeout(timer);
      if (interval) clearInterval(interval);
    };
  });

  function navLabel(item: PrimaryDashboardModule): string {
    switch (item) {
      case 'overview':
        return t('desk.nav.overview');
      case 'tokens':
        return t('desk.nav.tokens');
      case 'capacity':
        return t('desk.nav.capacity');
      case 'settings':
        return t('desk.nav.settings');
    }
  }

  function navigateTo(module: PrimaryDashboardModule, subTab?: SettingsSubTab) {
    activeModule = module;
    if (subTab) {
      settingsSubTab = subTab;
    }
    if (workspaceEl) {
      if (typeof workspaceEl.scrollTo === 'function') workspaceEl.scrollTo({ top: 0 });
      else workspaceEl.scrollTop = 0;
    }
  }

  function applyExternalSection(section: DashboardSection | string) {
    const resolved = resolveDashboardNavigation(section);
    navigateTo(resolved.module, resolved.settingsSubTab);
  }

  function showToast(message: string) {
    toastMessage = message;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastMessage = null;
    }, 2200);
  }

  function cloneSettings(value: AppSettings): AppSettings {
    return JSON.parse(JSON.stringify(value)) as AppSettings;
  }

  function saveSettings(next: AppSettings) {
    bannerError = null;
    void settingsController.save(next);
  }

  function saveCustomization(next: AppSettings) {
    const current = settingsState;
    if (!current) return;
    if (customizationGestureStart) {
      settingsController.setDraftSettings(next);
      bannerError = null;
      return;
    }
    customizationHistory = [...customizationHistory.slice(-19), cloneSettings(current.settings)];
    saveSettings(next);
  }

  function beginCustomizationGesture() {
    if (!settingsState) return;
    if (!customizationGestureStart) {
      customizationGestureStart = cloneSettings(settingsState.settings);
      settingsController.beginDraft();
    }
  }

  function endCustomizationGesture(moved: boolean, cancelled = false) {
    const current = settingsState;
    if (!current) {
      settingsController.endDraft();
      return;
    }
    const start = customizationGestureStart;
    const final = current.settings;
    customizationGestureStart = null;
    if (start && moved && cancelled) {
      settingsController.setDraftSettings(start);
    } else if (start && moved) {
      customizationHistory = [...customizationHistory.slice(-19), start];
      saveSettings(final);
    }
    settingsController.endDraft();
  }

  function undoCustomization() {
    const current = settingsState;
    const previous = customizationHistory.at(-1);
    if (!current || !previous) return;
    customizationHistory = customizationHistory.slice(0, -1);
    saveSettings(restoreCustomization(current.settings, previous));
  }

  function applyAccountBootstrap(bootstrap: BootstrapState) {
    catalog = new ProviderCatalogIndex(bootstrap.catalog);
    viewState = bootstrap.usage;
    settingsController.acceptExternalState(bootstrap.settings);
    refreshRevision += 1;
  }

  function handleAccountAdded(bootstrap: BootstrapState) {
    applyAccountBootstrap(bootstrap);
    showToast(t('accounts.addedToast'));
  }

  function handleAccountRemoved(bootstrap: BootstrapState) {
    applyAccountBootstrap(bootstrap);
    showToast(t('accounts.removedToast'));
  }

  function openRenameProvider(providerId: string) {
    const current = settingsState;
    if (!current) return;
    renameTarget = {
      id: providerId,
      kind: 'provider',
      initialValue: current.settings.providerNames[providerId] ?? '',
    };
  }

  function openRenameAccount(accountId: string) {
    const current = settingsState;
    if (!current) return;
    renameTarget = {
      id: accountId,
      kind: 'account',
      initialValue: accountCustomName(current.settings, accountId),
    };
  }

  function commitRename(name: string) {
    const current = settingsState;
    if (!current || !renameTarget) return;
    const changed =
      renameTarget.kind === 'account'
        ? withAccountName(current.settings, renameTarget.id, name)
        : withProviderName(current.settings, renameTarget.id, name);
    if (changed !== current.settings) saveSettings(changed);
    renameTarget = null;
  }

  async function refreshAll() {
    if (anyRefreshing) return;
    bannerError = null;
    viewState = {
      ...viewState,
      providers: Object.fromEntries(
        Object.entries(viewState.providers).map(([id, state]) => [
          id,
          { ...state, refreshing: true },
        ]),
      ),
    };
    try {
      viewState = await refreshUsage();
      refreshRevision += 1;
    } catch {
      viewState = {
        ...viewState,
        providers: Object.fromEntries(
          Object.entries(viewState.providers).map(([id, state]) => [
            id,
            { ...state, refreshing: false },
          ]),
        ),
      };
      bannerError = t('error.refreshFailed');
    }
  }

  async function refreshAccount(providerId: string) {
    const current = viewState.providers[providerId];
    if (!current || current.refreshing) return;
    bannerError = null;
    viewState = {
      ...viewState,
      providers: {
        ...viewState.providers,
        [providerId]: { ...current, refreshing: true },
      },
    };
    try {
      viewState = await refreshProviderUsage(providerId);
      refreshRevision += 1;
    } catch {
      const failed = viewState.providers[providerId];
      if (failed) {
        viewState = {
          ...viewState,
          providers: {
            ...viewState.providers,
            [providerId]: { ...failed, refreshing: false },
          },
        };
      }
      bannerError = t('error.providerRefreshFailed', { name: providerDisplayName(providerId) });
    }
  }

  async function confirmResetCustomization() {
    const current = settingsState;
    if (!current || resettingCustomization) return;
    resettingCustomization = true;
    const previous = cloneSettings(current.settings);
    try {
      await settingsController.runMutation((expectedSettingsRevision, expectedAccountRevision) =>
        resetCustomizationCommand(expectedSettingsRevision, expectedAccountRevision),
      );
      customizationHistory = [...customizationHistory.slice(-19), previous];
    } catch {
      bannerError = t('error.customizationResetFailed');
    } finally {
      resettingCustomization = false;
      resetCustomizationOpen = false;
    }
  }

  async function resetProviderCustomization(providerId: string) {
    const current = settingsState;
    if (!current || resettingProviderId) return;
    const previous = cloneSettings(current.settings);
    resettingProviderId = providerId;
    try {
      await settingsController.runMutation((expectedSettingsRevision, expectedAccountRevision) =>
        resetProviderCustomizationCommand(
          providerId,
          expectedSettingsRevision,
          expectedAccountRevision,
        ),
      );
      customizationHistory = [...customizationHistory.slice(-19), previous];
    } catch {
      bannerError = t('error.providerResetFailed', { name: providerDisplayName(providerId) });
    } finally {
      resettingProviderId = null;
    }
  }

  async function confirmResetAllSettings() {
    if (!settingsState || resettingAllSettings) return;
    resettingAllSettings = true;
    try {
      await settingsController.runMutation((expectedSettingsRevision, expectedAccountRevision) =>
        resetAllSettingsCommand(expectedSettingsRevision, expectedAccountRevision),
      );
      customizationHistory = [];
      bannerError = null;
      showToast(t('toast.allSettingsRestored'));
    } catch {
      bannerError = t('error.settingsResetFailed');
    } finally {
      resettingAllSettings = false;
      resetAllSettingsOpen = false;
    }
  }

  async function changePanelHeightMode(mode: PanelHeightMode) {
    panelHeightMode = mode;
    if (!('__TAURI_INTERNALS__' in window)) return;
    try {
      if (mode === 'automatic') await setPanelHeightAutomatic();
      else await setPanelHeightManual();
    } catch {
      bannerError = t('error.panelHeightModeFailed');
    }
  }

  async function requestNotifications() {
    if (!settingsState) return;
    try {
      const next = await requestNotificationPermission();
      settingsController.acceptExternalState(next);
    } catch {
      bannerError = t('error.notificationPermissionFailed');
    }
  }

  function openNotificationSettings() {
    void openSystemNotificationSettings().catch(() => {
      bannerError = t('error.notificationSettingsFailed');
    });
  }

  async function checkForUpdates(manual = true) {
    await updates.check(
      manual,
      (checkedAt) => {
        if (!settingsState) return;
        saveSettings({ ...settingsState.settings, lastUpdateCheckAt: checkedAt });
      },
      (message) => showToast(message),
    );
  }

  async function copyLogPath() {
    const path = await getLogPath();
    await navigator.clipboard.writeText(path);
    showToast(t('toast.logPathCopied'));
  }

  async function openLogFolder() {
    await openSystemLogFolder();
  }

  function toggleUsageDisplay() {
    if (!settingsState) return;
    saveSettings({
      ...settingsState.settings,
      usageDisplay: settingsState.settings.usageDisplay === 'left' ? 'used' : 'left',
    });
  }

  function toggleResetDisplay() {
    if (!settingsState) return;
    saveSettings({
      ...settingsState.settings,
      resetDisplay: settingsState.settings.resetDisplay === 'countdown' ? 'exact' : 'countdown',
    });
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
    if (
      activeModule === 'settings' &&
      settingsSubTab === 'customize' &&
      (event.ctrlKey || event.metaKey) &&
      !event.shiftKey &&
      event.key.toLowerCase() === 'z'
    ) {
      const target = event.target;
      if (
        target instanceof HTMLElement &&
        (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA')
      ) {
        return;
      }
      event.preventDefault();
      undoCustomization();
    }
  }

  onMount(() => {
    document.documentElement.classList.add('dashboard-window-root');

    const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
    systemReducedMotion = motionQuery.matches;
    const onMotionChange = (event: MediaQueryListEvent) => {
      systemReducedMotion = event.matches;
    };
    motionQuery.addEventListener?.('change', onMotionChange);

    const ticker = setInterval(() => {
      now = Date.now();
    }, 30_000);

    const onFocus = () => {
      now = Date.now();
      void settingsController.refreshIfIdle();
    };
    window.addEventListener('focus', onFocus);

    const listeners = createListenerRegistry(() => {
      bannerError = t('error.eventBridgeUnavailable');
    });
    listeners.add(
      onUsageState((next) => {
        viewState = next;
        refreshRevision += 1;
      }),
    );
    listeners.add(
      onSettingsState((next) => {
        settingsController.acceptExternalState(next);
      }),
    );
    listeners.add(
      onCatalogState((next) => {
        catalog = new ProviderCatalogIndex(next);
      }),
    );
    const navListenerPromise = onDashboardNavigate((section) => {
      if ('__TAURI_INTERNALS__' in window) {
        void takePendingDashboardSection().catch(() => undefined);
      }
      applyExternalSection(section);
    });
    listeners.add(navListenerPromise);
    listeners.add(
      onUpdateProgress((progress) => {
        updates.setProgress(progress);
      }),
    );
    listeners.add(
      onPanelHeightModeChanged((mode) => {
        panelHeightMode = mode;
      }),
    );

    if ('__TAURI_INTERNALS__' in window) {
      void getPanelHeightMode()
        .then((mode) => {
          panelHeightMode = mode;
        })
        .catch(() => undefined);
    }

    let active = true;
    if ('__TAURI_INTERNALS__' in window) {
      void navListenerPromise
        .then(() => takePendingDashboardSection())
        .then((pending) => {
          if (active && pending) {
            applyExternalSection(pending);
          }
        })
        .catch(() => undefined);
    }
    void getBootstrapState()
      .then((bootstrap) => {
        if (!active) return;
        catalog = new ProviderCatalogIndex(bootstrap.catalog);
        viewState = bootstrap.usage;
        settingsController.setState(bootstrap.settings);
        automaticUpdatesReady = true;
        refreshRevision += 1;
      })
      .catch(() => {
        if (!active) return;
        bannerError = t('error.backendUnavailable');
      })
      .finally(() => {
        if (active) loadingBootstrap = false;
      });

    return () => {
      active = false;
      clearInterval(ticker);
      if (toastTimer) clearTimeout(toastTimer);
      window.removeEventListener('focus', onFocus);
      motionQuery.removeEventListener?.('change', onMotionChange);
      listeners.dispose();
    };
  });
</script>

<svelte:window onkeydown={handleGlobalKeydown} />

<div class="dashboard-shell" data-section={activeModule} data-testid="desktop-dashboard-shell">
  <aside class="dashboard-sidebar">
    <div class="sidebar-brand">
      <OpenQuotaMark size={24} decorative />
      <div class="sidebar-brand__copy">
        <div class="sidebar-brand__row">
          <strong>OpenQuota</strong>
          <span class="version-pill">v{appVersion}</span>
        </div>
        <small>{t('desk.brandSubtitle')}</small>
      </div>
    </div>

    <nav class="sidebar-nav" aria-label={t('desk.navAria')}>
      {#each NAV_ITEMS as item (item)}
        <button
          type="button"
          class="nav-item"
          class:nav-item--active={activeModule === item}
          aria-current={activeModule === item ? 'page' : undefined}
          onclick={() => navigateTo(item)}
        >
          <span class="nav-item__icon" aria-hidden="true">
            {#if item === 'overview'}
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <rect x="3" y="3" width="7.5" height="7.5" rx="1.8" />
                <rect x="13.5" y="3" width="7.5" height="7.5" rx="1.8" />
                <rect x="3" y="13.5" width="7.5" height="7.5" rx="1.8" />
                <rect x="13.5" y="13.5" width="7.5" height="7.5" rx="1.8" />
              </svg>
            {:else if item === 'tokens'}
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <path d="M4 19.5h16" />
                <rect x="6" y="11" width="3" height="6" rx="0.8" />
                <rect x="10.5" y="7" width="3" height="10" rx="0.8" />
                <rect x="15" y="4.5" width="3" height="12.5" rx="0.8" />
              </svg>
            {:else if item === 'capacity'}
              <svg
                width="16"
                height="16"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.9"
                stroke-linecap="round"
                stroke-linejoin="round"
              >
                <path d="M4 15a8 8 0 1 1 16 0" />
                <path d="m12 15 4-5" />
                <circle cx="12" cy="15" r="1.5" />
              </svg>
            {:else}
              <Icon name="gear" size={16} strokeWidth={1.9} />
            {/if}
          </span>
          <span class="nav-item__label">{navLabel(item)}</span>
        </button>
      {/each}
    </nav>

    <div class="sidebar-footer">
      {#if updates.status?.available}
        <button
          type="button"
          class="update-badge-btn"
          onclick={() => navigateTo('settings', 'general')}
        >
          <i class="update-dot" aria-hidden="true"></i>
          <span>
            {updates.status.version
              ? t('desk.updateReadyBadge', { version: updates.status.version })
              : t('desk.updateReadyGeneric')}
          </span>
        </button>
      {/if}

      <button
        type="button"
        class="refresh-all-btn"
        disabled={anyRefreshing}
        aria-label={t('app.refreshAllUsage')}
        onclick={() => void refreshAll()}
      >
        <span class:spinning={anyRefreshing} class="refresh-icon-wrap">
          <Icon name="refresh" size={14} strokeWidth={2} />
        </span>
        <span>{anyRefreshing ? t('desk.refreshingAll') : t('desk.refreshAll')}</span>
      </button>

      <small class="last-updated-note">
        {formatLastUpdatedLabel(lastFullRefresh, now)}
      </small>
    </div>
  </aside>

  <main class="dashboard-workspace" bind:this={workspaceEl}>
    <div class="workspace-inner">
      {#if bannerError}
        <div class="ui-callout ui-callout--error workspace-alert" role="alert">
          <span class="ui-callout__icon" aria-hidden="true">
            <Icon name="alert-circle" size={14} strokeWidth={2} />
          </span>
          <span class="ui-callout__body">
            <strong>{bannerError}</strong>
          </span>
          <span class="ui-callout__actions">
            <button type="button" onclick={() => (bannerError = null)}>
              {t('common.dismiss')}
            </button>
          </span>
        </div>
      {/if}

      {#if loadingBootstrap && !settingsState}
        <div class="loading-state">
          <p>{t('app.loading')}</p>
        </div>
      {:else if settingsState}
        {#if activeModule === 'overview'}
          <OverviewPane
            settings={settingsState.settings}
            {catalog}
            {viewState}
            {now}
            onRefreshAccount={(accountId) => void refreshAccount(accountId)}
            onNavigate={navigateTo}
            onToggleUsageDisplay={toggleUsageDisplay}
            onToggleResetDisplay={toggleResetDisplay}
          />
        {:else if activeModule === 'tokens'}
          <TokenAnalyticsPane {catalog} settings={settingsState.settings} {refreshRevision} />
        {:else if activeModule === 'capacity'}
          <CapacityMonitorPane {catalog} settings={settingsState.settings} {refreshRevision} />
        {:else}
          <SettingsAndAccountsPane
            settingsView={settingsState}
            {catalog}
            {viewState}
            {platform}
            {panelHeightMode}
            subTab={settingsSubTab}
            onSubTabChange={(tab) => (settingsSubTab = tab)}
            onSaveSettings={saveSettings}
            onSaveCustomization={saveCustomization}
            onReorderStart={beginCustomizationGesture}
            onReorderEnd={endCustomizationGesture}
            onAccountAdded={handleAccountAdded}
            onAccountRemoved={handleAccountRemoved}
            onOpenRenameAccount={openRenameAccount}
            onOpenRenameProvider={openRenameProvider}
            onRequestResetCustomization={() => (resetCustomizationOpen = true)}
            onResetProviderCustomization={(id) => void resetProviderCustomization(id)}
            onRequestResetAllSettings={() => (resetAllSettingsOpen = true)}
            onPanelHeightModeChange={(mode) => void changePanelHeightMode(mode)}
            onRequestNotifications={() => void requestNotifications()}
            onOpenNotificationSettings={openNotificationSettings}
            updateError={updates.error}
            checkingUpdate={updates.checking}
            onCheckForUpdates={() => void checkForUpdates(true)}
            onCopyLogPath={copyLogPath}
            onOpenLogFolder={openLogFolder}
            onShowToast={showToast}
            {reducedMotion}
          />
        {/if}
      {/if}
    </div>
  </main>

  {#if toastMessage}
    <div class="desk-toast" role="status">
      <Icon name="check" size={14} strokeWidth={2.2} />
      <span>{toastMessage}</span>
    </div>
  {/if}

  {#if renameTarget}
    <RenameProviderSheet
      initialValue={renameTarget.initialValue}
      title={renameTarget.kind === 'account' ? t('rename.accountTitle') : t('rename.title')}
      onRename={commitRename}
      onCancel={() => (renameTarget = null)}
    />
  {/if}

  {#if resetCustomizationOpen}
    <ConfirmationSheet
      title={t('confirm.resetCustomizationTitle')}
      message={t('confirm.resetCustomizationMessage')}
      confirmLabel={t('common.resetAll')}
      pending={resettingCustomization}
      onConfirm={() => void confirmResetCustomization()}
      onCancel={() => {
        if (!resettingCustomization) resetCustomizationOpen = false;
      }}
    />
  {/if}

  {#if resetAllSettingsOpen}
    <ConfirmationSheet
      title={t('confirm.resetSettingsTitle')}
      message={t('confirm.resetSettingsMessage')}
      confirmLabel={t('common.resetAll')}
      pending={resettingAllSettings}
      onConfirm={() => void confirmResetAllSettings()}
      onCancel={() => {
        if (!resettingAllSettings) resetAllSettingsOpen = false;
      }}
    />
  {/if}

  <p id="reorder-instructions" class="sr-only">{t('app.reorderInstructions')}</p>
</div>

<style>
  :global(html.dashboard-window-root),
  :global(html.dashboard-window-root body),
  :global(html.dashboard-window-root #app) {
    width: 100%;
    max-width: none;
    height: 100vh;
    margin: 0;
    overflow: hidden;
    background: var(--tray);
  }

  .dashboard-shell {
    position: relative;
    display: flex;
    width: 100%;
    min-width: 840px;
    height: 100vh;
    overflow: hidden;
    color: var(--text);
    background: var(--tray);
  }

  .dashboard-sidebar {
    display: flex;
    width: 216px;
    flex: 0 0 216px;
    height: 100%;
    flex-direction: column;
    padding: 16px 12px 14px;
    border-right: 1px solid var(--separator);
    background: color-mix(in srgb, var(--card) 55%, var(--tray));
  }

  .sidebar-brand {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 2px 6px 14px;
    border-bottom: 1px solid var(--separator);
  }

  .sidebar-brand__copy {
    display: flex;
    min-width: 0;
    flex-direction: column;
    gap: 1px;
  }

  .sidebar-brand__row {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .sidebar-brand__row strong {
    font-size: 14px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .version-pill {
    padding: 1px 6px;
    border-radius: 999px;
    color: var(--secondary);
    background: var(--button-hover);
    font-size: 10px;
    font-weight: 600;
  }

  .sidebar-brand__copy small {
    color: var(--secondary);
    font-size: 11px;
  }

  .sidebar-nav {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 4px;
    padding-top: 12px;
  }

  .nav-item {
    display: flex;
    width: 100%;
    min-height: 36px;
    align-items: center;
    gap: 9px;
    padding: 7px 10px;
    border: 0;
    border-radius: 9px;
    color: var(--secondary);
    background: transparent;
    font-size: 13px;
    font-weight: 550;
    text-align: left;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .nav-item:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .nav-item--active {
    color: var(--info);
    background: var(--info-bg);
    font-weight: 650;
  }

  .nav-item__icon {
    display: grid;
    width: 18px;
    height: 18px;
    flex: 0 0 18px;
    place-items: center;
  }

  .nav-item__label {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .sidebar-footer {
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding-top: 12px;
    border-top: 1px solid var(--separator);
  }

  .update-badge-btn {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 10px;
    border: 1px solid var(--info-border);
    border-radius: 8px;
    color: var(--info);
    background: var(--info-bg);
    font-size: 11.5px;
    font-weight: 600;
    cursor: pointer;
  }

  .update-dot {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--meter-fill);
  }

  .refresh-all-btn {
    display: flex;
    min-height: 33px;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 6px 10px;
    border: 1px solid var(--separator);
    border-radius: 8px;
    color: var(--text);
    background: var(--tray);
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }

  .refresh-all-btn:hover:not(:disabled) {
    background: var(--button-hover);
  }

  .refresh-all-btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .refresh-icon-wrap {
    display: inline-grid;
    place-items: center;
  }

  .refresh-icon-wrap.spinning :global(svg) {
    animation: spin 900ms linear infinite;
  }

  .last-updated-note {
    padding: 0 4px;
    color: var(--secondary);
    font-size: 10.5px;
    text-align: center;
  }

  .dashboard-workspace {
    flex: 1;
    min-width: 0;
    height: 100%;
    overflow-y: auto;
  }

  .workspace-inner {
    max-width: 1240px;
    margin: 0 auto;
    padding: 22px 26px 32px;
  }

  .workspace-alert {
    margin-bottom: 14px;
  }

  .loading-state {
    padding: 40px 0;
    color: var(--secondary);
    font-size: 13px;
    text-align: center;
  }

  .desk-toast {
    position: absolute;
    bottom: 18px;
    left: 50%;
    z-index: 90;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 13px;
    border: 1px solid var(--separator);
    border-radius: 999px;
    color: var(--text);
    background: color-mix(in srgb, var(--tray) 95%, transparent);
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.22);
    font-size: 12px;
    font-weight: 550;
    transform: translateX(-50%);
  }

  :global(:root[data-density='compact']) .workspace-inner {
    padding: 16px 20px 24px;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
