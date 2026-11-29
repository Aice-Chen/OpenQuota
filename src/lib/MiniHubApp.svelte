<script lang="ts">
  import { onMount, tick } from 'svelte';
  import {
    beginMiniHubDrag,
    getBootstrapState,
    onCatalogState,
    onMiniHubAnchorChanged,
    onMiniHubCursorLeft,
    onMiniHubLayoutState,
    onSettingsState,
    onUsageState,
    showMiniHubContextMenu,
    syncMiniHubLayout,
    toggleMainWindowVisibility,
    type MiniHubAnchorEdge,
    type MiniHubLayoutState,
  } from './backend';
  import Icon from './Icon.svelte';
  import { i18n, t } from './i18n.svelte';
  import { createListenerRegistry } from './listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from './metrics';
  import {
    buildMiniHubItems,
    computeRailScrollTarget,
    MINIHUB_ARC_GAP_CAPACITY,
    MINIHUB_ARC_SWEEP_LENGTH,
    MINIHUB_DIAL_LEAVE_GRACE_MS,
    MINIHUB_INITIAL_HOVER_DWELL_MS,
    MINIHUB_WARM_SWITCH_DWELL_MS,
    type MiniHubDialItem,
  } from './miniHub';
  import OpenQuotaMark from './OpenQuotaMark.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import { settingsStateDoesNotPrecede } from './settingsController.svelte';
  import type { SettingsViewState, UsageViewState } from './types';

  const emptyView: UsageViewState = { providers: {} };
  const FALLBACK_DRAWER_WIDTH = 196;
  const MIN_CANVAS_WIDTH = 520;
  const VIEWPORT_PAD_X = 32; // 16px left + 16px right
  const VIEWPORT_PAD_Y = 22;

  let viewState = $state<UsageViewState>(emptyView);
  let settingsState = $state<SettingsViewState | null>(null);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let systemDark = $state(true);
  let systemReducedMotion = $state(false);
  let anchorEdge = $state<MiniHubAnchorEdge>('left');
  let maxWorkWidth = $state(0);
  let activeId = $state<string | null>(null);
  let manualAccountIds = $state<Record<string, string>>({});
  let drawerWidths = $state<Record<string, number>>({});
  let pointerInsidePod = false;
  let lastSyncedSignature = '';
  let syncInFlight = false;
  let syncQueued = false;
  let syncQueuedForce = false;
  let syncRetryTimer: number | null = null;
  let syncRetryAttempts = 0;
  let railRevealTimer: number | null = null;
  let hoverOpenTimer: number | null = null;
  let pendingHoverId: string | null = null;
  let pendingPointerClientX: number | null = null;
  let leaveGraceTimer: number | null = null;
  let activePointerClientX: number | null = null;
  let dragCleanup: (() => void) | null = null;
  let suppressClickUntil = 0;
  let expandHandledByPointerDown = false;
  let podElement = $state<HTMLElement>();
  let railElement = $state<HTMLElement>();
  let sizerElement = $state<HTMLElement>();

  const maxPodWidth = $derived(
    maxWorkWidth > 0 ? Math.max(132, Math.floor(maxWorkWidth - VIEWPORT_PAD_X)) : 0,
  );

  function clearRailRevealTimer() {
    if (railRevealTimer !== null) {
      window.clearTimeout(railRevealTimer);
      railRevealTimer = null;
    }
  }

  function clearHoverOpenTimer() {
    if (hoverOpenTimer !== null) {
      window.clearTimeout(hoverOpenTimer);
      hoverOpenTimer = null;
    }
    pendingHoverId = null;
    pendingPointerClientX = null;
  }

  function clearLeaveGraceTimer() {
    if (leaveGraceTimer !== null) {
      window.clearTimeout(leaveGraceTimer);
      leaveGraceTimer = null;
    }
  }

  function clearHoverTimers() {
    clearHoverOpenTimer();
    clearLeaveGraceTimer();
  }

  function applyLayoutStateResult(result: MiniHubLayoutState | MiniHubAnchorEdge) {
    if (typeof result === 'string') {
      anchorEdge = result;
      return;
    }
    anchorEdge = result.anchor;
    if (Number.isFinite(result.maxWorkWidth) && result.maxWorkWidth > 0) {
      const nextMax = Math.floor(result.maxWorkWidth);
      if (nextMax !== maxWorkWidth) {
        maxWorkWidth = nextMax;
        syncQueued = true;
      }
    }
  }

  function acceptSettingsSnapshot(next: SettingsViewState) {
    if (settingsState && !settingsStateDoesNotPrecede(next, settingsState)) {
      return;
    }
    settingsState = next;
  }

  function clearSyncRetry() {
    if (syncRetryTimer !== null) {
      window.clearTimeout(syncRetryTimer);
      syncRetryTimer = null;
    }
  }

  function scheduleSyncRetry() {
    if (syncRetryTimer !== null || syncRetryAttempts >= 3) {
      return;
    }
    syncRetryAttempts += 1;
    syncRetryTimer = window.setTimeout(() => {
      syncRetryTimer = null;
      void syncBounds(true);
    }, 220 * syncRetryAttempts);
  }

  const resolvedDark = $derived.by(() => {
    const pref = settingsState?.settings.theme ?? 'system';
    if (pref === 'dark') return true;
    if (pref === 'light') return false;
    return systemDark;
  });

  const reducedMotion = $derived(
    systemReducedMotion || Boolean(settingsState?.settings.reduceAnimations),
  );

  const items = $derived.by(() => {
    if (!settingsState) return [];
    return buildMiniHubItems(
      settingsState.settings,
      viewState,
      catalog,
      manualAccountIds,
      now,
      !resolvedDark,
    );
  });

  $effect(() => {
    const root = document.documentElement;
    root.toggleAttribute('data-reduced-motion', reducedMotion);
    if (!settingsState) return;
    i18n.setPreference(settingsState.settings.language ?? 'system');
    root.lang = i18n.locale;
    if (settingsState.settings.theme === 'system') delete root.dataset.theme;
    else root.dataset.theme = settingsState.settings.theme;
  });

  $effect(() => {
    void items;
    void i18n.locale;
    void activeId;
    void maxPodWidth;
    void tick().then(() => {
      refreshDrawerWidths();
      void syncBounds();
    });
  });

  function refreshDrawerWidths(): Record<string, number> {
    if (!sizerElement) {
      return drawerWidths;
    }
    const next: Record<string, number> = {};
    for (const el of sizerElement.querySelectorAll<HTMLElement>('[data-sizer-id]')) {
      const id = el.dataset.sizerId;
      if (!id) continue;
      const rectWidth = el.getBoundingClientRect().width;
      const measured = Math.ceil(Math.max(el.offsetWidth, el.scrollWidth, rectWidth));
      next[id] = measured > 0 ? measured + 4 : FALLBACK_DRAWER_WIDTH;
    }
    const prevKeys = Object.keys(drawerWidths);
    const nextKeys = Object.keys(next);
    const changed =
      prevKeys.length !== nextKeys.length ||
      nextKeys.some((key) => drawerWidths[key] !== next[key]);
    if (changed) {
      drawerWidths = next;
    }
    return changed ? next : drawerWidths;
  }

  function computeCanvasMetrics(
    pod: HTMLElement | undefined,
    itemList: MiniHubDialItem[],
    measuredDrawers: Record<string, number>,
    currentActiveId: string | null,
    workWidthLimit: number,
  ): { collapsedWidth: number; canvasWidth: number; height: number; openExtraWidth: number } {
    if (!pod) {
      return {
        collapsedWidth: 240,
        canvasWidth: MIN_CANVAS_WIDTH,
        height: 72,
        openExtraWidth: 0,
      };
    }

    const podBudget =
      workWidthLimit > 0 ? Math.max(132, Math.floor(workWidthLimit - VIEWPORT_PAD_X)) : 0;
    const podPadX = 12;
    const gripWidth = 12;
    const dividerWidth = 5;
    const expandBtnWidth = 26;
    const dialCollapsedWidth = 46;
    const fixedGaps = itemList.length > 0 ? 6 : 4;

    let middleCollapsed: number;
    if (itemList.length > 0) {
      middleCollapsed = itemList.length * dialCollapsedWidth + Math.max(0, itemList.length - 1) * 2;
    } else {
      const emptyEl = pod.querySelector<HTMLElement>('.mh-empty');
      middleCollapsed = emptyEl ? Math.ceil(emptyEl.scrollWidth) + 16 : 96;
    }

    const unconstrainedBasePodWidth =
      podPadX + gripWidth + middleCollapsed + dividerWidth + expandBtnWidth + fixedGaps;

    const livePodRect = pod.getBoundingClientRect();
    const liveOpenDrawersWidth = Array.from(
      pod.querySelectorAll<HTMLElement>('.unit-drawer'),
    ).reduce((sum, el) => sum + el.getBoundingClientRect().width, 0);
    const rawDomCollapsedPodWidth =
      livePodRect.width > 0
        ? Math.max(unconstrainedBasePodWidth, Math.ceil(livePodRect.width - liveOpenDrawersWidth))
        : unconstrainedBasePodWidth;
    const domCollapsedPodWidth =
      podBudget > 0 ? Math.min(rawDomCollapsedPodWidth, podBudget) : rawDomCollapsedPodWidth;

    const maxDrawerExtra = itemList.reduce((max, item) => {
      const w = measuredDrawers[item.id] ?? FALLBACK_DRAWER_WIDTH;
      return Math.max(max, w);
    }, 0);

    const rawActiveDrawer =
      currentActiveId !== null ? (measuredDrawers[currentActiveId] ?? FALLBACK_DRAWER_WIDTH) : 0;
    const expandedPodWidth =
      podBudget > 0
        ? Math.min(podBudget, unconstrainedBasePodWidth + rawActiveDrawer)
        : domCollapsedPodWidth + rawActiveDrawer;
    const openExtraWidth =
      currentActiveId !== null
        ? Math.max(0, Math.ceil(expandedPodWidth - domCollapsedPodWidth))
        : 0;

    const rawCollapsedWidth = Math.ceil(domCollapsedPodWidth + VIEWPORT_PAD_X);
    const collapsedWidth =
      workWidthLimit > 0
        ? Math.min(rawCollapsedWidth, Math.floor(workWidthLimit))
        : rawCollapsedWidth;
    const desiredCanvasExtra = podBudget > 0 ? Math.min(maxDrawerExtra, podBudget) : maxDrawerExtra;
    const canvasWidth = Math.max(
      MIN_CANVAS_WIDTH,
      Math.ceil(collapsedWidth + desiredCanvasExtra + 32),
    );
    const podHeight = Math.max(46, Math.ceil(livePodRect.height || 46));
    const height = Math.max(68, Math.ceil(podHeight + VIEWPORT_PAD_Y));

    return {
      collapsedWidth,
      canvasWidth,
      height,
      openExtraWidth,
    };
  }

  async function syncBounds(force = false): Promise<void> {
    if (!('__TAURI_INTERNALS__' in window)) return;
    if (syncInFlight) {
      syncQueued = true;
      syncQueuedForce = syncQueuedForce || force;
      return;
    }
    syncInFlight = true;
    let nextForce = force;
    try {
      do {
        syncQueued = false;
        const runForce = nextForce || syncQueuedForce;
        syncQueuedForce = false;
        nextForce = false;

        const widths = refreshDrawerWidths();
        const { collapsedWidth, canvasWidth, height, openExtraWidth } = computeCanvasMetrics(
          podElement,
          items,
          widths,
          activeId,
          maxWorkWidth,
        );
        const dpr = (window.devicePixelRatio || 1).toFixed(2);
        const signature = `${collapsedWidth}:${canvasWidth}:${height}:${openExtraWidth}:${maxWorkWidth}:${dpr}`;
        if (!runForce && signature === lastSyncedSignature) {
          continue;
        }
        try {
          const layoutResult = await syncMiniHubLayout(
            collapsedWidth,
            canvasWidth,
            height,
            openExtraWidth,
          );
          lastSyncedSignature = signature;
          applyLayoutStateResult(layoutResult);
          syncRetryAttempts = 0;
          clearSyncRetry();
        } catch {
          lastSyncedSignature = '';
          scheduleSyncRetry();
        }
      } while (syncQueued);
    } finally {
      syncInFlight = false;
    }
  }

  function resetPodExpansionState() {
    clearHoverTimers();
    clearRailRevealTimer();
    activePointerClientX = null;
    pointerInsidePod = false;
    activeId = null;
  }

  function collapseDialImmediately() {
    clearHoverTimers();
    clearRailRevealTimer();
    activePointerClientX = null;
    activeId = null;
  }

  function activateDial(id: string, clientX: number | null) {
    clearHoverTimers();
    activePointerClientX = clientX;
    activeId = id;
    revealDialInRail(id);
  }

  function handleViewportMouseMove(event: MouseEvent) {
    if (!podElement) return;
    if (event.target instanceof Node && podElement.contains(event.target)) {
      return;
    }
    if (pointerInsidePod || activeId !== null || hoverOpenTimer !== null) {
      resetPodExpansionState();
    }
  }

  function handlePodMouseEnter() {
    pointerInsidePod = true;
  }

  function handlePodMouseLeave() {
    resetPodExpansionState();
  }

  function handleRailMouseLeave() {
    collapseDialImmediately();
  }

  function syncRailScrollForDial(id: string) {
    if (!railElement || maxPodWidth <= 0 || activeId !== id) return;
    const unit = railElement.querySelector<HTMLElement>(`[data-dial-id="${id}"]`);
    if (!unit) return;
    const railWidth = railElement.clientWidth;
    if (railWidth <= 0) return;
    const railRect = railElement.getBoundingClientRect();
    const unitRect = unit.getBoundingClientRect();
    const finalUnitWidth = 46 + (drawerWidths[id] ?? FALLBACK_DRAWER_WIDTH);
    railElement.scrollLeft = computeRailScrollTarget({
      railClientLeft: railRect.left,
      railClientWidth: railWidth,
      currentScrollLeft: railElement.scrollLeft,
      unitClientLeft: unitRect.left,
      finalUnitWidth,
      renderedUnitWidth: unitRect.width > 0 ? unitRect.width : finalUnitWidth,
      pointerClientX: activePointerClientX,
    });
  }

  function revealDialInRail(id: string) {
    clearRailRevealTimer();
    if (!railElement || maxPodWidth <= 0) return;
    // When width animation is enabled, wait until the drawer finishes expanding before scrolling
    // so the collapsed 46px dial is never shifted out from under the stationary hover pointer.
    if (reducedMotion) {
      void tick().then(() => {
        syncRailScrollForDial(id);
      });
    } else {
      railRevealTimer = window.setTimeout(() => {
        railRevealTimer = null;
        syncRailScrollForDial(id);
      }, 255);
    }
  }

  function handleDrawerTransitionEnd(event: TransitionEvent, id: string) {
    if (event.propertyName === 'width' && activeId === id) {
      clearRailRevealTimer();
      syncRailScrollForDial(id);
    }
  }

  function handleRailWheel(event: WheelEvent) {
    if (!railElement || railElement.scrollWidth <= railElement.clientWidth) return;
    if (Math.abs(event.deltaY) > Math.abs(event.deltaX)) {
      event.preventDefault();
      railElement.scrollLeft += event.deltaY;
    }
  }

  function handleDialEnter(event: MouseEvent, id: string) {
    pointerInsidePod = true;
    if ((event.buttons & 1) !== 0) {
      return;
    }
    clearLeaveGraceTimer();
    if (activeId === id) {
      clearHoverOpenTimer();
      activePointerClientX = event.clientX;
      return;
    }
    clearHoverOpenTimer();
    const delay = activeId !== null ? MINIHUB_WARM_SWITCH_DWELL_MS : MINIHUB_INITIAL_HOVER_DWELL_MS;
    pendingHoverId = id;
    pendingPointerClientX = event.clientX;
    hoverOpenTimer = window.setTimeout(() => {
      const targetX = pendingPointerClientX;
      hoverOpenTimer = null;
      pendingHoverId = null;
      pendingPointerClientX = null;
      if (!pointerInsidePod) return;
      activateDial(id, targetX);
    }, delay);
  }

  function handleDialMove(event: MouseEvent, id: string) {
    if (pendingHoverId === id) {
      pendingPointerClientX = event.clientX;
    }
    if (activeId === id) {
      activePointerClientX = event.clientX;
    }
  }

  function handleDialLeave(event: MouseEvent, id: string) {
    if (pendingHoverId === id) {
      clearHoverOpenTimer();
    }
    const nextTarget = event.relatedTarget;
    const stayingInRail = nextTarget instanceof Node && Boolean(railElement?.contains(nextTarget));
    if (stayingInRail) {
      if (activeId !== null) {
        clearLeaveGraceTimer();
        leaveGraceTimer = window.setTimeout(() => {
          leaveGraceTimer = null;
          if (pendingHoverId === null) {
            collapseDialImmediately();
          }
        }, MINIHUB_DIAL_LEAVE_GRACE_MS);
      }
      return;
    }
    if (activeId === id || activeId !== null) {
      collapseDialImmediately();
    }
  }

  function handleDialClick(event: MouseEvent, id: string) {
    if (Date.now() < suppressClickUntil) return;
    pointerInsidePod = true;
    if (activeId === id) {
      collapseDialImmediately();
    } else {
      activateDial(id, event.clientX);
    }
  }

  function cycleAccount(event: MouseEvent, itemId: string) {
    event.stopPropagation();
    if (Date.now() < suppressClickUntil) return;
    const item = items.find((entry) => entry.id === itemId);
    if (!item || item.capsules.length <= 1) return;
    const currentIndex = item.capsules.findIndex((c) => c.id === item.selectedAccountId);
    const nextIndex = (currentIndex + 1) % item.capsules.length;
    manualAccountIds = {
      ...manualAccountIds,
      [itemId]: item.capsules[nextIndex].id,
    };
    void tick().then(() => {
      refreshDrawerWidths();
      void syncBounds(true);
    });
  }

  function handleExpandPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    if (Date.now() < suppressClickUntil) return;
    expandHandledByPointerDown = true;
    void toggleMainWindowVisibility().catch(() => undefined);
  }

  function handleOpenMainPanel(event: MouseEvent) {
    event.stopPropagation();
    if (expandHandledByPointerDown) {
      expandHandledByPointerDown = false;
      return;
    }
    if (Date.now() < suppressClickUntil) return;
    void toggleMainWindowVisibility().catch(() => undefined);
  }

  function clearPendingDrag() {
    dragCleanup?.();
    dragCleanup = null;
  }

  function startPodWindowDrag() {
    clearPendingDrag();
    suppressClickUntil = Date.now() + 300;
    resetPodExpansionState();
    if (!('__TAURI_INTERNALS__' in window)) return;
    void beginMiniHubDrag().catch(() => undefined);
  }

  function handleGripPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    startPodWindowDrag();
  }

  function handlePodContextMenu(event: MouseEvent) {
    event.preventDefault();
    event.stopPropagation();
    clearPendingDrag();
    resetPodExpansionState();
    if (!('__TAURI_INTERNALS__' in window)) return;
    void showMiniHubContextMenu().catch(() => undefined);
  }

  function handlePodPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    clearHoverOpenTimer();
    if (
      event.target instanceof Element &&
      event.target.closest('.mh-drag-grip, .mh-expand-btn, .mh-account-pill')
    ) {
      return;
    }
    clearPendingDrag();
    const startX = event.clientX;
    const startY = event.clientY;
    const onMove = (moveEvent: PointerEvent) => {
      if ((moveEvent.buttons & 1) === 0) {
        clearPendingDrag();
        return;
      }
      if (Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) >= 4) {
        startPodWindowDrag();
      }
    };
    const onEnd = () => clearPendingDrag();
    window.addEventListener('pointermove', onMove);
    window.addEventListener('pointerup', onEnd, { once: true });
    window.addEventListener('pointercancel', onEnd, { once: true });
    dragCleanup = () => {
      window.removeEventListener('pointermove', onMove);
      window.removeEventListener('pointerup', onEnd);
      window.removeEventListener('pointercancel', onEnd);
    };
  }

  onMount(() => {
    const darkQuery = window.matchMedia('(prefers-color-scheme: dark)');
    const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)');
    systemDark = darkQuery.matches;
    systemReducedMotion = motionQuery.matches;
    const onDarkChange = () => (systemDark = darkQuery.matches);
    const onMotionChange = () => (systemReducedMotion = motionQuery.matches);
    darkQuery.addEventListener('change', onDarkChange);
    motionQuery.addEventListener('change', onMotionChange);

    const handleBlur = () => {
      if (!podElement?.matches(':hover')) {
        resetPodExpansionState();
      }
    };
    const handleViewportResize = () => {
      refreshDrawerWidths();
      void syncBounds(true);
    };
    window.addEventListener('blur', handleBlur);
    window.addEventListener('resize', handleViewportResize);

    const clock = window.setInterval(() => (now = Date.now()), 30_000);
    const listeners = createListenerRegistry(() => undefined);
    listeners.add(onUsageState((state) => (viewState = state)));
    listeners.add(onSettingsState((state) => acceptSettingsSnapshot(state)));
    listeners.add(
      onCatalogState((nextCatalog) => {
        catalog = new ProviderCatalogIndex(nextCatalog);
      }),
    );
    listeners.add(onMiniHubAnchorChanged((edge) => (anchorEdge = edge)));
    listeners.add(onMiniHubLayoutState((state) => applyLayoutStateResult(state)));
    listeners.add(onMiniHubCursorLeft(() => resetPodExpansionState()));

    void document.fonts?.ready?.then(() => {
      refreshDrawerWidths();
      void syncBounds(true);
    });

    void getBootstrapState()
      .then(async (bootstrap) => {
        catalog = new ProviderCatalogIndex(bootstrap.catalog);
        acceptSettingsSnapshot(bootstrap.settings);
        viewState = bootstrap.usage;
        await tick();
        refreshDrawerWidths();
        await syncBounds(true);
      })
      .catch(() => undefined);

    return () => {
      clearPendingDrag();
      clearSyncRetry();
      clearHoverTimers();
      clearRailRevealTimer();
      window.clearInterval(clock);
      window.removeEventListener('blur', handleBlur);
      window.removeEventListener('resize', handleViewportResize);
      darkQuery.removeEventListener('change', onDarkChange);
      motionQuery.removeEventListener('change', onMotionChange);
      listeners.dispose();
    };
  });
