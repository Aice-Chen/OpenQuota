<script lang="ts">
  import { onMount } from 'svelte';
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
    quitApplication,
    refreshProviderUsage,
    refreshUsage,
    setPanelHeightAutomatic,
    setPanelHeightManual,
    type PanelHeightMode,
    type PanelResizeEdge,
  } from './lib/backend';
  import Icon from './lib/Icon.svelte';
  import { i18n, t, translateUpdateFailure } from './lib/i18n.svelte';
  import { createListenerRegistry } from './lib/listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from './lib/metrics';
  import { familyPrimaryProviders } from './lib/multiAccount';
  import OpenQuotaMark from './lib/OpenQuotaMark.svelte';
  import { desktopPlatform } from './lib/platform';
  import { SettingsController } from './lib/settingsController.svelte';
  import TrayPopupView from './lib/tray/TrayPopupView.svelte';
  import TrayTodaySummary from './lib/tray/TrayTodaySummary.svelte';
  import type { AppSettings, DashboardSection, UsageViewState } from './lib/types';
  import { nextUpdateLabel, UpdateController } from './lib/updateController.svelte';
  import { automaticUpdateDelay, UPDATE_CHECK_INTERVAL_MS } from './lib/updateSchedule';
  import { createWindowController } from './lib/windowController';

  const emptyView: UsageViewState = { providers: {} };
  const activeScreen = 'dashboard' as const;

  let viewState = $state<UsageViewState>(emptyView);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let settingsError = $state<string | null>(null);
  let automaticUpdatesReady = $state(false);
  let systemReducedMotion = $state(false);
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
  const hasEnabledProviders = $derived(
    settingsState
      ? familyPrimaryProviders(settingsState.settings, catalog, true).length > 0
      : false,
  );
  const providerDisplayName = (id: string) =>
    catalog.displayName(id, settingsState?.settings.providerNames);
  const updates = new UpdateController();

  let resizeEdge = $state<PanelResizeEdge>(platform === 'windows' ? 'top' : 'bottom');
  const renderedResizeEdge = $derived(standaloneWindow ? 'bottom' : resizeEdge);
  let panelHeightMode = $state<PanelHeightMode>('automatic');
  let panelHeightModeRequest = 0;
  let panelHeightModeMutation: Promise<void> = Promise.resolve();
  let lastResizeGripPointerAt = Number.NEGATIVE_INFINITY;
  let lastResizeGripHeight = 0;
  let panelResizeOperation: Promise<void> | null = null;

  const windowController = createWindowController({
    screen: () => activeScreen,
    refreshing: () => anyRefreshing,
    reordering: () => false,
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

  function resetTransientUi() {
    confirmationMessage = null;
    const content = document.querySelector<HTMLElement>('.content');
    if (content && typeof content.scrollTo === 'function') content.scrollTo({ top: 0 });
    else if (content) content.scrollTop = 0;
  }

  function closeMainWindow() {
    resetTransientUi();
    void dismissMainWindow();
  }

  function quitApp() {
    void quitApplication();
  }

  function resolveDashboardSection(target: string): DashboardSection {
    if (
      target === 'overview' ||
      target === 'tokens' ||
      target === 'capacity' ||
      target === 'settings' ||
      target === 'customize'
    ) {
      return target;
    }
    return 'overview';
  }

  async function openDashboard(section: DashboardSection = 'overview') {
    settingsError = null;
    try {
      await openDashboardWindow(section);
    } catch {
      settingsError = t('error.dashboardOpenFailed');
    }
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

  function showConfirmation(message: string) {
    confirmationMessage = message;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (confirmationMessage = null), 1800);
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
    if (current?.refreshing) return;
    if (current) {
      viewState = {
        ...viewState,
        providers: {
          ...viewState.providers,
          [providerId]: { ...current, refreshing: true },
        },
      };
    }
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

  let pendingPinnedDragCleanup: (() => void) | null = null;
  function clearPendingPinnedDrag() {
    pendingPinnedDragCleanup?.();
    pendingPinnedDragCleanup = null;
  }

  function isInteractiveWindowDragTarget(target: Element) {
    return (
      target.closest(
        'button, a, input, select, textarea, summary, label, [role="button"], [role="tab"], [role="combobox"], [role="option"], [role="menuitem"], [role="separator"], .sheet-card',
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
      floatingWindow &&
      event.button === 0 &&
      event.target instanceof Element &&
      !isInteractiveWindowDragTarget(event.target)
    ) {
      if (event.target.closest('.footer, .screen-header') !== null) {
        startNativeWindowDrag(event);
      } else if (pinnedWindow && event.target.closest('.popover') !== null) {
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
        .querySelectorAll<HTMLElement>('.screen-page, .screen-header, .footer, .notice')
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
      } else if ((event.ctrlKey || event.metaKey) && event.key === ',') {
        event.preventDefault();
        void openDashboard('settings');
      } else if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'r') {
        event.preventDefault();
        void refresh();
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
        void openDashboard(resolveDashboardSection(target));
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
      if (toastTimer) clearTimeout(toastTimer);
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
  {#if renderedResizeEdge === 'top'}
    <div
      class="panel-resize-dragger panel-resize-dragger--top"
      role="separator"
      aria-label={t('app.resizePanelHeight')}
      aria-orientation="horizontal"
      onpointerdown={handlePanelResizePointerDown}
    ></div>
  {/if}

  {#if settingsState}
    <header class="screen-header app-top-bar tray-header" aria-label={t('app.windowControls')}>
      <div class="tray-brand">
        <OpenQuotaMark size={15} />
        <span class="tray-brand__name">OpenQuota</span>
      </div>

      <div class="tray-header__controls">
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

        <button
          class="window-mode-toggle"
          class:window-mode-toggle--spinning={anyRefreshing}
          type="button"
          disabled={anyRefreshing}
          aria-label={t('app.refreshAllUsage')}
          data-tooltip={anyRefreshing
            ? t('app.updating')
            : nextUpdateLabel(lastFullRefresh, now, settingsState.settings.refreshIntervalSeconds)}
          onclick={() => void refresh()}
        >
          <Icon name="refresh" size={14} strokeWidth={1.9} />
        </button>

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
        {/if}

        <button
          class="window-mode-toggle window-mode-toggle--dashboard"
          type="button"
          aria-label={t('tray.openDashboardAria')}
          data-tooltip={t('tray.openDashboard')}
          onclick={() => void openDashboard('overview')}
        >
          <Icon name="expand-panel" size={13} strokeWidth={2} />
        </button>

        {#if floatingWindow}
          <button
            class="window-mode-toggle"
            type="button"
            aria-label={settingsState.trayAvailable
              ? t('app.hideOpenQuota')
              : t('app.closeOpenQuota')}
            data-tooltip={settingsState.trayAvailable
              ? t('app.hideOpenQuota')
              : t('app.closeOpenQuota')}
            onclick={closeMainWindow}
          >
            <Icon name="close" size={13} strokeWidth={2.1} />
          </button>
        {/if}
      </div>
    </header>

    <div class="content">
      {#if settingsError}
        <div class="ui-callout ui-callout--error app-top-alert" role="alert">
          <span class="ui-callout__icon" aria-hidden="true">
            <Icon name="alert-circle" size={14} strokeWidth={2} />
          </span>
          <span class="ui-callout__body"><strong>{settingsError}</strong></span>
        </div>
      {/if}

      <div class="screen-stage">
        <div class="screen-page" data-screen={activeScreen}>
          {#if updates.status?.available && updates.status.version !== settingsState.settings.dismissedUpdateVersion}
            <section class="hint-card update-banner" aria-label={t('dashboard.updateAvailable')}>
              <span class="hint-card__icon"><Icon name="refresh" size={16} strokeWidth={2} /></span>
              <div>
                <strong>{t('dashboard.updateAvailable')}</strong>
                <span>{t('dashboard.updateReady', { version: updates.status.version ?? '' })}</span>
                {#if updates.status.body}
                  <details class="update-notes">
                    <summary>{t('dashboard.whatsNew')}</summary>
                    <p>{updates.status.body}</p>
                  </details>
                {/if}
                {#if updates.installing && updates.progress}
                  <div
                    class="update-progress"
                    role="progressbar"
                    aria-label={t('dashboard.updateDownloadAria')}
                    aria-valuemin="0"
                    aria-valuemax="100"
                    aria-valuenow={updates.progress.phase === 'installing'
                      ? 100
                      : (updates.progress.percent ?? undefined)}
                  >
                    <span
                      style:width={`${updates.progress.phase === 'installing' ? 100 : (updates.progress.percent ?? 8)}%`}
                    ></span>
                  </div>
                  <small>
                    {updates.progress.phase === 'installing'
                      ? t('dashboard.installingUpdate')
                      : updates.progress.phase === 'retrying'
                        ? t('dashboard.downloadRetrying')
                        : updates.progress.percent === null
                          ? t('dashboard.downloadingUpdate')
                          : t('dashboard.downloadingUpdatePercent', {
                              percent: updates.progress.percent,
                            })}
                  </small>
                {/if}
                {#if updates.error}
                  {@const localizedUpdateError = translateUpdateFailure(updates.error)}
                  <div class="ui-callout ui-callout--error update-error" role="alert">
                    <span class="ui-callout__icon" aria-hidden="true">
                      <Icon name="alert-circle" size={14} strokeWidth={2} />
                    </span>
                    <span class="ui-callout__body">
                      <strong>{localizedUpdateError.message}</strong>
                      <small>{localizedUpdateError.action}</small>
                    </span>
                  </div>
                {/if}
              </div>
              <div class="update-actions">
                <button
                  type="button"
                  class="update-primary-action"
                  onclick={() =>
                    updates.status?.installable ? updates.install() : updates.openDownloadPage()}
                  disabled={updates.installing}
                >
                  {updates.status.installable
                    ? updates.installing
                      ? t('app.updating')
                      : updates.error?.retryable
                        ? t('dashboard.tryAgain')
                        : t('dashboard.installUpdate')
                    : t('dashboard.downloadFromGithub')}
                </button>
                {#if updates.status.installable && !updates.installing}
                  <button
                    type="button"
                    class="update-release-action"
                    onclick={() => updates.openDownloadPage()}
                  >
                    {t('dashboard.viewRelease')}
                  </button>
                {/if}
              </div>
              <button
                class="hint-card__dismiss"
                type="button"
                aria-label={t('common.dismiss')}
                onclick={() =>
                  saveSettings({
                    ...settingsState.settings,
                    dismissedUpdateVersion: updates.status?.version ?? null,
                  })}
              >
                <Icon name="close" size={10} strokeWidth={2.2} />
              </button>
            </section>
          {/if}

          {#if settingsState.settings.showTotalSpend && hasEnabledProviders}
            <TrayTodaySummary
              {viewState}
              settings={settingsState.settings}
              {catalog}
              onOpenAnalytics={() => void openDashboard('tokens')}
            />
          {/if}

          <TrayPopupView
            {viewState}
            settings={settingsState.settings}
            {now}
            {catalog}
            onSettingsChange={saveSettings}
            onRefreshProvider={refreshProvider}
            onOpenDashboard={(section) => void openDashboard(section)}
          />
        </div>
      </div>
    </div>

    <footer class="footer">
      <button
        type="button"
        class="tray-footer-dashboard-btn"
        onclick={() => void openDashboard('overview')}
      >
        <span>{t('tray.openDashboard')}</span>
        <Icon name="chevron-right" size={13} strokeWidth={2.1} />
      </button>
    </footer>

    {#if confirmationMessage}
      <div class="transient-pill" role="status">
        <Icon name="check" size={15} strokeWidth={2.4} />{confirmationMessage}
      </div>
    {/if}
  {:else}
    <div class="content">
      {#if settingsError}
        <div class="ui-callout ui-callout--error app-top-alert" role="alert">
          <span class="ui-callout__icon" aria-hidden="true">
            <Icon name="alert-circle" size={14} strokeWidth={2} />
          </span>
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
      min-width: 0;
      max-width: var(--panel-width, 320px);
      height: 100%;
      flex-direction: column;
      overflow: hidden;
      color: var(--text);
      background: var(--tray);
      isolation: isolate;
      user-select: none;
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

    .app-top-bar {
      position: relative;
      z-index: 10;
      display: flex;
      width: 100%;
      min-height: 44px;
      flex: 0 0 44px;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      margin: 0;
      padding: 0 12px 0 14px;
      border-bottom: 1px solid var(--separator);
      background: color-mix(in srgb, var(--tray) 94%, transparent);
      box-shadow: var(--chrome-edge-shadow-top);
      backdrop-filter: blur(18px);
    }

    :root[data-density='compact'] .app-top-bar {
      min-height: 38px;
      flex-basis: 38px;
      padding: 0 10px 0 12px;
    }

    .tray-brand {
      display: inline-flex;
      min-width: 0;
      align-items: center;
      gap: 7px;
      color: var(--text);
      pointer-events: none;
    }

    .tray-brand__name {
      font-size: 13px;
      font-weight: 650;
      line-height: 18px;
      letter-spacing: -0.01em;
      white-space: nowrap;
    }

    .tray-header__controls {
      display: inline-flex;
      flex: 0 0 auto;
      align-items: center;
      gap: 3px;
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

    .window-mode-toggle:hover:not(:disabled) {
      color: var(--text);
      background: var(--button-hover);
    }

    .window-mode-toggle:disabled {
      cursor: default;
    }

    .window-mode-toggle--active {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 14%, transparent);
    }

    .window-mode-toggle--active:hover:not(:disabled) {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 20%, transparent);
    }

    .window-mode-toggle--auto-height {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 12%, transparent);
    }

    .window-mode-toggle--auto-height:hover:not(:disabled) {
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 18%, transparent);
    }

    .window-mode-toggle--spinning svg {
      animation: spin 900ms linear infinite;
    }

    .window-mode-toggle:active:not(:disabled) {
      transform: scale(0.92);
    }

    .window-mode-toggle:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 55%, transparent);
      outline-offset: 1px;
    }

    .tray-header__controls .window-mode-toggle::after {
      right: 0;
      left: auto;
      transform: translate(0, -2px) scale(0.97);
      transform-origin: top right;
    }

    .tray-header__controls .window-mode-toggle:hover::after,
    .tray-header__controls .window-mode-toggle:focus-visible::after {
      transform: translate(0, 0) scale(1);
    }

    .popover--pinned .footer,
    .popover--pinned .screen-header,
    .popover--floating .footer,
    .popover--floating .screen-header {
      cursor: grab;
    }

    .popover--pinned .footer:active,
    .popover--pinned .screen-header:active,
    .popover--floating .footer:active,
    .popover--floating .screen-header:active {
      cursor: grabbing;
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
      padding: 6px 12px 8px;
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
    }

    .footer {
      display: flex;
      flex: 0 0 auto;
      min-height: 48px;
      align-items: center;
      padding: 8px 14px;
      border-top: 1px solid var(--separator);
      background: var(--tray);
      box-shadow: var(--chrome-edge-shadow-bottom);
    }

    :root[data-density='compact'] .footer {
      min-height: 42px;
      padding: 6px 12px;
    }

    .tray-footer-dashboard-btn {
      display: flex;
      width: 100%;
      height: 32px;
      align-items: center;
      justify-content: center;
      gap: 5px;
      padding: 0 12px;
      border: 1px solid color-mix(in srgb, var(--meter-fill) 24%, var(--separator));
      border-radius: 9px;
      color: var(--meter-fill);
      background: color-mix(in srgb, var(--meter-fill) 10%, var(--card));
      font-family: inherit;
      font-size: 12px;
      font-weight: 600;
      line-height: 1;
      cursor: pointer;
      transition:
        background-color 140ms ease,
        border-color 140ms ease,
        color 140ms ease;
    }

    :root[data-density='compact'] .tray-footer-dashboard-btn {
      height: 28px;
      font-size: 11.5px;
    }

    .tray-footer-dashboard-btn:hover {
      border-color: color-mix(in srgb, var(--meter-fill) 42%, var(--separator));
      background: color-mix(in srgb, var(--meter-fill) 16%, var(--card));
    }

    .tray-footer-dashboard-btn:focus-visible {
      outline: 2px solid color-mix(in srgb, var(--meter-fill) 65%, transparent);
      outline-offset: 1px;
    }

    .app-top-alert {
      margin-bottom: 10px;
    }

    .hint-card {
      position: relative;
      display: grid;
      grid-template-columns: auto 1fr;
      gap: 3px 10px;
      margin-bottom: 10px;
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
      cursor: pointer;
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
    .hint-card__dismiss:focus-visible {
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

    .transient-pill {
      position: absolute;
      right: 14px;
      bottom: 58px;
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

    @keyframes spin {
      to {
        transform: rotate(360deg);
      }
    }
  }
</style>
