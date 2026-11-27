<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { getCurrentWindow } from '@tauri-apps/api/window';
  import {
    getBootstrapState,
    onCatalogState,
    onMiniHubAnchorChanged,
    onSettingsState,
    onUsageState,
    syncMiniHubLayout,
    toggleMainWindowVisibility,
    type MiniHubAnchorEdge,
  } from './backend';
  import Icon from './Icon.svelte';
  import { i18n, t } from './i18n.svelte';
  import { createListenerRegistry } from './listenerRegistry';
  import { emptyProviderCatalog, ProviderCatalogIndex } from './metrics';
  import { buildMiniHubItems, MINIHUB_ARC_GAP_CAPACITY, MINIHUB_ARC_SWEEP_LENGTH } from './miniHub';
  import OpenQuotaMark from './OpenQuotaMark.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import type { SettingsViewState, UsageViewState } from './types';

  const emptyView: UsageViewState = { providers: {} };

  let viewState = $state<UsageViewState>(emptyView);
  let settingsState = $state<SettingsViewState | null>(null);
  let catalog = $state<ProviderCatalogIndex>(emptyProviderCatalog);
  let now = $state(Date.now());
  let systemDark = $state(true);
  let systemReducedMotion = $state(false);
  let anchorEdge = $state<MiniHubAnchorEdge>('left');
  let hoveredId = $state<string | null>(null);
  let pinnedId = $state<string | null>(null);
  let manualAccountIds = $state<Record<string, string>>({});
  let deltaByAccount = $state<Record<string, number>>({});
  let windowExpanded = false;
  let collapseTimer: ReturnType<typeof setTimeout> | undefined;
  let dragCleanup: (() => void) | null = null;
  let suppressClickUntil = 0;
  let podElement = $state<HTMLElement>();

  const previousPercents: Record<string, number> = {};
  const deltaTimers: Record<string, ReturnType<typeof setTimeout>> = {};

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
    // Re-sync layout whenever the set of visible items or language changes.
    void items.length;
    void i18n.locale;
    void tick().then(() => syncBounds(windowExpanded));
  });

  function recordQuotaDeltas(nextState: UsageViewState) {
    if (!settingsState) return;
    const projected = buildMiniHubItems(
      settingsState.settings,
      nextState,
      catalog,
      manualAccountIds,
      now,
      !resolvedDark,
    );
    for (const item of projected) {
      if (item.remainingPercent === null) continue;
      const key = item.selectedAccountId;
      const prev = previousPercents[key];
      previousPercents[key] = item.remainingPercent;
      if (prev !== undefined && item.remainingPercent < prev) {
        const drop = item.remainingPercent - prev;
        deltaByAccount = { ...deltaByAccount, [key]: drop };
        const existingTimer = deltaTimers[key];
        if (existingTimer) clearTimeout(existingTimer);
        deltaTimers[key] = setTimeout(() => {
          const copy = { ...deltaByAccount };
          delete copy[key];
          deltaByAccount = copy;
          delete deltaTimers[key];
        }, 3200);
      }
    }
  }

  function measurePodBounds(): {
    collapsedWidth: number;
    maxExpandedWidth: number;
    height: number;
  } {
    if (!podElement) {
      return { collapsedWidth: 220, maxExpandedWidth: 360, height: 64 };
    }
    const drawers = Array.from(podElement.querySelectorAll<HTMLElement>('.unit-drawer'));
    const openDrawerOccupied = drawers.reduce((sum, el) => {
      const style = window.getComputedStyle(el);
      const ml = Number.parseFloat(style.marginLeft) || 0;
      return sum + el.offsetWidth + ml;
    }, 0);
    const basePodWidth = Math.max(96, podElement.offsetWidth - openDrawerOccupied);
    const inners = Array.from(podElement.querySelectorAll<HTMLElement>('.drawer-inner'));
    const maxDrawerExtra = inners.reduce((max, el) => {
      return Math.max(max, Math.min(188, el.offsetWidth) + 13);
    }, 0);
    const shadowPadX = 24;
    const shadowPadY = 18;
    const collapsedWidth = Math.ceil(basePodWidth + shadowPadX);
    const maxExpandedWidth = Math.ceil(basePodWidth + maxDrawerExtra + shadowPadX);
    const height = Math.ceil(Math.max(46, podElement.offsetHeight) + shadowPadY);
    return { collapsedWidth, maxExpandedWidth, height };
  }

  function syncBounds(expanded: boolean) {
    if (!('__TAURI_INTERNALS__' in window)) return;
    const { collapsedWidth, maxExpandedWidth, height } = measurePodBounds();
    windowExpanded = expanded;
    void syncMiniHubLayout(collapsedWidth, maxExpandedWidth, height, expanded)
      .then((edge) => {
        anchorEdge = edge;
      })
      .catch(() => undefined);
  }

  function expandWindowNow() {
    if (collapseTimer) {
      clearTimeout(collapseTimer);
      collapseTimer = undefined;
    }
    if (!windowExpanded) {
      syncBounds(true);
    }
  }

  function scheduleWindowCollapse() {
    if (collapseTimer) clearTimeout(collapseTimer);
    if (pinnedId !== null || hoveredId !== null) return;
    const delay = reducedMotion ? 20 : 240;
    collapseTimer = setTimeout(() => {
      collapseTimer = undefined;
      if (pinnedId === null && hoveredId === null) {
        syncBounds(false);
      }
    }, delay);
  }

  function handlePodMouseEnter() {
    if (items.length > 0) {
      expandWindowNow();
    }
  }

  function handlePodMouseLeave() {
    hoveredId = null;
    scheduleWindowCollapse();
  }

  function handleDialEnter(id: string) {
    hoveredId = id;
    expandWindowNow();
  }

  function toggleDialPin(id: string) {
    if (Date.now() < suppressClickUntil) return;
    if (pinnedId === id) {
      pinnedId = null;
      if (hoveredId !== id) {
        scheduleWindowCollapse();
      }
    } else {
      pinnedId = id;
      expandWindowNow();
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
    void tick().then(() => syncBounds(true));
  }

  function handleOpenMainPanel(event: MouseEvent) {
    event.stopPropagation();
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
    if (!('__TAURI_INTERNALS__' in window)) return;
    void getCurrentWindow()
      .startDragging()
      .catch(() => undefined)
      .finally(() => {
        setTimeout(() => {
          if (!podElement?.matches(':hover')) {
            hoveredId = null;
            scheduleWindowCollapse();
          }
        }, 80);
      });
  }

  function handleGripPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    event.preventDefault();
    event.stopPropagation();
    startPodWindowDrag();
  }

  function handlePodPointerDown(event: PointerEvent) {
    if (event.button !== 0) return;
    if (event.target instanceof Element && event.target.closest('.mh-drag-grip')) {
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
        hoveredId = null;
        scheduleWindowCollapse();
      }
    };
    window.addEventListener('blur', handleBlur);

    const clock = window.setInterval(() => (now = Date.now()), 30_000);
    const listeners = createListenerRegistry(() => undefined);
    listeners.add(
      onUsageState((state) => {
        recordQuotaDeltas(state);
        viewState = state;
      }),
    );
    listeners.add(
      onSettingsState((state) => {
        settingsState = state;
      }),
    );
    listeners.add(
      onCatalogState((nextCatalog) => {
        catalog = new ProviderCatalogIndex(nextCatalog);
      }),
    );
    listeners.add(
      onMiniHubAnchorChanged((edge) => {
        anchorEdge = edge;
      }),
    );

    void getBootstrapState()
      .then(async (bootstrap) => {
        catalog = new ProviderCatalogIndex(bootstrap.catalog);
        settingsState = bootstrap.settings;
        viewState = bootstrap.usage;
        for (const item of buildMiniHubItems(
          bootstrap.settings.settings,
          bootstrap.usage,
          catalog,
          manualAccountIds,
          now,
          !resolvedDark,
        )) {
          if (item.remainingPercent !== null) {
            previousPercents[item.selectedAccountId] = item.remainingPercent;
          }
        }
        await tick();
        syncBounds(false);
      })
      .catch(() => undefined);

    return () => {
      clearPendingDrag();
      if (collapseTimer) clearTimeout(collapseTimer);
      for (const key of Object.keys(deltaTimers)) {
        clearTimeout(deltaTimers[key]);
        delete deltaTimers[key];
      }
      window.clearInterval(clock);
      window.removeEventListener('blur', handleBlur);
      darkQuery.removeEventListener('change', onDarkChange);
      motionQuery.removeEventListener('change', onMotionChange);
      listeners.dispose();
    };
  });