</script>

{#snippet drawerContent(item: MiniHubDialItem, interactive: boolean)}
  {#if item.rows.length >= 2}
    <div class="drawer-grid">
      {#each item.rows as row (row.id)}
        <span
          class="grid-label"
          class:is-locked={row.locked}
          class:is-warning={!row.locked && row.severity === 'warning'}
          class:is-critical={!row.locked && row.severity === 'critical'}>{row.shortLabel}</span
        >
        <span class="mini-bar-track" class:is-locked={row.locked}>
          <span
            class="mini-bar-fill"
            style:width={`${row.remainingPercent}%`}
            style:background={row.barColor}
          ></span>
        </span>
        <span
          class="grid-time"
          class:is-locked={row.locked}
          class:is-warning={!row.locked && row.severity === 'warning'}
          class:is-critical={!row.locked && row.severity === 'critical'}>{row.resetToken}</span
        >
      {/each}
    </div>
  {:else if item.rows.length === 1}
    {@const single = item.rows[0]}
    <span class="drawer-single">
      <span>{single.shortLabel}</span>
      {#if single.resetToken}
        <span class="drawer-dot" aria-hidden="true">·</span>
        <span>{single.resetToken}</span>
      {/if}
    </span>
  {:else if item.fallbackText}
    <span class="drawer-single">{item.fallbackText}</span>
  {/if}

  {#if item.activeAccountLabel}
    {#if interactive}
      <button
        type="button"
        class="mh-account-pill"
        title={t('minihub.switchAccount', { label: item.activeAccountLabel })}
        aria-label={t('minihub.switchAccount', { label: item.activeAccountLabel })}
        onclick={(event) => cycleAccount(event, item.id)}
      >
        {item.activeAccountLabel}
      </button>
    {:else}
      <span class="mh-account-pill">{item.activeAccountLabel}</span>
    {/if}
  {/if}
{/snippet}

<main
  class="minihub-viewport"
  data-anchor={anchorEdge}
  data-surface={resolvedDark ? 'dark' : 'light'}
  aria-label={t('minihub.ariaLabel')}
  onmousemove={handleViewportMouseMove}
  oncontextmenu={(event) => event.preventDefault()}
>
  <div class="mh-sizer" aria-hidden="true" bind:this={sizerElement}>
    {#each items as item (item.id)}
      <div class="drawer-inner" data-sizer-id={item.id}>
        {@render drawerContent(item, false)}
      </div>
    {/each}
  </div>

  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="minihub-pod"
    style:--mh-max-pod-width={maxPodWidth > 0 ? `${maxPodWidth}px` : undefined}
    bind:this={podElement}
    onmouseenter={handlePodMouseEnter}
    onmouseleave={handlePodMouseLeave}
    onpointerdown={handlePodPointerDown}
    oncontextmenu={handlePodContextMenu}
  >
    <div
      class="mh-drag-grip"
      role="presentation"
      title={t('minihub.dragHandle')}
      onpointerdown={handleGripPointerDown}
    >
      <svg width="8" height="12" viewBox="0 0 8 12" fill="currentColor" aria-hidden="true">
        <circle cx="2" cy="2.5" r="1" /><circle cx="6" cy="2.5" r="1" />
        <circle cx="2" cy="6" r="1" /><circle cx="6" cy="6" r="1" />
        <circle cx="2" cy="9.5" r="1" /><circle cx="6" cy="9.5" r="1" />
      </svg>
    </div>

    {#if items.length === 0}
      <button type="button" class="mh-empty" onclick={handleOpenMainPanel}>
        <OpenQuotaMark size={14} />
        <span>{t('minihub.empty')}</span>
      </button>
    {:else}
      <!-- svelte-ignore a11y_no_static_element_interactions -->
      <div
        class="mh-dial-rail"
        bind:this={railElement}
        onmouseleave={handleRailMouseLeave}
        onwheel={handleRailWheel}
      >
        {#each items as item (item.id)}
          {@const isOpen = activeId === item.id}
          {@const drawerWidth = drawerWidths[item.id] ?? FALLBACK_DRAWER_WIDTH}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
          <div
            class="dial-unit"
            class:is-open={isOpen}
            data-dial-id={item.id}
            aria-label={item.ariaName}
            onmouseenter={(event) => handleDialEnter(event, item.id)}
            onmousemove={(event) => handleDialMove(event, item.id)}
            onmouseleave={(event) => handleDialLeave(event, item.id)}
            onclick={(event) => handleDialClick(event, item.id)}
          >
            <div class="dial-face">
              <svg class="dial-svg" width="38" height="38" viewBox="0 0 38 38" aria-hidden="true">
                <circle
                  cx="19"
                  cy="19"
                  r="15.2"
                  fill="none"
                  stroke="var(--mh-track)"
                  stroke-width="2.65"
                  stroke-dasharray="{MINIHUB_ARC_SWEEP_LENGTH} {MINIHUB_ARC_GAP_CAPACITY}"
                  stroke-linecap="round"
                />
                <circle
                  class="dial-arc"
                  class:dial-arc--critical={item.severity === 'critical'}
                  cx="19"
                  cy="19"
                  r="15.2"
                  fill="none"
                  stroke={item.ringColor}
                  stroke-width="2.65"
                  stroke-dasharray={item.arcFillDashArray}
                  stroke-linecap="round"
                />
              </svg>
              <span class="dial-mark"><ProviderIcon providerId={item.id} size={13} /></span>
              <span
                class="dial-number"
                class:dial-number--warning={item.severity === 'warning'}
                class:dial-number--critical={item.severity === 'critical'}>{item.dialNumber}</span
              >
            </div>

            <div
              class="unit-drawer"
              style:width={isOpen ? `${drawerWidth}px` : '0px'}
              aria-hidden={!isOpen}
              ontransitionend={(event) => handleDrawerTransitionEnd(event, item.id)}
            >
              <div class="drawer-inner">
                {@render drawerContent(item, true)}
              </div>
            </div>
          </div>
        {/each}
      </div>
    {/if}

    <span class="mh-divider" aria-hidden="true"></span>
    <button
      type="button"
      class="mh-expand-btn"
      title={t('minihub.openMainPanel')}
      aria-label={t('minihub.openMainPanel')}
      onpointerdown={handleExpandPointerDown}
      onclick={handleOpenMainPanel}
    >
      <Icon name="expand-panel" size={12} strokeWidth={2} />
    </button>
  </div>
</main>

<style>
  .minihub-viewport {
    width: 100%;
    height: 100%;
    display: flex;
    align-items: center;
    justify-content: flex-start;
    padding: 9px 16px;
    background: transparent;
    font-variant-numeric: tabular-nums;
    user-select: none;
    -webkit-user-select: none;
  }

  .minihub-viewport[data-anchor='right'] {
    justify-content: flex-end;
  }

  .mh-sizer {
    position: fixed;
    left: -9999px;
    top: 0;
    visibility: hidden;
    pointer-events: none;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    white-space: nowrap;
  }

  .minihub-viewport[data-surface='dark'] {
    --mh-bg: rgba(25, 26, 30, 0.95);
    --mh-shadow:
      0 8px 20px rgba(0, 0, 0, 0.42), 0 0 0 1px rgba(255, 255, 255, 0.11),
      inset 0 1px 0 rgba(255, 255, 255, 0.08);
    --mh-dial-well: radial-gradient(
      circle at 50% 32%,
      rgba(255, 255, 255, 0.055),
      rgba(0, 0, 0, 0.22)
    );
    --mh-dial-ring: inset 0 1px 1px rgba(255, 255, 255, 0.06), 0 1px 2px rgba(0, 0, 0, 0.24);
    --mh-hover: rgba(255, 255, 255, 0.075);
    --mh-pill-bg: rgba(255, 255, 255, 0.09);
    --mh-pill-hover: rgba(255, 255, 255, 0.165);
    --mh-text: #f4f4f6;
    --mh-num: #e8e8ed;
    --mh-sec: #9ca3af;
    --mh-muted: #6b7280;
    --mh-track: rgba(255, 255, 255, 0.135);
    --mh-divider: rgba(255, 255, 255, 0.11);
    --mh-amber: #f5b841;
    --mh-red: #ff6961;
  }

  .minihub-viewport[data-surface='light'] {
    --mh-bg: rgba(252, 252, 254, 0.96);
    --mh-shadow:
      0 8px 20px rgba(15, 23, 42, 0.14), 0 0 0 1px rgba(23, 23, 25, 0.1),
      inset 0 1px 0 rgba(255, 255, 255, 0.92);
    --mh-dial-well: radial-gradient(
      circle at 50% 32%,
      rgba(255, 255, 255, 0.92),
      rgba(23, 23, 25, 0.055)
    );
    --mh-dial-ring: inset 0 1px 1.5px rgba(23, 23, 25, 0.07), 0 1px 0 rgba(255, 255, 255, 0.82);
    --mh-hover: rgba(23, 23, 25, 0.06);
    --mh-pill-bg: rgba(23, 23, 25, 0.068);
    --mh-pill-hover: rgba(23, 23, 25, 0.125);
    --mh-text: #171719;
    --mh-num: #27272a;
    --mh-sec: #686870;
    --mh-muted: #9a9aa2;
    --mh-track: rgba(23, 23, 25, 0.12);
    --mh-divider: rgba(23, 23, 25, 0.095);
    --mh-amber: #d98200;
    --mh-red: #e03e36;
  }

  .minihub-pod {
    display: inline-flex;
    flex: 0 0 auto;
    width: max-content;
    max-width: var(--mh-max-pod-width, calc(100vw - 32px));
    align-items: center;
    gap: 2px;
    padding: 4px 6px;
    border-radius: 999px;
    background: var(--mh-bg);
    color: var(--mh-text);
    box-shadow: var(--mh-shadow);
  }

  .mh-dial-rail {
    position: relative;
    display: inline-flex;
    flex: 0 1 auto;
    min-width: 0;
    align-items: center;
    gap: 2px;
    overflow-x: auto;
    overflow-y: hidden;
    scrollbar-width: none;
  }

  .mh-dial-rail::-webkit-scrollbar {
    display: none;
  }

  .mh-drag-grip {
    width: 12px;
    height: 26px;
    flex: 0 0 auto;
    display: grid;
    place-items: center;
    color: var(--mh-muted);
    opacity: 0.55;
    cursor: grab;
    border-radius: 999px;
    transition:
      opacity 140ms ease,
      color 140ms ease;
  }

  .mh-drag-grip:hover {
    opacity: 1;
    color: var(--mh-sec);
  }

  .mh-empty {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 6px;
    height: 34px;
    padding: 0 8px;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: var(--mh-sec);
    font-size: 11.5px;
    font-weight: 500;
    cursor: pointer;
  }

  .mh-empty:hover {
    background: var(--mh-hover);
    color: var(--mh-text);
  }

  .dial-unit {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    padding: 3px 4px;
    border-radius: 999px;
    cursor: pointer;
    transition: background-color 150ms ease;
  }

  .dial-unit:hover,
  .dial-unit.is-open {
    background: var(--mh-hover);
  }

  .dial-face {
    position: relative;
    width: 38px;
    height: 38px;
    display: grid;
    place-items: center;
    border-radius: 999px;
    background: var(--mh-dial-well);
    box-shadow: var(--mh-dial-ring);
    flex: 0 0 auto;
  }

  .dial-svg {
    transform: rotate(140deg);
  }

  .dial-arc {
    transition:
      stroke-dasharray 260ms cubic-bezier(0.22, 1, 0.36, 1),
      stroke 180ms ease;
  }

  .dial-arc--critical {
    filter: drop-shadow(0 0 2.5px color-mix(in srgb, var(--mh-red) 46%, transparent));
  }

  .dial-mark {
    position: absolute;
    top: 9.5px;
    display: grid;
    place-items: center;
    color: var(--mh-text);
  }

  .dial-number {
    position: absolute;
    bottom: 2.5px;
    font-size: 9.5px;
    font-weight: 650;
    line-height: 1;
    color: var(--mh-num);
  }

  .dial-number--warning {
    color: var(--mh-amber);
  }

  .dial-number--critical {
    color: var(--mh-red);
  }

  .unit-drawer {
    width: 0;
    flex: 0 0 auto;
    opacity: 0;
    overflow: hidden;
    white-space: nowrap;
    transition:
      width 240ms cubic-bezier(0.22, 1, 0.36, 1),
      opacity 180ms ease;
  }

  .dial-unit.is-open .unit-drawer {
    opacity: 1;
  }

  .drawer-inner {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    width: max-content;
    padding: 0 6px 0 7px;
  }

  .drawer-grid {
    display: grid;
    flex: 0 0 auto;
    grid-template-columns: max-content 34px max-content;
    align-items: center;
    column-gap: 6px;
    row-gap: 3px;
    font-size: 10.5px;
    line-height: 13px;
  }

  .grid-label {
    color: var(--mh-sec);
    font-weight: 500;
  }

  .grid-time {
    color: var(--mh-sec);
  }

  .grid-label.is-warning,
  .grid-time.is-warning {
    color: var(--mh-amber);
    font-weight: 600;
  }

  .grid-label.is-critical,
  .grid-time.is-critical {
    color: var(--mh-red);
    font-weight: 600;
  }

  .grid-label.is-locked,
  .grid-time.is-locked,
  .mini-bar-track.is-locked {
    opacity: 0.38;
  }

  .mini-bar-track {
    width: 34px;
    height: 4px;
    border-radius: 999px;
    background: var(--mh-track);
    overflow: hidden;
    flex-shrink: 0;
  }

  .mini-bar-fill {
    display: block;
    height: 100%;
    border-radius: 999px;
    transition:
      width 220ms cubic-bezier(0.22, 1, 0.36, 1),
      background-color 180ms ease;
  }

  .drawer-single {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    gap: 4px;
    font-size: 11px;
    line-height: 15px;
    color: var(--mh-sec);
  }

  .drawer-dot {
    opacity: 0.55;
  }

  .mh-account-pill {
    display: inline-flex;
    align-items: center;
    height: 16px;
    padding: 0 5.5px;
    margin-left: 6px;
    border: 0;
    border-radius: 999px;
    background: var(--mh-pill-bg);
    color: var(--mh-sec);
    font-size: 10px;
    font-weight: 500;
    line-height: 1;
    cursor: pointer;
    flex: 0 0 auto;
    transition:
      background-color 140ms ease,
      color 140ms ease;
  }

  .mh-account-pill:hover {
    background: var(--mh-pill-hover);
    color: var(--mh-text);
  }

  .mh-divider {
    width: 1px;
    height: 18px;
    margin: 0 2px;
    background: var(--mh-divider);
    flex: 0 0 auto;
  }

  .mh-expand-btn {
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 999px;
    display: grid;
    place-items: center;
    background: transparent;
    color: var(--mh-sec);
    cursor: pointer;
    flex: 0 0 auto;
    transition:
      background-color 140ms ease,
      color 140ms ease;
  }

  .mh-expand-btn:hover {
    background: var(--mh-hover);
    color: var(--mh-text);
  }

  :global(html[data-reduced-motion]) .dial-arc,
  :global(html[data-reduced-motion]) .unit-drawer,
  :global(html[data-reduced-motion]) .mini-bar-fill {
    transition: none;
  }
</style>
