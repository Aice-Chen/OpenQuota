import { currentMonitor, getCurrentWindow } from '@tauri-apps/api/window';
import { fitPanelToContent } from './backend';
import { springMotion } from './motion';
import { panelTargetHeight, screenPanelHeight, shouldDeferPanelFit } from './panelSizing';

export type AppScreen = 'dashboard' | 'customize' | 'settings' | `provider:${string}`;

interface WindowControllerOptions {
  screen: () => AppScreen;
  refreshing: () => boolean;
  reordering: () => boolean;
  automatic: () => boolean;
  reducedMotion: () => boolean;
  onError: (message: string) => void;
}

function cssPixels(value: string) {
  const parsed = Number.parseFloat(value);
  return Number.isFinite(parsed) ? parsed : 0;
}

export function createWindowController(options: WindowControllerOptions) {
  let measureFrame = 0;
  let resizeFrame = 0;
  let resizeGeneration = 0;
  let resizeAvailable = true;
  let contentMorphActive = false;
  let contentMorphTimer: ReturnType<typeof setTimeout> | undefined;
  let resizeInFlight = false;
  let pendingResizeHeight: number | null = null;
  let cachedWorkAreaHeight: number | null = null;
  let dashboardBodyHeight: number | null = null;
  let forceNextFit = false;

  function shouldDeferNativeResize() {
    if (options.reordering()) return true;
    if (forceNextFit || contentMorphActive) return false;
    return shouldDeferPanelFit(options.screen(), options.refreshing());
  }

  function syncPopoverLockedHeight(lockedHeight: number | null, visibleHeight?: number) {
    if (typeof document === 'undefined') return;
    if (visibleHeight !== undefined) {
      document.documentElement.style.setProperty('--visible-panel-height', `${visibleHeight}px`);
    }
    const popover = document.querySelector<HTMLElement>('.popover');
    if (!popover) return;
    if (lockedHeight !== null) {
      popover.style.setProperty('--panel-locked-height', `${lockedHeight}px`);
    } else {
      popover.style.removeProperty('--panel-locked-height');
    }
  }

  function cancelPendingResize() {
    if (typeof window === 'undefined') return;
    window.cancelAnimationFrame(resizeFrame);
    pendingResizeHeight = null;
    resizeGeneration += 1;
    if (options.screen() !== 'settings') {
      syncPopoverLockedHeight(null);
    }
  }

  function refreshMonitor() {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return;
    void currentMonitor()
      .then((monitor) => {
        if (monitor) {
          cachedWorkAreaHeight = monitor.workArea.size.height / monitor.scaleFactor;
        }
      })
      .catch(() => undefined);
  }

  async function resolveWorkAreaHeight() {
    if (cachedWorkAreaHeight !== null) return cachedWorkAreaHeight;
    const monitor = await currentMonitor().catch(() => null);
    if (monitor) {
      cachedWorkAreaHeight = monitor.workArea.size.height / monitor.scaleFactor;
      return cachedWorkAreaHeight;
    }
    return window.screen.availHeight;
  }

  function invalidateDashboardHeight() {
    dashboardBodyHeight = null;
  }

  function requestImmediateFit() {
    forceNextFit = true;
    scheduleFit();
  }

  function beginContentMorph() {
    if (typeof window === 'undefined') return;
    forceNextFit = true;
    cancelPendingResize();
    window.clearTimeout(contentMorphTimer);
    contentMorphActive = options.automatic() && !options.reducedMotion();
    if (!contentMorphActive) {
      scheduleFit();
      return;
    }
    const duration = springMotion(false).duration;
    contentMorphTimer = window.setTimeout(() => {
      contentMorphActive = false;
      scheduleFit();
    }, duration + 34);
  }

  function scheduleFit() {
    if (typeof window === 'undefined') return;
    if (options.reordering()) {
      window.cancelAnimationFrame(measureFrame);
      cancelPendingResize();
      return;
    }
    if (shouldDeferNativeResize()) {
      cancelPendingResize();
    }
    window.cancelAnimationFrame(measureFrame);
    measureFrame = window.requestAnimationFrame(() => void fit());
  }

  function fitFromObserver() {
    if (typeof window === 'undefined') return;
    if (contentMorphActive && cachedWorkAreaHeight !== null && !options.reordering()) {
      window.cancelAnimationFrame(measureFrame);
      void fit();
      return;
    }
    scheduleFit();
  }

  async function fit() {
    if (options.reordering()) return;
    const screen = options.screen();
    const page = document.querySelector<HTMLElement>(`.screen-page[data-screen="${screen}"]`);
    const content = document.querySelector<HTMLElement>('.content');
    const stage = document.querySelector<HTMLElement>('.screen-stage');
    const header = document.querySelector<HTMLElement>('.screen-header');
    const footer = document.querySelector<HTMLElement>('.footer');
    const dragger = document.querySelector<HTMLElement>('.panel-resize-dragger');
    const floatingChrome = document.querySelector<HTMLElement>('.floating-chrome');
    if (!page || !content || !stage) return;

    const renderedHeight = page.getBoundingClientRect().height;
    const pageHeight = renderedHeight > 0 ? renderedHeight : page.offsetHeight || page.scrollHeight;
    stage.style.height = `${pageHeight}px`;

    if (shouldDeferNativeResize()) return;
    forceNextFit = false;

    if (!options.automatic() || !('__TAURI_INTERNALS__' in window) || !resizeAvailable) return;

    const contentStyle = window.getComputedStyle(content);
    const contentPadding =
      cssPixels(contentStyle.paddingTop) + cssPixels(contentStyle.paddingBottom);
    const chromeHeight = floatingChrome?.offsetHeight ?? 0;
    const idealHeight =
      pageHeight +
      contentPadding +
      (header?.offsetHeight ?? 0) +
      (footer?.offsetHeight ?? 0) +
      (dragger?.offsetHeight ?? 0) +
      chromeHeight;
    const workAreaHeight =
      cachedWorkAreaHeight !== null ? cachedWorkAreaHeight : await resolveWorkAreaHeight();
    const contentTarget = panelTargetHeight(idealHeight, workAreaHeight);
    if (screen === 'dashboard') dashboardBodyHeight = contentTarget - chromeHeight;

    let current: number | null = null;
    if (screen === 'settings' && dashboardBodyHeight === null) {
      const appWindow = getCurrentWindow();
      const scale = await appWindow.scaleFactor();
      current = (await appWindow.innerSize()).height / scale;
    }
    const dashboardTarget = panelTargetHeight(
      (dashboardBodyHeight ?? Math.round(current ?? contentTarget) - chromeHeight) + chromeHeight,
      workAreaHeight,
    );
    const target = screenPanelHeight(screen, contentTarget, dashboardTarget);

    if (options.reducedMotion() || contentMorphActive) {
      ++resizeGeneration;
      window.cancelAnimationFrame(resizeFrame);
      syncPopoverLockedHeight(screen === 'settings' ? target : null, target);
      await resize(target);
      return;
    }

    if (current === null) {
      const appWindow = getCurrentWindow();
      const scale = await appWindow.scaleFactor();
      current = (await appWindow.innerSize()).height / scale;
    }
    const generation = ++resizeGeneration;
    window.cancelAnimationFrame(resizeFrame);
    if (Math.abs(current - target) < 1) {
      syncPopoverLockedHeight(screen === 'settings' ? target : null, target);
      return;
    }

    const started = performance.now();
    const motion = springMotion(false);
    const animate = (time: number) => {
      if (generation !== resizeGeneration || !options.automatic()) return;
      const progress = Math.min(1, (time - started) / motion.duration);
      const eased = motion.easing(progress);
      const nextHeight = Math.round(current + (target - current) * eased);
      syncPopoverLockedHeight(
        progress < 1 || options.screen() === 'settings' ? nextHeight : null,
        nextHeight,
      );
      void resize(nextHeight);
      if (progress < 1) resizeFrame = window.requestAnimationFrame(animate);
    };
    resizeFrame = window.requestAnimationFrame(animate);
  }

  async function resize(height: number) {
    pendingResizeHeight = height;
    if (resizeInFlight) return;
    resizeInFlight = true;
    try {
      while (pendingResizeHeight !== null && resizeAvailable && options.automatic()) {
        const nextHeight = pendingResizeHeight;
        pendingResizeHeight = null;
        await fitPanelToContent(nextHeight);
      }
    } catch {
      pendingResizeHeight = null;
      resizeAvailable = false;
      options.onError('OpenQuota window could not adapt to its content.');
    } finally {
      resizeInFlight = false;
    }
  }

  return {
    beginContentMorph,
    fitFromObserver,
    invalidateDashboardHeight,
    refreshMonitor,
    requestImmediateFit,
    scheduleFit,
    dispose() {
      window.clearTimeout(contentMorphTimer);
      contentMorphActive = false;
      forceNextFit = false;
      cachedWorkAreaHeight = null;
      window.cancelAnimationFrame(measureFrame);
      cancelPendingResize();
      if (typeof document !== 'undefined') {
        document.documentElement.style.removeProperty('--visible-panel-height');
        document
          .querySelector<HTMLElement>('.popover')
          ?.style.removeProperty('--panel-locked-height');
      }
    },
  };
}