</script>

<main
  class="minihub-viewport"
  data-anchor={anchorEdge}
  data-surface={resolvedDark ? 'dark' : 'light'}
  aria-label={t('minihub.ariaLabel')}
  oncontextmenu={(event) => event.preventDefault()}
>
  <!-- svelte-ignore a11y_no_static_element_interactions -->
  <div
    class="minihub-pod"
    bind:this={podElement}
    onmouseenter={handlePodMouseEnter}
    onmouseleave={handlePodMouseLeave}
    onpointerdown={handlePodPointerDown}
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
      {#each items as item (item.id)}
        {@const isOpen = hoveredId === item.id || pinnedId === item.id}
        {@const isPinned = pinnedId === item.id}
        {@const delta = deltaByAccount[item.selectedAccountId]}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div
          class="dial-unit"
          class:is-open={isOpen}
          class:is-pinned={isPinned}
          onmouseenter={() => handleDialEnter(item.id)}
          onclick={() => toggleDialPin(item.id)}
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

          <div class="unit-drawer" aria-hidden={!isOpen}>
            <div class="drawer-inner">
              <div class="drawer-top">
                <span class="drawer-name">{item.displayName}</span>
                {#if item.activeAccountLabel}
                  <button
                    type="button"
                    class="mh-account-pill"
                    title={t('minihub.switchAccount', { label: item.activeAccountLabel })}
                    aria-label={t('minihub.switchAccount', { label: item.activeAccountLabel })}
                    onclick={(event) => cycleAccount(event, item.id)}
                  >
                    <span>{item.activeAccountLabel}</span>
                    <span class="mh-account-pill__arrow" aria-hidden="true">↻</span>
                  </button>
                {/if}
                {#if delta !== undefined}
                  <span class="mh-delta">{delta}%</span>
                {/if}
              </div>
              <div class="drawer-sub">{item.sublineText}</div>
            </div>
          </div>
        </div>
      {/each}
    {/if}

    <span class="mh-divider" aria-hidden="true"></span>
    <button
      type="button"
      class="mh-expand-btn"
      title={t('minihub.openMainPanel')}
      aria-label={t('minihub.openMainPanel')}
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
    padding: 9px 12px;
    background: transparent;
    font-family: var(--font-sans);
    font-variant-numeric: tabular-nums;
    user-select: none;
    -webkit-user-select: none;
  }

  .minihub-viewport[data-anchor='right'] {
    justify-content: flex-end;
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
    --mh-hover: rgba(255, 255, 255, 0.065);
    --mh-pinned: rgba(255, 255, 255, 0.09);
    --mh-pill-bg: rgba(255, 255, 255, 0.085);
    --mh-pill-hover: rgba(255, 255, 255, 0.16);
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
    --mh-hover: rgba(23, 23, 25, 0.048);
    --mh-pinned: rgba(23, 23, 25, 0.072);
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
    align-items: center;
    gap: 2px;
    padding: 4px 6px;
    border-radius: 999px;
    background: var(--mh-bg);
    color: var(--mh-text);
    box-shadow: var(--mh-shadow);
  }

  .mh-drag-grip {
    width: 12px;
    height: 26px;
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

  .dial-unit.is-pinned {
    background: var(--mh-pinned);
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
    flex-shrink: 0;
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
    max-width: 0;
    opacity: 0;
    overflow: hidden;
    white-space: nowrap;
    transition:
      max-width 220ms cubic-bezier(0.22, 1, 0.36, 1),
      opacity 160ms ease,
      margin-left 200ms cubic-bezier(0.22, 1, 0.36, 1),
      padding-right 200ms cubic-bezier(0.22, 1, 0.36, 1);
  }

  .dial-unit.is-open .unit-drawer {
    max-width: 188px;
    opacity: 1;
    margin-left: 7px;
    padding-right: 6px;
  }

  .drawer-inner {
    width: max-content;
    max-width: 188px;
  }

  .drawer-top {
    display: flex;
    align-items: center;
    gap: 5px;
    line-height: 15px;
  }

  .drawer-name {
    font-size: 12px;
    font-weight: 600;
    color: var(--mh-text);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mh-account-pill {
    display: inline-flex;
    align-items: center;
    gap: 2.5px;
    height: 15px;
    padding: 0 5.5px;
    border: 0;
    border-radius: 999px;
    background: var(--mh-pill-bg);
    color: var(--mh-sec);
    font-size: 10px;
    font-weight: 500;
    line-height: 1;
    cursor: pointer;
    transition:
      background-color 140ms ease,
      color 140ms ease;
  }

  .mh-account-pill:hover {
    background: var(--mh-pill-hover);
    color: var(--mh-text);
  }

  .mh-account-pill__arrow {
    font-size: 9px;
    opacity: 0.68;
  }

  .mh-delta {
    display: inline-flex;
    align-items: center;
    height: 15px;
    padding: 0 4.5px;
    border-radius: 999px;
    font-size: 10px;
    font-weight: 600;
    line-height: 1;
    color: var(--mh-amber);
    background: color-mix(in srgb, var(--mh-amber) 16%, transparent);
  }

  .drawer-sub {
    margin-top: 1px;
    font-size: 10.5px;
    line-height: 14px;
    color: var(--mh-sec);
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .mh-divider {
    width: 1px;
    height: 18px;
    margin: 0 2px;
    background: var(--mh-divider);
    flex-shrink: 0;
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
    flex-shrink: 0;
    transition:
      background-color 140ms ease,
      color 140ms ease;
  }

  .mh-expand-btn:hover {
    background: var(--mh-hover);
    color: var(--mh-text);
  }

  :global(html[data-reduced-motion]) .dial-arc,
  :global(html[data-reduced-motion]) .unit-drawer {
    transition: none;
  }
</style>
