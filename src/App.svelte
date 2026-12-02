<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import {
    beginPanelResize,
    dismissMainWindow,
    getBootstrapState,
    getPanelHeightMode,
    getPanelResizeEdge,
    lockPanelResizeAxis,
    onCatalogState,
    onMainWindowHidden,
    onMainWindowMoved,
    onOpenScreen,
    onPanelHeightModeChanged,
    onSettingsState,
    onUpdateProgress,
    onUsageState,
    openDashboardWindow,
    openProviderLink as openProviderLinkCommand,
    quitApplication,
    refreshProviderUsage,
    refreshUsage,
    setPanelHeightAutomatic,
    setPanelHeightManual,
    type PanelHeightMode,
    type PanelResizeEdge,
  } from './lib/backend';
  import { restoreCustomization } from './lib/customizationHistory';
  import Dashboard from './lib/Dashboard.svelte';
  import Icon from './lib/Icon.svelte';
  import { i18n, t } from './lib/i18n.svelte';
  import { createListenerRegistry } from './lib/listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from './lib/metrics';
  import OpenQuotaMark from './lib/OpenQuotaMark.svelte';
  import { desktopPlatform } from './lib/platform';
  import { accountCustomName, withAccountName, withProviderName } from './lib/providerNames';
  import RenameProviderSheet from './lib/RenameProviderSheet.svelte';
  import { SettingsController } from './lib/settingsController.svelte';
  import type { AppSettings, DashboardSection, UsageViewState } from './lib/types';
  import { nextUpdateLabel, UpdateController } from './lib/updateController.svelte';
  import { automaticUpdateDelay, UPDATE_CHECK_INTERVAL_MS } from './lib/updateSchedule';
  import { createWindowController } from './lib/windowController';

  const emptyView: UsageViewState = { providers: {} };

  let viewState = $state<UsageViewState>(emptyView);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let settingsError = $state<string | null>(null);
  let automaticUpdatesReady = $state(false);
  let systemReducedMotion = $state(false);
  let customizationHistory = $state<AppSettings[]>([]);
  let customizationGestureStart: AppSettings | null = null;
  let reordering = $state(false);
  let confirmationMessage = $state<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  const providerStates = $derived(Object.values(viewState.providers));
  const anyRefreshing = $derived(providerStates.some((state) => state.refreshing));
  const lastFullRefresh = $derived(viewState.lastFullRefreshAt ?? undefined);
  const platform = desktopPlatform();
  const settingsController = new SettingsController((message) => (settingsError = message));
  const settingsState = $derived(settingsController.state);
  const reducedMotion = $derived(
    systemReducedMotion || Boolean(settingsState?.settings.reduceAnimations),
  );
  const floatingWindow = $derived(
    !!settingsState &&
      (!settingsState.trayAvailable || settingsState.settings.windowMode === 'floating'),
  );
  const standaloneWindow = $derived(!!settingsState && !settingsState.trayAvailable);
  const pinnedWindow = $derived(
    !!settingsState &&
      settingsState.trayAvailable &&
      settingsState.settings.windowMode === 'floating',
  );
  const miniHubEnabled = $derived(Boolean(settingsState?.settings.miniHubEnabled));
  const providerDisplayName = (id: string) =>
    catalog.displayName(id, settingsState?.settings.providerNames);
  const updates = new UpdateController();
  let resizeEdge = $state<PanelResizeEdge>(platform === 'windows' ? 'top' : 'bottom');
  const renderedResizeEdge = $derived(standaloneWindow ? 'bottom' : resizeEdge);
  let panelHeightMode = $state<PanelHeightMode>('automatic');
  let panelHeightModeRequest = 0;
  let panelHeightModeMutation: Promise<void> = Promise.resolve();
  let renameCard = $state<{
    id: string;
    kind: 'provider' | 'account';
    initialValue: string;
  } | null>(null);
  let lastResizeGripPointerAt = Number.NEGATIVE_INFINITY;
  let lastResizeGripHeight = 0;
  let panelResizeOperation: Promise<void> | null = null;

  const windowController = createWindowController({
    screen: () => 'dashboard',
    refreshing: () => anyRefreshing,
    reordering: () => reordering,
    automatic: () => panelHeightMode === 'automatic',
    reducedMotion: () => reducedMotion,
    onError: (message) => (settingsError = message),
  });

  $effect(() => {
    const root = document.documentElement;
    root.toggleAttribute('data-reduced-motion', reducedMotion);
    if (!settingsState) return;
    i18n.setPreference(settingsState.settings.language ?? 'system');
    root.lang = i18n.locale;
    if (settingsState.settings.theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = settingsState.settings.theme;
    root.dataset.density = settingsState.settings.density;
    root.style.setProperty('--panel-width', `${settingsState.settings.panelWidth ?? 320}px`);
  });

  $effect(() => {
    if (!automaticUpdatesReady || !settingsState?.settings.autoCheckUpdates) return;
    const delay = automaticUpdateDelay(settingsState.settings.lastUpdateCheckAt);
    let interval: ReturnType<typeof setInterval> | undefined;
    const timer = setTimeout(() => {
      void checkForUpdates();
      interval = setInterval(() => void checkForUpdates(), UPDATE_CHECK_INTERVAL_MS);
    }, delay);
    return () => {
      clearTimeout(timer);
      if (interval) clearInterval(interval);
    };
  });

  let previousRefreshing = false;
  $effect(() => {
    const refreshingNow = anyRefreshing;
    if (previousRefreshing && !refreshingNow) {
      scheduleWindowFit();
    }
    previousRefreshing = refreshingNow;
  });

  function scheduleWindowFit() {
    windowController.scheduleFit();
  }

  function requestImmediateWindowFit() {
    windowController.requestImmediateFit();
  }

  function beginContentMorph() {
    windowController.beginContentMorph();
  }

  function closeMainWindow() {
    resetTransientUi();
    void dismissMainWindow();
  }

  function resetTransientUi() {
    renameCard = null;
    confirmationMessage = null;
    const content = document.querySelector<HTMLElement>('.content');
    if (content && typeof content.scrollTo === 'function') content.scrollTo({ top: 0 });
    else if (content) content.scrollTop = 0;
  }

  function quitApp() {
    void quitApplication();
  }

  function openDesktopDashboard(section: DashboardSection = 'quotas') {
    void openDashboardWindow(section).catch(() => {
      settingsError = t('error.backendUnavailable');
    });
  }

  function saveSettings(next: AppSettings) {
    settingsError = null;
    const current = settingsState?.settings;
    const windowModeChanged = current?.windowMode !== next.windowMode;
    const panelWidthChanged = current?.panelWidth !== next.panelWidth;
    const providerStructureChanged =
      current?.providers.length !== next.providers.length ||
      Boolean(
        current?.providers.some((provider, index) => {
          const candidate = next.providers[index];
          return (
            !candidate ||
            provider.id !== candidate.id ||
            provider.enabled !== candidate.enabled ||
            provider.metrics !== candidate.metrics
          );
        }),
      );
    const dashboardLayoutChanged =
      current?.showTotalSpend !== next.showTotalSpend ||
      current?.density !== next.density ||
      providerStructureChanged;
    if (dashboardLayoutChanged) {
      windowController.invalidateDashboardHeight();
      beginContentMorph();
    }
    const standaloneChanged = !settingsState?.trayAvailable && windowModeChanged;
    if (standaloneChanged || panelWidthChanged) beginContentMorph();
    const save = settingsController.save(next);
    if (windowModeChanged) void save.finally(updatePanelResizeEdge);
    if (panelWidthChanged || dashboardLayoutChanged || standaloneChanged) {
      void save.finally(requestImmediateWindowFit);
    }
  }

  function toggleFloatingWindow() {
    const current = settingsState;
    if (!current?.trayAvailable) return;
    saveSettings({
      ...current.settings,
      windowMode: floatingWindow ? 'popup' : 'floating',
    });
  }

  function toggleMiniHub() {
    const current = settingsState;
    if (!current) return;
    saveSettings({
      ...current.settings,
      miniHubEnabled: !miniHubEnabled,
    });
  }

  function cloneSettings(value: AppSettings): AppSettings {
    return JSON.parse(JSON.stringify(value)) as AppSettings;
  }

  function showConfirmation(message: string) {
    confirmationMessage = message;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (confirmationMessage = null), 1800);
  }

  function saveCustomization(next: AppSettings) {
    const current = settingsState;
    if (!current) return;
    if (customizationGestureStart) {
      settingsController.setDraftSettings(next);
      settingsError = null;
      return;
    }
    customizationHistory = [...customizationHistory.slice(-19), cloneSettings(current.settings)];
    saveSettings(next);
  }

  function openRenameProvider(providerId: string) {
    const current = settingsState;
    if (!current) return;
    renameCard = {
      id: providerId,
      kind: 'provider',
      initialValue: current.settings.providerNames[providerId] ?? '',
    };
  }

  function openRenameAccount(accountId: string) {
    const current = settingsState;
    if (!current) return;
    renameCard = {
      id: accountId,
      kind: 'account',
      initialValue: accountCustomName(current.settings, accountId),
    };
  }

  async function closeRenameProvider() {
    const target = renameCard;
    renameCard = null;
    if (!target || target.kind !== 'provider') return;
    await tick();
    const provider = [...document.querySelectorAll<HTMLElement>('[data-provider-id]')].find(
      (element) => element.dataset.providerId === target.id,
    );
    provider?.querySelector<HTMLElement>('[data-reorder-touch-handle]')?.focus();
  }

  function renameProvider(name: string) {
    const current = settingsState;
    if (!current || !renameCard) return;
    const changed =
      renameCard.kind === 'account'
        ? withAccountName(current.settings, renameCard.id, name)
        : withProviderName(current.settings, renameCard.id, name);
    if (changed !== current.settings) saveSettings(changed);
    void closeRenameProvider();
  }

  function beginCustomizationGesture() {
    if (!settingsState) return;
    if (!customizationGestureStart) {
      customizationGestureStart = cloneSettings(settingsState.settings);
      settingsController.beginDraft();
    }
    reordering = true;
    scheduleWindowFit();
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
    reordering = false;
    if (start && moved && cancelled) settingsController.setDraftSettings(start);
    else if (start && moved) {
      customizationHistory = [...customizationHistory.slice(-19), start];
      saveSettings(final);
    }
    settingsController.endDraft();
    queueMicrotask(scheduleWindowFit);
  }

  function undoCustomization() {
    const current = settingsState;
    const previous = customizationHistory.at(-1);
    if (!current || !previous) return;
    customizationHistory = customizationHistory.slice(0, -1);
    saveSettings(restoreCustomization(current.settings, previous));
  }

  async function refresh() {
    if (anyRefreshing) return;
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
      settingsError = t('error.refreshFailed');
    }
  }

  async function refreshProvider(providerId: string) {
    const current = viewState.providers[providerId];
    if (!current || current.refreshing) return;
    viewState = {
      ...viewState,
      providers: {
        ...viewState.providers,
        [providerId]: { ...current, refreshing: true },
      },
    };
    try {
      viewState = await refreshProviderUsage(providerId);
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
      settingsError = t('error.providerRefreshFailed', { name: providerDisplayName(providerId) });
    }
  }

  function openProviderLink(providerId: string, linkIndex: number) {
    void openProviderLinkCommand(providerId, linkIndex).catch(() => {});
  }

  function ownsEnterKey(target: EventTarget | null) {
    if (!(target instanceof Element)) return false;
    return (
      target.closest(
        'button, a, input, select, textarea, summary, [contenteditable], [role="button"], [role="menuitem"], [role="option"], [role="combobox"]',
      ) !== null
    );
  }

  let pendingPinnedDragCleanup: (() => void) | null = null;
  function clearPendingPinnedDrag() {
    pendingPinnedDragCleanup?.();
    pendingPinnedDragCleanup = null;
  }

  function isInteractiveWindowDragTarget(target: Element) {
    return (
      target.closest(
        'button, a, input, select, textarea, summary, label, [role="button"], [role="tab"], [role="combobox"], [role="option"], [role="menuitem"], [role="separator"], [data-reorder-handle], [data-reorder-touch-handle], .provider-header--expandable, .sheet-card',
      ) !== null
    );
  }

  function startNativeWindowDrag(event?: Event) {
    if (!('__TAURI_INTERNALS__' in window)) return;
    event?.preventDefault();
    void getCurrentWindow()
      .startDragging()
      .then(() => {
        windowController.refreshMonitor();
        updatePanelResizeEdge();
      })
      .catch(() => (settingsError = t('error.windowMoveFailed')));
  }

  function handleWindowPointerDown(event: PointerEvent) {
    clearPendingPinnedDrag();
    if (
      event.target instanceof Element &&
      event.target.closest('.floating-chrome__drag') !== null
    ) {
      handleFloatingWindowPointerDown(event);
    } else if (
      pinnedWindow &&
      event.button === 0 &&
      event.target instanceof Element &&
      !reordering &&
      !isInteractiveWindowDragTarget(event.target)
    ) {
      if (event.target.closest('.footer, .screen-header') !== null) {
        startNativeWindowDrag(event);
      } else if (event.target.closest('.popover') !== null) {
        const startX = event.clientX;
        const startY = event.clientY;
        const onMove = (moveEvent: PointerEvent) => {
          if ((moveEvent.buttons & 1) === 0) {
            clearPendingPinnedDrag();
            return;
          }
          if (Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) >= 4) {
            clearPendingPinnedDrag();
            startNativeWindowDrag(moveEvent);
          }
        };
        const onEnd = () => clearPendingPinnedDrag();
        window.addEventListener('pointermove', onMove);
        window.addEventListener('pointerup', onEnd, { once: true });
        window.addEventListener('pointercancel', onEnd, { once: true });
        pendingPinnedDragCleanup = () => {
          window.removeEventListener('pointermove', onMove);
          window.removeEventListener('pointerup', onEnd);
          window.removeEventListener('pointercancel', onEnd);
        };
      }
    }
  }

  function updatePanelResizeEdge() {
    if (!('__TAURI_INTERNALS__' in window)) return;
    void getPanelResizeEdge()
      .then((edge) => (resizeEdge = edge))
      .catch(() => undefined);
  }

  function updatePanelHeightMode(forceFitIfAutomatic = false) {
    if (!('__TAURI_INTERNALS__' in window)) return;
    const request = ++panelHeightModeRequest;
    void getPanelHeightMode()
      .then((mode) => {
        if (request !== panelHeightModeRequest) return;
        const previous = panelHeightMode;
        panelHeightMode = mode;
        if (mode === 'automatic' && (forceFitIfAutomatic || previous !== 'automatic')) {
          requestImmediateWindowFit();
        }
      })
      .catch(() => undefined);
  }

  function acceptPanelHeightMode(mode: PanelHeightMode) {
    panelHeightModeRequest += 1;
    panelHeightMode = mode;
  }

  function handlePanelResizePointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    const pointerAt = event.timeStamp;
    const currentHeight = window.innerHeight;
    const heightUnchanged = Math.abs(currentHeight - lastResizeGripHeight) <= 2;
    const repeatedPress =
      heightUnchanged && (event.detail > 1 || pointerAt - lastResizeGripPointerAt <= 350);
    lastResizeGripPointerAt = repeatedPress ? Number.NEGATIVE_INFINITY : pointerAt;
    lastResizeGripHeight = currentHeight;
    if (repeatedPress) {
      const activeResize = panelResizeOperation;
      void (async () => {
        if (activeResize) await activeResize;
        await changePanelHeightMode('automatic');
      })();
      return;
    }
    const operation = (async () => {
      try {
        await panelHeightModeMutation;
        const edge = await beginPanelResize();
        resizeEdge = edge;
        await getCurrentWindow().startResizeDragging(edge === 'top' ? 'North' : 'South');
      } catch {
        settingsError = t('error.panelResizeFailed');
      } finally {
        await lockPanelResizeAxis().catch(() => undefined);
        updatePanelHeightMode();
      }
    })();
    panelResizeOperation = operation;
    void operation.finally(() => {
      if (panelResizeOperation === operation) panelResizeOperation = null;
    });
  }

  function handleFloatingWindowPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    startNativeWindowDrag(event);
  }

  async function changePanelHeightMode(mode: PanelHeightMode) {
    if (!('__TAURI_INTERNALS__' in window)) return;
    const request = ++panelHeightModeRequest;
    const operation = panelHeightModeMutation.then(() =>
      mode === 'automatic' ? setPanelHeightAutomatic() : setPanelHeightManual(),
    );
    panelHeightModeMutation = operation.catch(() => undefined);
    try {
      await operation;
      if (request === panelHeightModeRequest) updatePanelHeightMode(mode === 'automatic');
    } catch {
      if (request !== panelHeightModeRequest) return;
      settingsError = t('error.panelHeightModeFailed');
      updatePanelHeightMode();
    }
  }

  async function checkForUpdates(manual = false) {
    if (!settingsState) return;
    await updates.check(
      manual,
      (checkedAt) => {
        if (!settingsState) return;
        saveSettings({ ...settingsState.settings, lastUpdateCheckAt: checkedAt });
      },
      showConfirmation,
    );
  }

  onMount(() => {
    const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
    const updateMotionPreference = () => {
      systemReducedMotion = motionQuery.matches;
      scheduleWindowFit();
    };
    updateMotionPreference();
    motionQuery.addEventListener('change', updateMotionPreference);
    const refreshWindowState = () => {
      void settingsController.refreshIfIdle();
      windowController.refreshMonitor();
      updatePanelResizeEdge();
      updatePanelHeightMode();
      requestImmediateWindowFit();
    };
    windowController.refreshMonitor();
    updatePanelResizeEdge();
    updatePanelHeightMode();
    window.addEventListener('focus', refreshWindowState);

    const popover = document.querySelector<HTMLElement>('.popover');
    const resizeObserver =
      typeof ResizeObserver === 'undefined'
        ? null
        : new ResizeObserver(() => windowController.fitFromObserver());
    const observePanelParts = () => {
      resizeObserver?.disconnect();
      document
        .querySelectorAll<HTMLElement>('.floating-chrome, .screen-page, .footer, .notice')
        .forEach((element) => resizeObserver?.observe(element));
      scheduleWindowFit();
    };
    const mutationObserver = new MutationObserver(observePanelParts);
    if (popover) {
      mutationObserver.observe(popover, { childList: true, subtree: true, characterData: true });
    }
    observePanelParts();

    const handleKeydown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        closeMainWindow();
      } else if (event.key === 'Enter' && !ownsEnterKey(event.target)) {
        event.preventDefault();
        openDesktopDashboard('services');
      } else if ((event.ctrlKey || event.metaKey) && event.key === ',') {
        event.preventDefault();
        openDesktopDashboard('settings');
      } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'r') {
        event.preventDefault();
        void refresh();
      } else if (
        (event.ctrlKey || event.metaKey) &&
        event.key.toLowerCase() === 'z' &&
        !(event.target instanceof HTMLInputElement) &&
        !(event.target instanceof HTMLTextAreaElement)
      ) {
        event.preventDefault();
        undoCustomization();
      } else if (
        (event.ctrlKey || event.metaKey) &&
        event.key.toLowerCase() === 'q' &&
        !(event.target instanceof HTMLInputElement) &&
        !(event.target instanceof HTMLTextAreaElement)
      ) {
        event.preventDefault();
        quitApp();
      }
    };
    document.addEventListener('keydown', handleKeydown);
    const clock = window.setInterval(() => (now = Date.now()), 30_000);
    const listeners = createListenerRegistry(() => {
      settingsError ??= t('error.eventBridgeUnavailable');
    });
    listeners.add(onUsageState((state) => (viewState = state)));
    listeners.add(
      onSettingsState((state) => {
        settingsController.acceptExternalState(state);
      }),
    );
    listeners.add(
      onCatalogState((nextCatalog) => {
        catalog = new ProviderCatalogIndex(nextCatalog);
        scheduleWindowFit();
      }),
    );
    listeners.add(
      onOpenScreen((target) => {
        openDesktopDashboard(target === 'settings' ? 'settings' : 'services');
      }),
    );
    listeners.add(
      onMainWindowHidden(() => {
        resetTransientUi();
      }),
    );
    listeners.add(
      onMainWindowMoved(() => {
        windowController.refreshMonitor();
        updatePanelResizeEdge();
      }),
    );
    listeners.add(
      onPanelHeightModeChanged((mode) => {
        const previous = panelHeightMode;
        acceptPanelHeightMode(mode);
        if (mode === 'automatic' && previous !== 'automatic') {
          requestImmediateWindowFit();
        }
      }),
    );
    listeners.add(
      onUpdateProgress((progress) => {
        updates.setProgress(progress);
      }),
    );
    void getBootstrapState()
      .then((state) => {
        catalog = new ProviderCatalogIndex(state.catalog);
        viewState = state.usage;
        settingsController.setState(state.settings);
        automaticUpdatesReady = true;
        requestImmediateWindowFit();
      })
      .catch(() => (settingsError = t('error.backendUnavailable')));
    return () => {
      clearPendingPinnedDrag();
      document.removeEventListener('keydown', handleKeydown);
      window.clearInterval(clock);
      windowController.dispose();
      motionQuery.removeEventListener('change', updateMotionPreference);
      window.removeEventListener('focus', refreshWindowState);
      document.documentElement.removeAttribute('data-reduced-motion');
      mutationObserver.disconnect();
      resizeObserver?.disconnect();
      listeners.dispose();
    };
  });
