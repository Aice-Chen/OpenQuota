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
  let activeId = $state<string | null>(null);
  let manualAccountIds = $state<Record<string, string>>({});
  let pointerInsidePod = false;
  let pointerDialId: string | null = null;
  let windowExpanded = false;
  let expandPromise: Promise<void> | null = null;
  let collapseTimer: ReturnType<typeof setTimeout> | undefined;
  let dragCleanup: (() => void) | null = null;
  let suppressClickUntil = 0;
  let podElement = $state<HTMLElement>();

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
    void tick().then(() => {
      void syncBounds(windowExpanded);
    });
  });

  function computeIntrinsicPodBounds(
    pod: HTMLElement | undefined,
    itemCount: number,
  ): { collapsedWidth: number; maxExpandedWidth: number; height: number } {
    if (!pod) {
      return { collapsedWidth: 236, maxExpandedWidth: 420, height: 66 };
    }
    const podPadX = 12; // 6px left + 6px right
    const gripWidth = 12;
    const dividerWidth = 5; // 1px width + 2px left/right margin
    const expandBtnWidth = 26;
    const dialCollapsedWidth = 46; // 38px dial + 4px left/right unit padding
    const childCount = pod.children.length;
    const totalGaps = Math.max(0, childCount - 1) * 2;

    let middleCollapsed: number;
    if (itemCount > 0) {
      middleCollapsed = itemCount * dialCollapsedWidth;
    } else {
      const emptyEl = pod.querySelector<HTMLElement>('.mh-empty');
      middleCollapsed = emptyEl ? Math.ceil(emptyEl.scrollWidth) + 16 : 96;
    }

    const basePodWidth =
      podPadX + gripWidth + middleCollapsed + dividerWidth + expandBtnWidth + totalGaps;

    const inners = Array.from(pod.querySelectorAll<HTMLElement>('.drawer-inner'));
    const maxDrawerExtra = inners.reduce((max, el) => {
      const rectWidth = el.getBoundingClientRect().width;
      const rawWidth = Math.ceil(Math.max(el.offsetWidth, el.scrollWidth, rectWidth));
      // 7px margin-left + 6px padding-right + 7px subpixel/DPI safety
      return Math.max(max, rawWidth + 20);
    }, 0);

    const shadowPadX = 28; // 14px left + 14px right viewport padding for shadow
    const expandedBufferX = maxDrawerExtra > 0 ? 16 : 0;
    const shadowPadY = 20;
    const podHeight = Math.max(46, Math.ceil(pod.getBoundingClientRect().height || 46));
    const liveScrollBound = Math.ceil(pod.scrollWidth + shadowPadX + 8);

    return {
      collapsedWidth: Math.ceil(basePodWidth + shadowPadX),
      maxExpandedWidth: Math.max(
        Math.ceil(basePodWidth + maxDrawerExtra + shadowPadX + expandedBufferX),
        liveScrollBound,
      ),
      height: Math.ceil(podHeight + shadowPadY),
    };
  }

  async function syncBounds(expanded: boolean): Promise<void> {
    windowExpanded = expanded;
    if (!('__TAURI_INTERNALS__' in window)) return;
    const { collapsedWidth, maxExpandedWidth, height } = computeIntrinsicPodBounds(
      podElement,
      items.length,
    );
    try {
      const edge = await syncMiniHubLayout(collapsedWidth, maxExpandedWidth, height, expanded);
      anchorEdge = edge;
    } catch {
      // Ignore transient IPC errors during shutdown.
    }
  }

  function ensureExpandedWindow(): Promise<void> {
    if (collapseTimer) {
      clearTimeout(collapseTimer);
      collapseTimer = undefined;
    }
    if (windowExpanded && !expandPromise) {
      return Promise.resolve();
    }
    if (!expandPromise) {
      const pending = syncBounds(true).finally(() => {
        if (expandPromise === pending) {
          expandPromise = null;
        }
      });
      expandPromise = pending;
    }
    return expandPromise;
  }

  function resetPodExpansionState() {
    pointerInsidePod = false;
    pointerDialId = null;
    activeId = null;
    if (collapseTimer) clearTimeout(collapseTimer);
    const delay = reducedMotion ? 20 : 240;
    collapseTimer = setTimeout(() => {
      collapseTimer = undefined;
      if (!pointerInsidePod && activeId === null) {
        void syncBounds(false);
      }
    }, delay);
  }

  function handlePodMouseEnter() {
    pointerInsidePod = true;
    if (items.length > 0) {
      void ensureExpandedWindow();
    }
  }

  function handlePodMouseLeave() {
    resetPodExpansionState();
  }

  function handleDialEnter(id: string) {
    pointerInsidePod = true;
    pointerDialId = id;
    if (windowExpanded && !expandPromise) {
      activeId = id;
      return;
    }
    void ensureExpandedWindow().then(() => {
      if (pointerInsidePod && pointerDialId === id) {
        activeId = id;
      }
    });
  }

  function handleDialLeave(id: string) {
    if (pointerDialId === id) {
      pointerDialId = null;
    }
  }

  function handleDialClick(id: string) {
    if (Date.now() < suppressClickUntil) return;
    if (activeId === id) {
      activeId = null;
    } else {
      pointerInsidePod = true;
      pointerDialId = id;
      void ensureExpandedWindow().then(() => {
        if (pointerInsidePod) {
          activeId = id;
        }
      });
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
      void syncBounds(true);
    });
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
            resetPodExpansionState();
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
        resetPodExpansionState();
      }
    };
    window.addEventListener('blur', handleBlur);

    const clock = window.setInterval(() => (now = Date.now()), 30_000);
    const listeners = createListenerRegistry(() => undefined);
    listeners.add(onUsageState((state) => (viewState = state)));
    listeners.add(onSettingsState((state) => (settingsState = state)));
    listeners.add(
      onCatalogState((nextCatalog) => {
        catalog = new ProviderCatalogIndex(nextCatalog);
      }),
    );
    listeners.add(onMiniHubAnchorChanged((edge) => (anchorEdge = edge)));

    void getBootstrapState()
      .then(async (bootstrap) => {
        catalog = new ProviderCatalogIndex(bootstrap.catalog);
        settingsState = bootstrap.settings;
        viewState = bootstrap.usage;
        await tick();
        await syncBounds(false);
      })
      .catch(() => undefined);

    return () => {
      clearPendingDrag();
      if (collapseTimer) clearTimeout(collapseTimer);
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
        {@const isOpen = activeId === item.id}
        <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
        <div
          class="dial-unit"
          class:is-open={isOpen}
          aria-label={item.ariaName}
          onmouseenter={() => handleDialEnter(item.id)}
          onmouseleave={() => handleDialLeave(item.id)}
          onclick={() => handleDialClick(item.id)}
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
              {#if item.rows.length >= 2}
                <div class="drawer-grid">
                  {#each item.rows as row (row.id)}
                    <span
                      class="grid-label"
                      class:is-locked={row.locked}
                      class:is-warning={!row.locked && row.severity === 'warning'}
                      class:is-critical={!row.locked && row.severity === 'critical'}
                      >{row.shortLabel}</span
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
                      class:is-critical={!row.locked && row.severity === 'critical'}
                      >{row.resetToken}</span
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
                <button
                  type="button"
                  class="mh-account-pill"
                  title={t('minihub.switchAccount', { label: item.activeAccountLabel })}
                  aria-label={t('minihub.switchAccount', { label: item.activeAccountLabel })}
                  onclick={(event) => cycleAccount(event, item.id)}
                >
                  {item.activeAccountLabel}
                </button>
              {/if}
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
    padding: 9px 14px;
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
    max-width: 420px;
    opacity: 1;
    margin-left: 7px;
    padding-right: 6px;
  }

  .drawer-inner {
    display: inline-flex;
    flex: 0 0 auto;
    align-items: center;
    width: max-content;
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
