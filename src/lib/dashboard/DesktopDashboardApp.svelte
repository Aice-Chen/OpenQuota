<script lang="ts">
  import { onMount } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import {
    exportTokenAnalytics,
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
    openProviderLink as openProviderLinkCommand,
    refreshProviderUsage,
    refreshUsage,
    requestNotificationPermission,
    resetAllSettings,
    setPanelHeightAutomatic,
    setPanelHeightManual,
    takePendingDashboardSection,
    type PanelHeightMode,
  } from '../backend';
  import { restoreCustomization } from '../customizationHistory';
  import Icon from '../Icon.svelte';
  import { i18n, t, translateBackendText } from '../i18n.svelte';
  import { createListenerRegistry } from '../listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from '../metrics';
  import OpenQuotaMark from '../OpenQuotaMark.svelte';
  import { desktopPlatform } from '../platform';
  import ProviderIcon from '../ProviderIcon.svelte';
  import { accountCustomName, withAccountName, withProviderName } from '../providerNames';
  import RenameProviderSheet from '../RenameProviderSheet.svelte';
  import { SettingsController } from '../settingsController.svelte';
  import type {
    AnalyticsTimePreset,
    AppSettings,
    BootstrapState,
    DashboardSection,
    UsageViewState,
  } from '../types';
  import { nextUpdateLabel, UpdateController } from '../updateController.svelte';
  import { automaticUpdateDelay, UPDATE_CHECK_INTERVAL_MS } from '../updateSchedule';
  import CapacityMonitorPane from './CapacityMonitorPane.svelte';
  import {
    buildCapacityServiceFilterOptions,
    resolveDashboardNavigation,
    triggerExportDownload,
    type DashboardTooltipData,
    type PrimaryDashboardModule,
  } from './dashboardHelpers';
  import OverviewPane from './OverviewPane.svelte';
  import SegmentedControl from './SegmentedControl.svelte';
  import ServicesPane from './ServicesPane.svelte';
  import SettingsPane from './SettingsPane.svelte';
  import TokenAnalyticsPane from './TokenAnalyticsPane.svelte';

  const appVersion = import.meta.env.APP_VERSION ?? '1.0.0';
  const emptyView: UsageViewState = { providers: {} };
  const initialNav = resolveDashboardNavigation(
    new URLSearchParams(window.location.search).get('section'),
  );

  let activeModule = $state<PrimaryDashboardModule>(initialNav.module);
  let selectedServiceFamilyId = $state<string | null>(initialNav.serviceProviderId ?? null);
  let usagePreset = $state<AnalyticsTimePreset>('30d');
  let exportingUsage = $state(false);
  let capacityFamilyFilter = $state<string>('all');
  let capacityDropdownOpen = $state(false);

  let viewState = $state<UsageViewState>(emptyView);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let refreshRevision = $state(0);
  let loadingBootstrap = $state(true);

  let bannerError = $state<string | null>(null);
  let toastMessage = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  let systemReducedMotion = $state(false);
  let systemPrefersDark = $state(true);
  let automaticUpdatesReady = $state(false);
  let isMaximized = $state(false);

  let customizationHistory = $state<AppSettings[]>([]);
  let customizationGestureStart: AppSettings | null = null;

  let renameTarget = $state<{
    id: string;
    kind: 'provider' | 'account';
    initialValue: string;
  } | null>(null);

  let tipState = $state<{ tip: DashboardTooltipData; x: number; y: number } | null>(null);
  let workspaceEl = $state<HTMLElement>();
  let navEl = $state<HTMLElement>();
  let navPillY = $state<number>(4);
  let navPillH = $state<number>(32);
  let panelHeightMode = $state<PanelHeightMode>('automatic');

  const platform = desktopPlatform();
  const settingsController = new SettingsController((message) => (bannerError = message));
  const settingsState = $derived(settingsController.state);
  const updates = new UpdateController();

  const reducedMotion = $derived(
    systemReducedMotion || Boolean(settingsState?.settings.reduceAnimations),
  );
  const effectiveTheme = $derived<'dark' | 'light'>(
    !settingsState || settingsState.settings.theme === 'system'
      ? systemPrefersDark
        ? 'dark'
        : 'light'
      : settingsState.settings.theme,
  );
  const density = $derived(settingsState?.settings.density ?? 'default');

  const providerStates = $derived(Object.values(viewState.providers));
  const anyRefreshing = $derived(providerStates.some((state) => state.refreshing));
  const lastFullRefresh = $derived(viewState.lastFullRefreshAt ?? undefined);
  const providerDisplayName = (id: string) =>
    catalog.displayName(id, settingsState?.settings.providerNames);

  const USAGE_PRESETS = [
    ['current5h', 'desk.usage.range5h'],
    ['today', 'desk.usage.rangeToday'],
    ['7d', 'desk.usage.range7d'],
    ['30d', 'desk.usage.range30d'],
    ['90d', 'desk.usage.range90d'],
    ['365d', 'desk.usage.range1y'],
  ] as const;

  const NAV_FALLBACK_OFFSETS: Record<PrimaryDashboardModule, number> = {
    quotas: 4,
    usage: 38,
    capacity: 72,
    services: 125,
    settings: 159,
  };

  const capacityFilterModel = $derived(
    settingsState
      ? buildCapacityServiceFilterOptions(settingsState.settings, catalog)
      : { options: [], totalAccounts: 0 },
  );

  const selectedCapacityOption = $derived(
    capacityFamilyFilter === 'all'
      ? null
      : (capacityFilterModel.options.find((opt) => opt.familyId === capacityFamilyFilter) ?? null),
  );

  $effect(() => {
    if (
      capacityFamilyFilter !== 'all' &&
      !capacityFilterModel.options.some((opt) => opt.familyId === capacityFamilyFilter)
    ) {
      capacityFamilyFilter = 'all';
    }
  });

  $effect(() => {
    const mod = activeModule;
    void i18n.locale;
    const activeBtn = navEl?.querySelector<HTMLElement>('.desk-nav-btn.on');
    if (activeBtn && activeBtn.offsetHeight > 0) {
      navPillY = activeBtn.offsetTop;
      navPillH = activeBtn.offsetHeight;
    } else {
      navPillY = NAV_FALLBACK_OFFSETS[mod];
      navPillH = 32;
    }
  });

  const usagePresetOptions = $derived(
    USAGE_PRESETS.map(([pKey, lblKey]) => ({ value: pKey, label: t(lblKey) })),
  );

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

  function moduleLabel(item: PrimaryDashboardModule): string {
    switch (item) {
      case 'quotas':
        return t('desk.nav.quotas');
      case 'usage':
        return t('desk.nav.usage');
      case 'capacity':
        return t('desk.nav.capacity');
      case 'services':
        return t('desk.nav.services');
      case 'settings':
        return t('desk.nav.settings');
    }
  }

  function navigateTo(module: PrimaryDashboardModule, serviceProviderId?: string) {
    activeModule = module;
    if (serviceProviderId) {
      selectedServiceFamilyId = serviceProviderId;
    }
    capacityDropdownOpen = false;
    tipState = null;
    if (workspaceEl) {
      if (typeof workspaceEl.scrollTo === 'function') workspaceEl.scrollTo({ top: 0 });
      else workspaceEl.scrollTop = 0;
    }
  }

  function applyExternalSection(section: DashboardSection | string) {
    const resolved = resolveDashboardNavigation(section);
    navigateTo(resolved.module, resolved.serviceProviderId);
  }

  function showToast(message: string) {
    toastMessage = message;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      toastMessage = null;
    }, 2200);
  }

  function showHoverTip(event: MouseEvent, tip: DashboardTooltipData | null) {
    if (!tip) {
      tipState = null;
      return;
    }
    const target = event.currentTarget as HTMLElement | null;
    if (!target) return;
    const rect = target.getBoundingClientRect();
    const estWidth = 190;
    const x = Math.max(
      10,
      Math.min(window.innerWidth - estWidth - 10, rect.left + rect.width / 2 - estWidth / 2),
    );
    const y = rect.top > 96 ? rect.top - 8 : rect.bottom + 8;
    tipState = { tip, x, y };
  }

  function hideHoverTip() {
    tipState = null;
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

  async function exportCurrentUsage() {
    if (exportingUsage) return;
    exportingUsage = true;
    try {
      const payload = await exportTokenAnalytics(
        {
          preset: usagePreset,
          customStartMs: null,
          customEndMs: null,
          families: [],
          accountIds: [],
          quotaPools: [],
          models: [],
          reasoningEfforts: [],
          includeUnattributed: true,
        },
        'csv',
      );
      triggerExportDownload(payload);
      showToast(t('desk.tokens.exportDone', { filename: payload.filename }));
    } catch (cause) {
      bannerError =
        typeof cause === 'string'
          ? translateBackendText(cause)
          : cause instanceof Error && cause.message
            ? translateBackendText(cause.message)
            : t('desk.tokens.exportFailed');
    } finally {
      exportingUsage = false;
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

  async function openLogFolder() {
    await openSystemLogFolder();
  }

  async function copyLogPath() {
    const path = await getLogPath();
    await navigator.clipboard.writeText(path);
    showToast(t('toast.logPathCopied'));
  }

  function openNotificationSettings() {
    void openSystemNotificationSettings().catch(() => {
      bannerError = t('error.notificationSettingsFailed');
    });
  }

  async function changePanelHeightMode(mode: PanelHeightMode) {
    panelHeightMode = mode;
    if (!('__TAURI_INTERNALS__' in window)) return;
    try {
      if (mode === 'automatic') await setPanelHeightAutomatic();
      else await setPanelHeightManual();
    } catch {
      bannerError = t('error.panelHeightModeFailed');
      void getPanelHeightMode()
        .then((m) => (panelHeightMode = m))
        .catch(() => undefined);
    }
  }

  async function resetAll() {
    try {
      await settingsController.runMutation((expectedSettingsRevision, expectedAccountRevision) =>
        resetAllSettings(expectedSettingsRevision, expectedAccountRevision),
      );
      showToast(t('toast.allSettingsRestored'));
    } catch {
      bannerError = t('error.settingsResetFailed');
    }
  }

  function openProviderLink(providerId: string, linkIndex: number) {
    void openProviderLinkCommand(providerId, linkIndex).catch(() => {});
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

  function isInteractiveDragChild(target: EventTarget | null): boolean {
    if (!(target instanceof Element)) return false;
    return (
      target.closest(
        'button, a, input, select, textarea, [role="button"], [role="tab"], [role="option"]',
      ) !== null
    );
  }

  function handleChromePointerDown(event: PointerEvent) {
    if (event.button !== 0 || isInteractiveDragChild(event.target)) return;
    if (!('__TAURI_INTERNALS__' in window)) return;
    if (event.detail === 2) {
      void toggleMaximizeWindow();
      return;
    }
    event.preventDefault();
    void getCurrentWindow()
      .startDragging()
      .catch(() => undefined);
  }

  function minimizeWindow() {
    if (!('__TAURI_INTERNALS__' in window)) return;
    void getCurrentWindow()
      .minimize()
      .catch(() => undefined);
  }

  async function toggleMaximizeWindow() {
    if (!('__TAURI_INTERNALS__' in window)) return;
    try {
      const win = getCurrentWindow();
      await win.toggleMaximize();
      isMaximized = await win.isMaximized();
    } catch {
      // ignore outside native window
    }
  }

  function closeDashboardWindow() {
    if (!('__TAURI_INTERNALS__' in window)) return;
    void getCurrentWindow()
      .close()
      .catch(() => undefined);
  }

  function handleGlobalKeydown(event: KeyboardEvent) {
    if (event.defaultPrevented || event.isComposing) return;
    if (event.key === 'Escape' && capacityDropdownOpen) {
      event.preventDefault();
      capacityDropdownOpen = false;
      return;
    }
    if (
      (event.ctrlKey || event.metaKey) &&
      event.key.toLowerCase() === 'r' &&
      !(event.target instanceof HTMLInputElement) &&
      !(event.target instanceof HTMLTextAreaElement)
    ) {
      event.preventDefault();
      void refreshAll();
    } else if (
      (event.ctrlKey || event.metaKey) &&
      event.key.toLowerCase() === 'z' &&
      !(event.target instanceof HTMLInputElement) &&
      !(event.target instanceof HTMLTextAreaElement)
    ) {
      event.preventDefault();
      undoCustomization();
    } else if ((event.ctrlKey || event.metaKey) && event.key === ',') {
      event.preventDefault();
      navigateTo('settings');
    }
  }

  onMount(() => {
    const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
    const darkQuery = window.matchMedia('(prefers-color-scheme: dark)');
    const syncMedia = () => {
      systemReducedMotion = motionQuery.matches;
      systemPrefersDark = darkQuery.matches;
    };
    syncMedia();
    motionQuery.addEventListener('change', syncMedia);
    darkQuery.addEventListener('change', syncMedia);

    const syncMaximized = () => {
      if (!('__TAURI_INTERNALS__' in window)) return;
      void getCurrentWindow()
        .isMaximized()
        .then((m) => (isMaximized = m))
        .catch(() => undefined);
    };
    syncMaximized();
    window.addEventListener('resize', syncMaximized);
    const preventContext = (event: MouseEvent) => event.preventDefault();
    window.addEventListener('contextmenu', preventContext);

    document.addEventListener('keydown', handleGlobalKeydown);
    const clock = window.setInterval(() => {
      now = Date.now();
    }, 30_000);

    const listeners = createListenerRegistry(() => {
      bannerError ??= t('error.eventBridgeUnavailable');
    });

    listeners.add(
      onUsageState((state) => {
        viewState = state;
        refreshRevision += 1;
      }),
    );
    listeners.add(
      onSettingsState((state) => {
        settingsController.acceptExternalState(state);
      }),
    );
    listeners.add(
      onCatalogState((nextCatalog) => {
        catalog = new ProviderCatalogIndex(nextCatalog);
      }),
    );
    listeners.add(
      onDashboardNavigate((section) => {
        applyExternalSection(section);
      }),
    );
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

    void getPanelHeightMode()
      .then((mode) => {
        panelHeightMode = mode;
      })
      .catch(() => undefined);

    void takePendingDashboardSection()
      .then((pending) => {
        if (pending) applyExternalSection(pending);
      })
      .catch(() => undefined);

    void getBootstrapState()
      .then((state) => {
        catalog = new ProviderCatalogIndex(state.catalog);
        viewState = state.usage;
        settingsController.setState(state.settings);
        automaticUpdatesReady = true;
        refreshRevision += 1;
      })
      .catch(() => {
        bannerError = t('error.backendUnavailable');
      })
      .finally(() => {
        loadingBootstrap = false;
      });

    return () => {
      document.removeEventListener('keydown', handleGlobalKeydown);
      window.removeEventListener('resize', syncMaximized);
      window.removeEventListener('contextmenu', preventContext);
      motionQuery.removeEventListener('change', syncMedia);
      darkQuery.removeEventListener('change', syncMedia);
      window.clearInterval(clock);
      if (toastTimer) clearTimeout(toastTimer);
      listeners.dispose();
    };
  });
  function handleWindowMouseDown(event: MouseEvent) {
    hideHoverTip();
    if (capacityDropdownOpen) {
      const target = event.target;
      if (!(target instanceof Element) || !target.closest('.desk-cap-dd')) {
        capacityDropdownOpen = false;
      }
    }
  }
</script>

<svelte:head>
  <title>OpenQuota</title>
  <meta name="color-scheme" content="light dark" />
</svelte:head>

<svelte:window onmousedown={handleWindowMouseDown} />

<main
  class="desk-win"
  class:desk-win--max={isMaximized}
  aria-label="OpenQuota"
  data-theme={effectiveTheme}
  data-density={density}
>
  <p id="reorder-instructions" class="sr-only">{t('app.reorderInstructions')}</p>

  <aside class="desk-side">
    <div class="desk-brand" role="presentation" onpointerdown={handleChromePointerDown}>
      <OpenQuotaMark size={18} />
      <span>OpenQuota</span>
    </div>

    <nav class="desk-nav" bind:this={navEl} aria-label="OpenQuota">
      <span
        class="desk-nav-pill"
        class:no-anim={reducedMotion}
        style={`height:${navPillH}px;transform:translateY(${navPillY}px)`}
        aria-hidden="true"
      ></span>

      <button
        type="button"
        class="desk-nav-btn"
        class:on={activeModule === 'quotas'}
        aria-current={activeModule === 'quotas' ? 'page' : undefined}
        onclick={() => navigateTo('quotas')}
      >
        <Icon name="nav-quotas" size={15} strokeWidth={1.9} />
        <span>{t('desk.nav.quotas')}</span>
      </button>

      <button
        type="button"
        class="desk-nav-btn"
        class:on={activeModule === 'usage'}
        aria-current={activeModule === 'usage' ? 'page' : undefined}
        onclick={() => navigateTo('usage')}
      >
        <Icon name="nav-usage" size={15} strokeWidth={1.9} />
        <span>{t('desk.nav.usage')}</span>
      </button>

      <button
        type="button"
        class="desk-nav-btn"
        class:on={activeModule === 'capacity'}
        aria-current={activeModule === 'capacity' ? 'page' : undefined}
        onclick={() => navigateTo('capacity')}
      >
        <Icon name="nav-capacity" size={15} strokeWidth={1.9} />
        <span>{t('desk.nav.capacity')}</span>
      </button>

      <div class="desk-nav-sep" role="separator"></div>

      <button
        type="button"
        class="desk-nav-btn"
        class:on={activeModule === 'services'}
        aria-current={activeModule === 'services' ? 'page' : undefined}
        onclick={() => navigateTo('services')}
      >
        <Icon name="sliders" size={15} strokeWidth={1.9} />
        <span>{t('desk.nav.services')}</span>
      </button>

      <button
        type="button"
        class="desk-nav-btn"
        class:on={activeModule === 'settings'}
        aria-current={activeModule === 'settings' ? 'page' : undefined}
        onclick={() => navigateTo('settings')}
      >
        <Icon name="gear" size={15} strokeWidth={1.9} />
        <span>{t('desk.nav.settings')}</span>
      </button>
    </nav>

    {#if settingsState}
      <button
        type="button"
        class="desk-refresh-btn"
        class:spin={anyRefreshing}
        disabled={anyRefreshing}
        aria-label={t('app.refreshAllUsage')}
        onclick={() => void refreshAll()}
      >
        <Icon name="refresh" size={13} strokeWidth={2} />
        <span>
          {anyRefreshing
            ? t('app.updating')
            : nextUpdateLabel(lastFullRefresh, now, settingsState.settings.refreshIntervalSeconds)}
        </span>
      </button>
    {/if}
  </aside>

  <section class="desk-main">
    <header class="desk-topbar" role="presentation" onpointerdown={handleChromePointerDown}>
      <h1>{moduleLabel(activeModule)}</h1>

      <div class="desk-top-r">
        {#if activeModule === 'usage'}
          <SegmentedControl
            options={usagePresetOptions}
            value={usagePreset}
            onChange={(val) => (usagePreset = val as AnalyticsTimePreset)}
            ariaLabel={t('desk.tokens.presetAria')}
            surface="card"
            {reducedMotion}
          />
          <button
            type="button"
            class="desk-icon-btn"
            disabled={exportingUsage}
            aria-label={t('desk.usage.export')}
            onclick={() => void exportCurrentUsage()}
          >
            <Icon name="download" size={14} strokeWidth={1.9} />
          </button>
        {:else if activeModule === 'capacity' && capacityFilterModel.options.length > 0}
          <div class="desk-cap-dd">
            <button
              type="button"
              class="desk-cap-trig"
              class:open={capacityDropdownOpen}
              aria-haspopup="listbox"
              aria-expanded={capacityDropdownOpen}
              onclick={() => (capacityDropdownOpen = !capacityDropdownOpen)}
            >
              {#if selectedCapacityOption}
                <ProviderIcon providerId={selectedCapacityOption.familyId} size={13.5} />
                <span>{selectedCapacityOption.familyName}</span>
                <small class="desk-cap-cnt"
                  >{t('desk.capacity.accountCountBadge', {
                    count: selectedCapacityOption.accountCount,
                  })}</small
                >
              {:else}
                <Icon name="layers" size={13.5} strokeWidth={1.9} />
                <span>{t('desk.capacity.filterAllServices')}</span>
                <small class="desk-cap-cnt"
                  >{t('desk.capacity.accountCountBadge', {
                    count: capacityFilterModel.totalAccounts,
                  })}</small
                >
              {/if}
              <span class="desk-cap-chev" class:open={capacityDropdownOpen}>
                <Icon name="chevron-down" size={11.5} strokeWidth={2.1} />
              </span>
            </button>

            {#if capacityDropdownOpen}
              <div
                class="desk-cap-menu"
                class:no-anim={reducedMotion}
                role="listbox"
                aria-label={t('desk.capacity.filterAllServices')}
              >
                <button
                  type="button"
                  role="option"
                  aria-selected={capacityFamilyFilter === 'all'}
                  class="desk-cap-opt"
                  class:on={capacityFamilyFilter === 'all'}
                  onclick={() => {
                    capacityFamilyFilter = 'all';
                    capacityDropdownOpen = false;
                  }}
                >
                  <Icon name="layers" size={14} strokeWidth={1.9} />
                  <span>{t('desk.capacity.filterAllServices')}</span>
                  <small
                    >{t('desk.capacity.accountCountBadge', {
                      count: capacityFilterModel.totalAccounts,
                    })}</small
                  >
                  <span class="desk-cap-chk" aria-hidden="true">
                    {#if capacityFamilyFilter === 'all'}
                      <Icon name="check" size={12.5} strokeWidth={2.3} />
                    {/if}
                  </span>
                </button>

                <div class="desk-cap-sep" role="separator"></div>

                {#each capacityFilterModel.options as opt (opt.familyId)}
                  <button
                    type="button"
                    role="option"
                    aria-selected={capacityFamilyFilter === opt.familyId}
                    class="desk-cap-opt"
                    class:on={capacityFamilyFilter === opt.familyId}
                    onclick={() => {
                      capacityFamilyFilter = opt.familyId;
                      capacityDropdownOpen = false;
                    }}
                  >
                    <ProviderIcon providerId={opt.familyId} size={14} />
                    <span>{opt.familyName}</span>
                    <small
                      >{t('desk.capacity.accountCountBadge', { count: opt.accountCount })}</small
                    >
                    <span class="desk-cap-chk" aria-hidden="true">
                      {#if capacityFamilyFilter === opt.familyId}
                        <Icon name="check" size={12.5} strokeWidth={2.3} />
                      {/if}
                    </span>
                  </button>
                {/each}
              </div>
            {/if}
          </div>
        {/if}
      </div>

      <div class="desk-wc" aria-label={t('app.windowControls')}>
        <button
          type="button"
          class="desk-wb"
          aria-label={t('desk.window.minimize')}
          onclick={minimizeWindow}
        >
          <Icon name="win-min" size={12} strokeWidth={1.8} />
        </button>
        <button
          type="button"
          class="desk-wb desk-wb--max"
          aria-label={isMaximized ? t('desk.window.restore') : t('desk.window.maximize')}
          onclick={() => void toggleMaximizeWindow()}
        >
          <span class="desk-wb-ic" class:active={!isMaximized} class:no-anim={reducedMotion}>
            <Icon name="win-max" size={11.5} strokeWidth={1.8} />
          </span>
          <span class="desk-wb-ic" class:active={isMaximized} class:no-anim={reducedMotion}>
            <Icon name="win-restore" size={11.5} strokeWidth={1.8} />
          </span>
        </button>
        <button
          type="button"
          class="desk-wb close"
          aria-label={t('app.closeOpenQuota')}
          onclick={closeDashboardWindow}
        >
          <Icon name="close" size={12.5} strokeWidth={1.9} />
        </button>
      </div>
    </header>

    {#if bannerError}
      <div class="desk-banner-err" role="alert">
        <Icon name="alert-circle" size={14} strokeWidth={2} />
        <span>{bannerError}</span>
        <button type="button" onclick={() => (bannerError = null)} aria-label={t('common.dismiss')}>
          <Icon name="close" size={12} strokeWidth={2} />
        </button>
      </div>
    {/if}

    {#if !settingsState}
      <div class="desk-scroll">
        {#if loadingBootstrap}
          <p class="empty-row">{t('app.loading')}</p>
        {/if}
      </div>
    {:else if activeModule === 'capacity'}
      <div class="desk-mod-fill" class:desk-mod-anim={!reducedMotion}>
        <CapacityMonitorPane
          {catalog}
          settings={settingsState.settings}
          {viewState}
          {refreshRevision}
          selectedFamily={capacityFamilyFilter}
          {reducedMotion}
          onHoverTip={showHoverTip}
          onLeaveTip={hideHoverTip}
        />
      </div>
    {:else if activeModule === 'services'}
      <div class="desk-mod-fill" class:desk-mod-anim={!reducedMotion}>
        <ServicesPane
          settings={settingsState.settings}
          {catalog}
          {viewState}
          renamableProviderIds={settingsState.renamableProviderIds}
          selectedFamilyId={selectedServiceFamilyId}
          onSelectFamily={(fid) => (selectedServiceFamilyId = fid)}
          onSaveSettings={saveSettings}
          onSaveCustomization={saveCustomization}
          onReorderStart={beginCustomizationGesture}
          onReorderEnd={endCustomizationGesture}
          onRenameProvider={openRenameProvider}
          onRenameAccount={openRenameAccount}
          onAccountAdded={handleAccountAdded}
          onAccountRemoved={handleAccountRemoved}
          onOpenProviderLink={openProviderLink}
          onShowToast={showToast}
          {reducedMotion}
        />
      </div>
    {:else if activeModule === 'settings'}
      <div class="desk-mod-fill" class:desk-mod-anim={!reducedMotion}>
        <SettingsPane
          settingsView={settingsState}
          {platform}
          {appVersion}
          {panelHeightMode}
          checkingUpdate={updates.checking}
          installingUpdate={updates.installing}
          updateStatus={updates.status}
          updateError={updates.error}
          {reducedMotion}
          onSaveSettings={saveSettings}
          onPanelHeightModeChange={(mode) => void changePanelHeightMode(mode)}
          onRequestNotifications={requestNotifications}
          onOpenNotificationSettings={openNotificationSettings}
          onCheckForUpdates={() => void checkForUpdates(true)}
          onInstallUpdate={() => updates.install()}
          onOpenUpdatePage={() => updates.openDownloadPage()}
          onCopyLogPath={copyLogPath}
          onOpenLogFolder={openLogFolder}
          onResetAllSettings={resetAll}
          onShowToast={showToast}
          onHistoryCleared={() => (refreshRevision += 1)}
        />
      </div>
    {:else}
      <div class="desk-scroll" bind:this={workspaceEl} onscroll={hideHoverTip}>
        {#key activeModule}
          <div class="desk-mod-stack" class:desk-mod-anim={!reducedMotion}>
            {#if activeModule === 'quotas'}
              <OverviewPane
                {viewState}
                {catalog}
                settings={settingsState.settings}
                {now}
                {reducedMotion}
                onSaveSettings={saveSettings}
                onSaveCustomization={saveCustomization}
                onReorderStart={beginCustomizationGesture}
                onReorderEnd={endCustomizationGesture}
                onToggleUsageDisplay={toggleUsageDisplay}
                onToggleResetDisplay={toggleResetDisplay}
                onOpenProviderLink={openProviderLink}
                onRefreshAccount={(id) => void refreshAccount(id)}
                onNavigateServices={(fid) => navigateTo('services', fid)}
                onHoverTip={showHoverTip}
                onLeaveTip={hideHoverTip}
              />
            {:else}
              <TokenAnalyticsPane
                {catalog}
                settings={settingsState.settings}
                preset={usagePreset}
                {refreshRevision}
                {reducedMotion}
                onHoverTip={showHoverTip}
                onLeaveTip={hideHoverTip}
              />
            {/if}
          </div>
        {/key}
      </div>
    {/if}
  </section>

  {#if toastMessage}
    <div class="desk-toast" role="status">
      <Icon name="check" size={14} strokeWidth={2.3} />
      <span>{toastMessage}</span>
    </div>
  {/if}

  {#if tipState}
    <div
      class="desk-tip"
      class:dark={effectiveTheme === 'dark'}
      class:light={effectiveTheme === 'light'}
      style={`left:${tipState.x}px;top:${tipState.y}px;transform:translateY(-100%)`}
    >
      <div class="desk-tip-th">{tipState.tip.title}</div>
      {#if tipState.tip.rows && tipState.tip.rows.length > 0}
        {#each tipState.tip.rows as row, idx (idx)}
          <div class="desk-tip-tr">
            <span>{row.label}</span>
            {#if row.value !== undefined}
              <b>{row.value}</b>
            {/if}
          </div>
        {/each}
      {/if}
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
</main>

<style>
  .desk-win[data-theme='dark'] {
    --desk-tray: #141417;
    --desk-sidebar: #0f0f12;
    --desk-card: #1c1c20;
    --desk-card-hover: #222227;
    --desk-drawer: rgba(255, 255, 255, 0.02);
    --desk-subcard: #232329;
    --desk-elevated: #28282f;
    --desk-ok: #30d158;
    --desk-pace-tick: #a1a1aa;
    --desk-nav-active: rgba(244, 244, 245, 0.088);
    --desk-seg-bg: rgba(244, 244, 245, 0.06);
    --desk-k1: #2997ff;
    --desk-k2: #6366f1;
    --desk-k3: #f59e0b;
    --desk-k4: #30d158;
    --tray: #141417;
    --card: #1c1c20;
    --card-hover: #222227;
  }

  .desk-win[data-theme='light'] {
    --desk-tray: #ffffff;
    --desk-sidebar: #f6f6f8;
    --desk-card: #f4f4f6;
    --desk-card-hover: #ececf0;
    --desk-drawer: rgba(23, 23, 25, 0.024);
    --desk-subcard: #ffffff;
    --desk-elevated: #ffffff;
    --desk-ok: #16a34a;
    --desk-pace-tick: #71717a;
    --desk-nav-active: rgba(23, 23, 25, 0.075);
    --desk-seg-bg: rgba(23, 23, 25, 0.055);
    --desk-k1: #1689ef;
    --desk-k2: #6366f1;
    --desk-k3: #d97706;
    --desk-k4: #16a34a;
    --tray: #ffffff;
    --card: #f4f4f6;
    --card-hover: #ececf0;
  }

  .desk-win[data-density='compact'] {
    --desk-sec-gap: 10px;
  }

  .desk-win[data-density='default'] {
    --desk-sec-gap: 14px;
  }

  .desk-win {
    position: relative;
    display: grid;
    width: 100%;
    height: 100%;
    grid-template-columns: 164px minmax(0, 1fr);
    overflow: hidden;
    border-radius: 12px;
    box-shadow: inset 0 0 0 1px var(--separator);
    color: var(--text);
    background: var(--desk-tray);
    font-size: 12px;
    user-select: none;
  }

  .desk-win--max {
    border-radius: 0;
    box-shadow: none;
  }

  .desk-side {
    display: flex;
    flex-direction: column;
    padding: 0 10px 10px;
    border-right: 1px solid var(--separator);
    background: var(--desk-sidebar);
  }

  .desk-brand {
    display: flex;
    height: 46px;
    align-items: center;
    gap: 9px;
    padding: 0 10px;
    font-size: 13.5px;
    font-weight: 600;
    letter-spacing: -0.01em;
    cursor: default;
  }

  .desk-nav {
    position: relative;
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding-top: 4px;
  }

  .desk-nav-pill {
    position: absolute;
    top: 0;
    right: 0;
    left: 0;
    border-radius: 7px;
    background: var(--desk-nav-active);
    pointer-events: none;
    transition:
      transform 240ms cubic-bezier(0.22, 1, 0.36, 1),
      height 180ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .desk-nav-pill.no-anim {
    transition: none;
  }

  .desk-nav-btn {
    position: relative;
    z-index: 1;
    display: flex;
    width: 100%;
    height: 32px;
    align-items: center;
    gap: 9px;
    padding: 0 10px;
    border: 0;
    border-radius: 7px;
    color: var(--secondary);
    background: transparent;
    font-size: 12.5px;
    font-weight: 500;
    text-align: left;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      color 120ms ease;
  }

  .desk-nav-btn:hover:not(.on) {
    color: var(--text);
    background: var(--button-hover);
  }

  .desk-nav-btn.on {
    color: var(--text);
    font-weight: 600;
  }

  .desk-nav-btn.on :global(svg) {
    color: var(--meter-fill);
  }

  .desk-nav-sep {
    height: 1px;
    margin: 8px 10px;
    background: var(--separator);
  }

  .desk-refresh-btn {
    display: flex;
    width: 100%;
    height: 30px;
    align-items: center;
    gap: 9px;
    margin-top: auto;
    padding: 0 10px;
    border: 0;
    border-radius: 7px;
    color: var(--secondary);
    background: transparent;
    font-size: 11px;
    cursor: pointer;
  }

  .desk-refresh-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--button-hover);
  }

  .desk-refresh-btn:disabled {
    cursor: default;
  }

  @keyframes desk-spin {
    to {
      transform: rotate(360deg);
    }
  }

  .desk-refresh-btn.spin :global(svg) {
    animation: desk-spin 720ms linear infinite;
  }

  .desk-main {
    position: relative;
    display: flex;
    min-width: 0;
    min-height: 0;
    flex-direction: column;
  }

  .desk-topbar {
    display: flex;
    height: 46px;
    flex-shrink: 0;
    align-items: center;
    gap: 12px;
    padding: 0 8px 0 24px;
    border-bottom: 1px solid var(--separator);
  }

  .desk-topbar h1 {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
  }

  .desk-top-r {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-left: auto;
  }

  .desk-cap-dd {
    position: relative;
  }

  .desk-cap-trig {
    display: inline-flex;
    height: 26px;
    align-items: center;
    gap: 6px;
    padding: 0 8.5px;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--text);
    background: var(--desk-card);
    font: inherit;
    font-size: 11.5px;
    font-weight: 550;
    cursor: pointer;
    transition:
      background-color 120ms ease,
      border-color 120ms ease;
  }

  .desk-cap-trig:hover,
  .desk-cap-trig.open {
    background: var(--desk-card-hover);
  }

  .desk-cap-cnt {
    color: var(--tertiary);
    font-size: 10.5px;
    font-weight: 450;
    font-variant-numeric: tabular-nums;
  }

  .desk-cap-chev {
    display: inline-flex;
    margin-left: 1px;
    color: var(--tertiary);
    transition: transform 200ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .desk-cap-chev.open {
    transform: rotate(-180deg);
  }

  @keyframes desk-pop-in {
    from {
      opacity: 0;
      transform: translateY(-4px) scale(0.98);
    }
    to {
      opacity: 1;
      transform: translateY(0) scale(1);
    }
  }

  .desk-cap-menu {
    position: absolute;
    top: calc(100% + 5px);
    right: 0;
    z-index: 920;
    display: flex;
    min-width: 196px;
    flex-direction: column;
    gap: 1px;
    padding: 4px;
    border: 1px solid var(--separator);
    border-radius: 10px;
    background: var(--desk-elevated);
    box-shadow:
      0 12px 28px rgba(0, 0, 0, 0.28),
      0 2px 6px rgba(0, 0, 0, 0.12);
    transform-origin: top right;
    animation: desk-pop-in 140ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .desk-cap-menu.no-anim {
    animation: none;
  }

  .desk-cap-sep {
    height: 1px;
    margin: 3px 6px;
    background: var(--separator);
  }

  .desk-cap-opt {
    display: flex;
    width: 100%;
    height: 29px;
    align-items: center;
    gap: 7px;
    padding: 0 8px;
    border: 0;
    border-radius: 7px;
    color: var(--text);
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    text-align: left;
    cursor: pointer;
    transition: background-color 110ms ease;
  }

  .desk-cap-opt:hover {
    background: var(--button-hover);
  }

  .desk-cap-opt.on {
    font-weight: 600;
  }

  .desk-cap-opt > span:first-of-type {
    min-width: 0;
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .desk-cap-opt > small {
    flex-shrink: 0;
    color: var(--tertiary);
    font-size: 10.5px;
    font-variant-numeric: tabular-nums;
  }

  .desk-cap-chk {
    display: inline-grid;
    width: 14px;
    flex-shrink: 0;
    color: var(--meter-fill);
    place-items: center;
  }

  .desk-icon-btn {
    display: inline-grid;
    width: 26px;
    height: 26px;
    padding: 0;
    border: 1px solid var(--separator);
    border-radius: 7px;
    color: var(--secondary);
    background: var(--desk-card);
    cursor: pointer;
    place-items: center;
    transition:
      color 120ms ease,
      background-color 120ms ease;
  }

  .desk-icon-btn:hover:not(:disabled) {
    color: var(--text);
    background: var(--desk-card-hover);
  }

  .desk-wc {
    display: flex;
    gap: 2px;
    margin-left: 8px;
  }

  .desk-wb {
    display: grid;
    width: 34px;
    height: 28px;
    padding: 0;
    border: 0;
    border-radius: 6px;
    color: var(--secondary);
    background: transparent;
    cursor: pointer;
    place-items: center;
  }

  .desk-wb--max {
    position: relative;
  }

  .desk-wb-ic {
    grid-area: 1 / 1;
    display: grid;
    opacity: 0;
    transform: scale(0.78);
    place-items: center;
    transition:
      opacity 160ms cubic-bezier(0.22, 1, 0.36, 1),
      transform 160ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .desk-wb-ic.active {
    opacity: 1;
    transform: scale(1);
  }

  .desk-wb-ic.no-anim {
    transition: none;
  }

  .desk-wb:hover {
    color: var(--text);
    background: var(--button-hover);
  }

  .desk-wb.close:hover {
    color: #fff;
    background: #e81123;
  }

  .desk-banner-err {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 10px 24px 0;
    padding: 8px 12px;
    border: 1px solid var(--error-border);
    border-radius: 9px;
    color: var(--error);
    background: var(--error-bg);
    font-size: 11.5px;
  }

  .desk-banner-err button {
    display: grid;
    width: 20px;
    height: 20px;
    margin-left: auto;
    padding: 0;
    border: 0;
    border-radius: 5px;
    color: inherit;
    background: transparent;
    cursor: pointer;
    place-items: center;
  }

  .desk-scroll {
    display: flex;
    min-height: 0;
    flex: 1;
    flex-direction: column;
    gap: var(--desk-sec-gap, 14px);
    padding: 16px 24px 24px;
    overflow-y: auto;
  }

  .desk-mod-stack {
    display: flex;
    flex-direction: column;
    gap: var(--desk-sec-gap, 14px);
  }

  .desk-mod-fill {
    display: flex;
    min-height: 0;
    flex: 1;
    flex-direction: column;
  }

  @keyframes desk-mod-in {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
    to {
      opacity: 1;
      transform: none;
    }
  }

  .desk-mod-anim {
    animation: desk-mod-in 160ms cubic-bezier(0.22, 1, 0.36, 1) both;
  }

  .desk-win :global(*::-webkit-scrollbar) {
    width: 6px;
    height: 6px;
  }

  .desk-win :global(*::-webkit-scrollbar-thumb) {
    border-radius: 99px;
    background: var(--separator);
  }

  .desk-toast {
    position: fixed;
    right: 22px;
    bottom: 20px;
    z-index: 900;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 12px;
    border: 1px solid var(--separator);
    border-radius: 999px;
    color: var(--text);
    background: var(--desk-elevated);
    box-shadow: 0 10px 28px rgba(0, 0, 0, 0.3);
    font-size: 11.5px;
  }

  .desk-toast :global(svg) {
    color: var(--desk-ok);
  }

  .desk-tip {
    position: fixed;
    z-index: 1000;
    max-width: 240px;
    padding: 6px 9px;
    border-radius: 8px;
    font-size: 11px;
    line-height: 1.55;
    pointer-events: none;
  }

  .desk-tip.dark {
    color: #f4f4f5;
    background: #24242b;
    box-shadow:
      0 10px 28px rgba(0, 0, 0, 0.5),
      0 0 0 1px rgba(255, 255, 255, 0.1);
  }

  .desk-tip.light {
    color: #171719;
    background: #ffffff;
    box-shadow:
      0 10px 28px rgba(15, 23, 42, 0.16),
      0 0 0 1px rgba(23, 23, 25, 0.1);
  }

  .desk-tip-th {
    margin-bottom: 2px;
    font-weight: 600;
  }

  .desk-tip-tr {
    display: flex;
    justify-content: space-between;
    gap: 14px;
  }
</style>