</script>

<svelte:head><meta name="color-scheme" content="light dark" /></svelte:head>
<svelte:window onpointerdown={handleWindowPointerDown} />

<main
  class="popover"
  class:popover--floating={standaloneWindow}
  class:popover--pinned={pinnedWindow}
  class:popover--macos={standaloneWindow && platform === 'macos'}
  aria-label={t('app.dashboardLabel')}
  oncontextmenu={(event) => event.preventDefault()}
>
  <p id="reorder-instructions" class="sr-only">
    {t('app.reorderInstructions')}
  </p>
  {#if renderedResizeEdge === 'top'}
    <div
      class="panel-resize-dragger panel-resize-dragger--top"
      role="separator"
      aria-label={t('app.resizePanelHeight')}
      aria-orientation="horizontal"
      onpointerdown={handlePanelResizePointerDown}
    ></div>
  {/if}
  {#if standaloneWindow}
    <header class="floating-chrome" aria-label={t('app.windowControls')}>
      <div class="floating-chrome__drag">
        <OpenQuotaMark size={14} />
        <span>OpenQuota</span>
      </div>
      <button
        class="floating-chrome__close"
        type="button"
        aria-label={settingsState?.trayAvailable ? t('app.hideOpenQuota') : t('app.closeOpenQuota')}
        onclick={closeMainWindow}
      >
        <Icon name="close" size={12} strokeWidth={2.1} />
      </button>
    </header>
  {/if}
  {#if settingsState}
    <div class="content">
      {#if settingsError}<div class="ui-callout ui-callout--error app-top-alert" role="alert">
          <span class="ui-callout__icon" aria-hidden="true"
            ><Icon name="alert-circle" size={14} strokeWidth={2} /></span
          >
          <span class="ui-callout__body"><strong>{settingsError}</strong></span>
        </div>{/if}
      <div class="screen-stage">
        <div class="screen-page" data-screen="dashboard">
          <Dashboard
            {viewState}
            {catalog}
            renamableProviderIds={settingsState.renamableProviderIds}
            settings={settingsState.settings}
            {now}
            onSettingsChange={saveSettings}
            onCustomizationChange={saveCustomization}
            onReorderStart={beginCustomizationGesture}
            onReorderEnd={endCustomizationGesture}
            onCustomize={() => openDesktopDashboard('services')}
            onOpenProviderCustomize={(id) => openDesktopDashboard(`services:${id}`)}
            onRenameProvider={openRenameProvider}
            onRenameAccount={openRenameAccount}
            onRefresh={refreshProvider}
            onOpenProviderLink={openProviderLink}
            onContentMorph={beginContentMorph}
            {reducedMotion}
            updateStatus={updates.status}
            installingUpdate={updates.installing}
            updateProgress={updates.progress}
            updateError={updates.error}
            onInstallUpdate={() => updates.install()}
            onOpenUpdatePage={() => updates.openDownloadPage()}
          />
        </div>
      </div>
    </div>

    <footer class="footer">
      <button
        class="identity"
        class:identity--refreshing={anyRefreshing}
        type="button"
        onclick={refresh}
        disabled={anyRefreshing}
        aria-label={t('app.refreshAllUsage')}
      >
        <Icon name="refresh" size={13} strokeWidth={2} />
        <span
          >{anyRefreshing
            ? t('app.updating')
            : nextUpdateLabel(
                lastFullRefresh,
                now,
                settingsState.settings.refreshIntervalSeconds,
              )}</span
        >
      </button>
      <div class="footer-actions">
        {#if panelHeightMode === 'manual'}
          <button
            class="window-mode-toggle window-mode-toggle--auto-height"
            type="button"
            aria-label={t('app.restoreAutomaticHeight')}
            data-tooltip={t('app.restoreAutomaticHeight')}
            onclick={() => void changePanelHeightMode('automatic')}
          >
            <Icon name="auto-height" size={14} strokeWidth={1.9} />
          </button>
        {/if}
        {#if settingsState.trayAvailable}
          <button
            class="window-mode-toggle"
            class:window-mode-toggle--active={floatingWindow}
            type="button"
            aria-label={floatingWindow ? t('app.returnToTrayPopup') : t('app.keepWindowOpen')}
            aria-pressed={floatingWindow}
            data-tooltip={floatingWindow ? t('app.returnToTrayPopup') : t('app.keepWindowOpen')}
            onclick={toggleFloatingWindow}
          >
            <Icon name={floatingWindow ? 'pin-filled' : 'pin'} size={14} strokeWidth={1.9} />
          </button>
          {#if platform === 'windows'}
            <button
              class="window-mode-toggle"
              class:window-mode-toggle--active={miniHubEnabled}
              type="button"
              aria-label={miniHubEnabled ? t('app.disableMiniHub') : t('app.enableMiniHub')}
              aria-pressed={miniHubEnabled}
              data-tooltip={miniHubEnabled ? t('app.disableMiniHub') : t('app.enableMiniHub')}
              onclick={toggleMiniHub}
            >
              <Icon name="minihub" size={14} strokeWidth={1.9} />
            </button>
          {/if}
        {/if}
        <button
          class="window-mode-toggle"
          type="button"
          aria-label={t('app.openDashboard')}
          data-tooltip={t('app.openDashboard')}
          onclick={() => openDesktopDashboard('quotas')}
        >
          <Icon name="app-window" size={14} strokeWidth={1.9} />
        </button>
      </div>
    </footer>

    {#if confirmationMessage}
      <div class="transient-pill" role="status">
        <Icon name="check" size={15} strokeWidth={2.4} />{confirmationMessage}
      </div>
    {/if}

    {#if renameCard}
      <RenameProviderSheet
        initialValue={renameCard.initialValue}
        title={renameCard.kind === 'account' ? t('rename.accountTitle') : t('rename.title')}
        onRename={renameProvider}
        onCancel={() => void closeRenameProvider()}
      />
    {/if}
  {:else}
    <div class="content">
      {#if settingsError}
        <div class="ui-callout ui-callout--error app-top-alert" role="alert">
          <span class="ui-callout__icon" aria-hidden="true"
            ><Icon name="alert-circle" size={14} strokeWidth={2} /></span
          >
          <span class="ui-callout__body"><strong>{settingsError}</strong></span>
        </div>
      {:else}
        <p class="empty-row">{t('app.loading')}</p>
      {/if}
    </div>
  {/if}
  {#if renderedResizeEdge === 'bottom'}
    <div
      class="panel-resize-dragger panel-resize-dragger--bottom"
      role="separator"
      aria-label={t('app.resizePanelHeight')}
      aria-orientation="horizontal"
      onpointerdown={handlePanelResizePointerDown}
    ></div>
  {/if}
</main>

<style>
  :global {
    .popover {
      position: relative;
      display: flex;
      width: 100%;
      height: 100%;
      min-width: 0;
      max-width: var(--panel-width, 320px);
      flex-direction: column;
      overflow: hidden;
      color: var(--text);
      background: var(--tray);
      isolation: isolate;
      user-select: none;
    }

    .floating-chrome {
      position: relative;
      z-index: 30;
      display: grid;
      width: 100%;
      height: 32px;
      flex: 0 0 32px;
      grid-template-columns: 32px 1fr 32px;
      align-items: center;
      border-bottom: 1px solid var(--separator);
      background: color-mix(in srgb, var(--text) 3%, var(--tray));
    }

    .floating-chrome__drag {
      grid-row: 1;
      grid-column: 1 / -1;
      display: flex;
      height: 100%;
      align-items: center;
      justify-content: center;
      gap: 6px;
      color: var(--secondary);
      cursor: grab;
      font-size: 11px;
      font-weight: 600;
      letter-spacing: 0.01em;
      touch-action: none;
    }

    .floating-chrome__drag:active {
      cursor: grabbing;
    }

    .floating-chrome__drag > * {
      pointer-events: none;
    }

    .floating-chrome__close {
      position: relative;
      z-index: 1;
      display: grid;
      width: 24px;
      height: 24px;
      grid-row: 1;
      grid-column: 3;
      align-items: center;
      justify-self: center;
      padding: 0;
      border: 0;
      border-radius: 7px;
      color: var(--secondary);
      background: transparent;
      cursor: default;
      place-items: center;
      transition:
        color 120ms ease,
        background-color 120ms ease,
        transform 80ms ease;
    }

    .popover--macos .floating-chrome__close {
      grid-column: 1;
    }

    .floating-chrome__close:hover {
      color: var(--text);
      background: color-mix(in srgb, var(--text) 9%, transparent);
    }

    .floating-chrome__close:active {
      transform: scale(0.92);
    }

    .floating-chrome__close:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 55%, transparent);
      outline-offset: -1px;
    }

    .panel-resize-dragger {
      position: relative;
      z-index: 20;
      display: grid;
      width: 100%;
      height: 10px;
      flex: 0 0 10px;
      cursor: ns-resize;
      touch-action: none;
      place-items: center;
    }

    .panel-resize-dragger::after {
      width: 36px;
      height: 4px;
      border-radius: 999px;
      background: var(--separator);
      content: '';
      transition:
        width 120ms ease,
        background-color 120ms ease;
    }

    .panel-resize-dragger:hover::after {
      width: 42px;
      background: var(--tertiary);
    }

    .panel-resize-dragger--top {
      box-shadow: var(--chrome-edge-shadow-top);
    }

    .panel-resize-dragger--bottom {
      box-shadow: var(--chrome-edge-shadow-bottom);
    }

    .content {
      flex: 1;
      min-height: 0;
      padding: 8px 14px 12px;
      overflow-y: auto;
      scrollbar-width: none;
      overflow-x: hidden;
    }

    .content::-webkit-scrollbar {
      width: 0;
      height: 0;
    }

    :root[data-density='compact'] .content {
      padding: 5px 12px 8px;
    }

    .screen-stage {
      display: grid;
      width: 100%;
      min-width: 0;
      min-height: 0;
      overflow: clip;
      background: var(--tray);
    }

    .screen-page {
      width: 100%;
      min-width: 0;
      min-height: 0;
      grid-area: 1 / 1;
      align-self: start;
      transform-origin: 50% 45%;
    }

    .app-top-bar {
      position: relative;
      top: auto;
      z-index: 10;
      width: 100%;
      min-height: 44px;
      flex: 0 0 44px;
      margin: 0;
      padding: 0 14px;
    }

    .footer {
      display: flex;
      flex: 0 0 auto;
      min-height: 48px;
      align-items: center;
      gap: 12px;
      padding: 10px 14px;
      border-top: 0;
      background: var(--tray);
      box-shadow: var(--chrome-edge-shadow-bottom);
    }

    :root[data-density='compact'] .footer {
      min-height: 40px;
      padding: 6px 12px;
    }

    .identity {
      display: inline-flex;
      align-items: center;
      gap: 6px;
      margin-left: -5px;
      padding: 4px 6px;
      border: 0;
      border-radius: 7px;
      color: var(--secondary);
      background: transparent;
      font-size: 11px;
      line-height: 14px;
      text-align: left;
      cursor: pointer;
      transition:
        color 120ms ease,
        background-color 120ms ease;
    }

    .identity:hover:not(:disabled) {
      color: var(--text);
      background: var(--button-hover);
    }

    .identity:disabled {
      cursor: default;
    }

    @keyframes tray-refresh-spin {
      to {
        transform: rotate(360deg);
      }
    }

    .identity--refreshing .symbol-icon {
      animation: tray-refresh-spin 720ms linear infinite;
    }

    .footer-actions {
      display: flex;
      align-items: center;
      gap: 6px;
      margin-left: auto;
    }

    .window-mode-toggle {
      display: grid;
      width: 26px;
      height: 26px;
      padding: 0;
      border: 0;
      border-radius: 8px;
      color: var(--secondary);
      background: transparent;
      cursor: pointer;
      place-items: center;
      transition:
        color 120ms ease,
        background-color 120ms ease,
        transform 80ms ease;
    }

    .window-mode-toggle:hover {
      color: var(--text);
      background: var(--button-hover);
    }

    .window-mode-toggle--active {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 14%, transparent);
    }

    .window-mode-toggle--active:hover {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 20%, transparent);
    }

    .window-mode-toggle--auto-height {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 12%, transparent);
    }

    .window-mode-toggle--auto-height:hover {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 18%, transparent);
    }

    .popover--pinned .footer {
      cursor: grab;
    }

    .popover--pinned .footer:active {
      cursor: grabbing;
    }

    .window-mode-toggle:active {
      transform: scale(0.92);
    }

    .window-mode-toggle:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 55%, transparent);
      outline-offset: 1px;
    }

    .window-mode-toggle::after {
      top: auto;
      bottom: calc(100% + 7px);
      transform: translate(-50%, 2px) scale(0.97);
      transform-origin: bottom center;
    }

    .window-mode-toggle:hover::after,
    .window-mode-toggle:focus-visible::after {
      transform: translate(-50%, 0) scale(1);
    }

    .transient-pill {
      position: absolute;
      right: 14px;
      bottom: 62px;
      z-index: 90;
      display: flex;
      align-items: center;
      gap: 6px;
      padding: 7px 10px;
      border: 1px solid var(--separator);
      border-radius: 999px;
      color: var(--text);
      background: color-mix(in srgb, var(--tray) 96%, transparent);
      box-shadow: 0 8px 24px rgba(0, 0, 0, 0.22);
      font-size: 10px;
      animation: detail-in var(--motion-spring) both;
    }

    .transient-pill .symbol-icon {
      color: #34c759;
    }

    .app-top-alert {
      margin-bottom: 10px;
    }
  }
</style>
