import { currentMonitor, getCurrentWindow } from '@tauri-apps/api/window';
import { fitPanelToContent } from './backend';
import { slideMotion } from './motion';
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
  let cachedScaleFactor: number | null = null;
  let lastMorphTargetHeight: number | null = null;
  let dashboardBodyHeight: number | null = null;
  let forceNextFit = false;

  function shouldDeferNativeResize() {
    if (options.reordering()) return true;
    if (forceNextFit || contentMorphActive) return false;
    return shouldDeferPanelFit(options.screen(), options.refreshing());
  }

  function cancelPendingResize() {
    if (typeof window === 'undefined') return;
    window.cancelAnimationFrame(resizeFrame);
    pendingResizeHeight = null;
    resizeGeneration += 1;
  }

  function refreshMonitor() {
    if (typeof window === 'undefined' || !('__TAURI_INTERNALS__' in window)) return;
    void currentMonitor()
      .then((monitor) => {
        if (monitor) {
          cachedScaleFactor = monitor.scaleFactor > 0 ? monitor.scaleFactor : 1;
          cachedWorkAreaHeight = monitor.workArea.size.height / cachedScaleFactor;
        }
      })
      .catch(() => undefined);
  }

  async function resolveMonitorMetrics() {
    if (cachedWorkAreaHeight !== null && cachedScaleFactor !== null) {
      return { workAreaHeight: cachedWorkAreaHeight, scaleFactor: cachedScaleFactor };
    }
    const monitor = await currentMonitor().catch(() => null);
    if (monitor) {
      cachedScaleFactor = monitor.scaleFactor > 0 ? monitor.scaleFactor : 1;
      cachedWorkAreaHeight = monitor.workArea.size.height / cachedScaleFactor;
      return { workAreaHeight: cachedWorkAreaHeight, scaleFactor: cachedScaleFactor };
    }
    const fallbackScale = window.devicePixelRatio > 0 ? window.devicePixelRatio : 1;
    return { workAreaHeight: window.screen.availHeight, scaleFactor: fallbackScale };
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
    lastMorphTargetHeight = null;
    cancelPendingResize();
    window.clearTimeout(contentMorphTimer);
    contentMorphActive = options.automatic() && !options.reducedMotion();
    if (!contentMorphActive) {
      scheduleFit();
      return;
    }
    const duration = slideMotion(false).duration;
    contentMorphTimer = window.setTimeout(() => {
      contentMorphActive = false;
      lastMorphTargetHeight = null;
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
    if (
      contentMorphActive &&
      cachedWorkAreaHeight !== null &&
      cachedScaleFactor !== null &&
      !options.reordering()
    ) {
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
    const { workAreaHeight, scaleFactor } =
      cachedWorkAreaHeight !== null && cachedScaleFactor !== null
        ? { workAreaHeight: cachedWorkAreaHeight, scaleFactor: cachedScaleFactor }
        : await resolveMonitorMetrics();
    const contentTarget = panelTargetHeight(idealHeight, workAreaHeight, scaleFactor);
    if (screen === 'dashboard') dashboardBodyHeight = contentTarget - chromeHeight;

    let current: number | null = null;
    if (screen === 'settings' && dashboardBodyHeight === null) {
      const appWindow = getCurrentWindow();
      const scale = await appWindow.scaleFactor();
      current = (await appWindow.innerSize()).height / scale;
    }
    const dashboardTarget = panelTargetHeight(
      (dashboardBodyHeight ?? (current ?? contentTarget) - chromeHeight) + chromeHeight,
      workAreaHeight,
      scaleFactor,
    );
    const target = screenPanelHeight(screen, contentTarget, dashboardTarget);

    if (options.reducedMotion() || contentMorphActive) {
      ++resizeGeneration;
      window.cancelAnimationFrame(resizeFrame);
      if (contentMorphActive && lastMorphTargetHeight === target) return;
      if (contentMorphActive) lastMorphTargetHeight = target;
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
    if (Math.abs(current - target) < 1 / scaleFactor) return;

    const started = performance.now();
    const motion = slideMotion(false);
    let lastAnimatedHeight: number | null = null;
    const animate = (time: number) => {
      if (generation !== resizeGeneration || !options.automatic()) return;
      const progress = Math.min(1, (time - started) / motion.duration);
      const eased = motion.easing(progress);
      const nextHeight = panelTargetHeight(
        current + (target - current) * eased,
        workAreaHeight,
        scaleFactor,
      );
      if (nextHeight !== lastAnimatedHeight) {
        lastAnimatedHeight = nextHeight;
        void resize(nextHeight);
      }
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
      cachedScaleFactor = null;
      lastMorphTargetHeight = null;
      window.cancelAnimationFrame(measureFrame);
      cancelPendingResize();
    },
  };
}
