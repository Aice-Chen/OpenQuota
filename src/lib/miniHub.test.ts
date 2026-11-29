import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { i18n } from './i18n.svelte';
import { ProviderCatalogIndex } from './metrics';
import {
  buildMiniHubItems,
  computeRailScrollTarget,
  formatMiniHubCompactDuration,
  formatMiniHubResetToken,
  miniHubBrandColor,
  miniHubShortQuotaLabel,
} from './miniHub';
import componentCss from '../styles/components.css?raw';
import MiniHubApp from './MiniHubApp.svelte';
import { antigravityState, providerCatalog, settingsState } from '../test/appFixtures';
import type { ProviderDefinition, QuotaWindow, SettingsViewState, UsageViewState } from './types';

const invokeMock = vi.fn();
const eventListeners = new Map<string, (event: { payload: unknown }) => void>();
const listenMock = vi.fn((name: string, cb: (event: { payload: unknown }) => void) => {
  eventListeners.set(name, cb);
  return Promise.resolve(() => {
    eventListeners.delete(name);
  });
});

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: (name: string, cb: (event: { payload: unknown }) => void) => listenMock(name, cb),
}));

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    startDragging: vi.fn(() => Promise.resolve()),
  }),
}));

describe('miniHub Scheme 1 projection, bottleneck takeover, and terse tokens', () => {
  const now = Date.parse('2026-07-10T12:00:00.000Z');

  beforeEach(() => {
    i18n.setPreference('zhCn');
    invokeMock.mockReset();
    eventListeners.clear();
  });

  afterEach(() => {
    cleanup();
  });

  it('removes the 320px main-panel max-width cap on html.minihub-root so >=520px canvas never clips', () => {
    expect(componentCss).toMatch(
      /html\.minihub-root,\s*html\.minihub-root body,\s*html\.minihub-root #app\s*\{\s*max-width:\s*none;\s*\}/s,
    );
  });

  it('strips redundant self-provider prefixes while preserving multi-model pool labels', () => {
    expect(miniHubShortQuotaLabel('Codex · Week', 'codex')).toBe('Week');
    expect(miniHubShortQuotaLabel('Claude · 5h', 'claude@51f5c0f9')).toBe('5h');
    expect(miniHubShortQuotaLabel('Claude · Week', 'claude')).toBe('Week');
    expect(miniHubShortQuotaLabel('Gemini · 5h', 'antigravity')).toBe('Gemini · 5h');
    expect(miniHubShortQuotaLabel('Gemini · Week', 'antigravity')).toBe('Gemini · Week');
  });

  it('formats compact reset tokens with zero explanatory prose', () => {
    expect(formatMiniHubCompactDuration(45 * 60)).toBe('45m');
    expect(formatMiniHubCompactDuration((2 * 60 + 15) * 60)).toBe('2h 15m');
    expect(formatMiniHubCompactDuration(3 * 3600)).toBe('3h');
    expect(formatMiniHubCompactDuration((1 * 24 + 18) * 3600)).toBe('1d 18h');
    expect(formatMiniHubCompactDuration(12 * 24 * 3600)).toBe('12d');

    const activeQuota: QuotaWindow = {
      id: 'session',
      label: 'Session',
      usedPercent: 32,
      resetsAt: new Date(now + 135 * 60 * 1000).toISOString(),
      periodSeconds: 18_000,
      format: 'percent',
      usedValue: null,
      limitValue: null,
      estimated: false,
    };
    expect(formatMiniHubResetToken(activeQuota, true, now)).toBe('2h 15m');

    const imminentQuota: QuotaWindow = {
      ...activeQuota,
      resetsAt: new Date(now + 20 * 1000).toISOString(),
    };
    expect(formatMiniHubResetToken(imminentQuota, true, now)).toBe('<1m');

    const freshQuota: QuotaWindow = {
      ...activeQuota,
      usedPercent: 0,
    };
    expect(formatMiniHubResetToken(freshQuota, true, now)).toBe('—');
  });

  it('keeps short cycle on healthy mid-week, takes over when long cycle <= 25% or 0%, and locks short bar at 0%', () => {
    const baseClaude = providerCatalog.providers.find(
      (p) => p.id === 'claude',
    ) as ProviderDefinition;
    const catalog = new ProviderCatalogIndex({
      ...providerCatalog,
      providers: [
        ...providerCatalog.providers,
        {
          ...baseClaude,
          id: 'claude@deadbeef',
          displayName: 'Claude — 备用',
          metrics: baseClaude.metrics.map((m) => ({
            ...m,
            id: m.id.replace('claude.', 'claude@deadbeef.'),
          })),
        },
      ],
    });

    const customSettings: SettingsViewState['settings'] = {
      ...settingsState.settings,
      accountNames: {
        claude: '主力',
        'claude@deadbeef': '备用',
      },
      providers: [
        {
          id: 'codex',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'codex.session', enabled: true, section: 'alwaysVisible', pinned: true },
            { id: 'codex.weekly', enabled: true, section: 'alwaysVisible', pinned: true },
          ],
        },
        {
          id: 'claude',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'claude.session', enabled: true, section: 'alwaysVisible', pinned: true },
            { id: 'claude.weekly', enabled: true, section: 'alwaysVisible', pinned: false },
          ],
        },
        {
          id: 'claude@deadbeef',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            {
              id: 'claude@deadbeef.session',
              enabled: true,
              section: 'alwaysVisible',
              pinned: true,
            },
          ],
        },
        {
          id: 'antigravity',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [],
        },
      ],
    };

    const makeUsage = (codex5hUsed: number, codexWeekUsed: number): UsageViewState => ({
      providers: {
        codex: {
          ...antigravityState,
          snapshot: {
            ...antigravityState.snapshot!,
            providerId: 'codex',
            plan: 'Plus',
            quotas: [
              {
                id: 'session',
                label: 'Session',
                usedPercent: codex5hUsed,
                resetsAt: new Date(now + 45 * 60 * 1000).toISOString(),
                periodSeconds: 18_000,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
              {
                id: 'weekly',
                label: 'Weekly',
                usedPercent: codexWeekUsed,
                resetsAt: new Date(now + 42 * 3600 * 1000).toISOString(),
                periodSeconds: 604_800,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
            ],
          },
        },
        claude: {
          ...antigravityState,
          snapshot: {
            ...antigravityState.snapshot!,
            providerId: 'claude',
            plan: 'Max 5x',
            quotas: [
              {
                id: 'session',
                label: 'Session',
                usedPercent: 32,
                resetsAt: new Date(now + 135 * 60 * 1000).toISOString(),
                periodSeconds: 18_000,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
              {
                id: 'weekly',
                label: 'Weekly',
                usedPercent: 18,
                resetsAt: new Date(now + 4 * 86400 * 1000).toISOString(),
                periodSeconds: 604_800,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
            ],
          },
        },
        'claude@deadbeef': {
          ...antigravityState,
          snapshot: {
            ...antigravityState.snapshot!,
            providerId: 'claude@deadbeef',
            plan: 'Pro',
            quotas: [
              {
                id: 'session',
                label: 'Session',
                usedPercent: 6,
                resetsAt: new Date(now + 240 * 60 * 1000).toISOString(),
                periodSeconds: 18_000,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
            ],
          },
        },
        antigravity: {
          ...antigravityState,
          snapshot: {
            ...antigravityState.snapshot!,
            providerId: 'antigravity',
            plan: 'Pro',
            quotas: [
              {
                id: 'claudePool',
                label: 'Claude',
                usedPercent: 20, // 80% remaining, 5h pool
                resetsAt: new Date(now + 120 * 60 * 1000).toISOString(),
                periodSeconds: 18_000,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
              {
                id: 'proPool',
                label: 'Pro',
                usedPercent: 100, // 0% remaining, equal 5h pool (not a weekly parent cap!)
                resetsAt: new Date(now + 90 * 60 * 1000).toISOString(),
                periodSeconds: 18_000,
                format: 'percent',
                usedValue: null,
                limitValue: null,
                estimated: false,
              },
            ],
          },
        },
      },
    });

    // Scenario 2 (Mid-week healthy: 5h=92% left, Week=36% left -> dial stays on 5h '92')
    const midweek = buildMiniHubItems(customSettings, makeUsage(8, 64), catalog, {}, now, false);
    expect(midweek[0].dialNumber).toBe('92');
    expect(midweek[0].ringColor).toBe(miniHubBrandColor('codex', false));
    expect(midweek[0].rows[0].locked).toBe(false);
    expect(midweek[0].rows[1].locked).toBe(false);

    // Scenario 3 (Week low: 5h=85% left, Week=8% left -> dial takes over '8' critical red)
    const weekLow = buildMiniHubItems(customSettings, makeUsage(15, 92), catalog, {}, now, false);
    expect(weekLow[0].dialNumber).toBe('8');
    expect(weekLow[0].severity).toBe('critical');
    expect(weekLow[0].ringColor).toBe('var(--mh-red)');
    expect(weekLow[0].rows[0].locked).toBe(false);

    // Scenario 4 (Week exhausted: 5h=90% left, Week=0% left -> dial '0' red AND 5h row locked/muted!)
    const exhausted = buildMiniHubItems(
      customSettings,
      makeUsage(10, 100),
      catalog,
      {},
      now,
      false,
    );
    expect(exhausted[0].dialNumber).toBe('0');
    expect(exhausted[0].severity).toBe('critical');
    expect(exhausted[0].rows[0].locked).toBe(true);
    expect(exhausted[0].rows[0].barColor).toBe('var(--mh-muted)');
    expect(exhausted[0].rows[1].locked).toBe(false);

    // Equal-period independent pools (Antigravity 5h Claude + 5h Pro=0%): dial alerts '0', Claude pool NOT locked
    expect(exhausted[2].dialNumber).toBe('0');
    expect(exhausted[2].rows[0].locked).toBe(false);
  });

  it('renders MiniHubApp without provider names, plan badges, or prose words', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    invokeMock.mockImplementation((command: string) => {
      if (command === 'get_bootstrap_state') {
        return Promise.resolve({
          catalog: providerCatalog,
          usage: {
            providers: {
              codex: {
                ...antigravityState,
                snapshot: {
                  ...antigravityState.snapshot!,
                  providerId: 'codex',
                  plan: 'Plus',
                  quotas: [
                    {
                      id: 'session',
                      label: 'Session',
                      usedPercent: 16,
                      resetsAt: new Date(Date.now() + 45 * 60 * 1000).toISOString(),
                      periodSeconds: 18_000,
                      format: 'percent',
                      usedValue: null,
                      limitValue: null,
                      estimated: false,
                    },
                    {
                      id: 'weekly',
                      label: 'Weekly',
                      usedPercent: 24,
                      resetsAt: new Date(Date.now() + 4 * 86400 * 1000).toISOString(),
                      periodSeconds: 604_800,
                      format: 'percent',
                      usedValue: null,
                      limitValue: null,
                      estimated: false,
                    },
                  ],
                },
              },
            },
          },
          settings: {
            ...settingsState,
            settings: { ...settingsState.settings, language: 'zhCn' as const },
          },
        });
      }
      if (command === 'sync_minihub_layout') {
        return Promise.resolve('left');
      }
      if (command === 'toggle_main_window_visibility') {
        return Promise.resolve();
      }
      return Promise.resolve(null);
    });

    const { container } = render(MiniHubApp);
    await screen.findByLabelText('Codex');
    const expandButton = screen.getByRole('button', { name: '打开或收起主面板' });

    // No provider name text, no plan badge, no verbose words ("重置", "剩余")
    const drawerText = container.querySelector('.unit-drawer')?.textContent ?? '';
    expect(drawerText).not.toContain('Codex');
    expect(drawerText).not.toContain('Plus');
    expect(drawerText).not.toContain('重置');
    expect(drawerText).not.toContain('剩');
    expect(drawerText).toContain('5h');
    expect(drawerText).toContain('Week');

    const codexDial = screen.getByLabelText('Codex');
    const pod = container.querySelector('.minihub-pod') as HTMLElement;
    await fireEvent.click(codexDial);
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(true));

    // Leaving the dial itself (even onto grip/expand button inside pod) immediately closes it
    await fireEvent.mouseLeave(codexDial);
    expect(codexDial.classList.contains('is-open')).toBe(false);

    // Clicking again opens, and native cursor-left event resets state even across transparent pixels
    await fireEvent.click(codexDial);
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(true));
    eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(false));

    // Re-entering before the 190ms collapse timer fires, opening again, and leaving across
    // transparent pixels a second time still resets expansion cleanly
    await fireEvent.mouseEnter(pod);
    expect(codexDial.classList.contains('is-open')).toBe(false);
    await fireEvent.mouseEnter(codexDial);
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(true));
    eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(false));

    await fireEvent.click(expandButton);
    expect(invokeMock).toHaveBeenCalledWith('toggle_main_window_visibility');
  });

  it('never expands unselected dials on outer pod hover and updates openExtraWidth without resizing canvasWidth', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    const layoutCalls: Array<{
      collapsedWidth: number;
      canvasWidth: number;
      height: number;
      openExtraWidth: number;
    }> = [];

    invokeMock.mockImplementation(
      (
        command: string,
        payload?: {
          collapsedWidth: number;
          canvasWidth: number;
          height: number;
          openExtraWidth: number;
        },
      ) => {
        if (command === 'get_bootstrap_state') {
          return Promise.resolve({
            catalog: providerCatalog,
            usage: {
              providers: {
                codex: {
                  ...antigravityState,
                  snapshot: {
                    ...antigravityState.snapshot!,
                    providerId: 'codex',
                    quotas: [
                      {
                        id: 'session',
                        label: 'Session',
                        usedPercent: 20,
                        resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                        periodSeconds: 18_000,
                        format: 'percent',
                        usedValue: null,
                        limitValue: null,
                        estimated: false,
                      },
                    ],
                  },
                },
                antigravity: {
                  ...antigravityState,
                  snapshot: {
                    ...antigravityState.snapshot!,
                    providerId: 'antigravity',
                    quotas: [
                      {
                        id: 'geminiPro',
                        label: 'Gemini · 5h',
                        usedPercent: 25,
                        resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                        periodSeconds: 18_000,
                        format: 'percent',
                        usedValue: null,
                        limitValue: null,
                        estimated: false,
                      },
                    ],
                  },
                },
              },
            },
            settings: {
              ...settingsState,
              settings: {
                ...settingsState.settings,
                language: 'zhCn' as const,
                providers: [
                  ...settingsState.settings.providers,
                  {
                    id: 'antigravity',
                    enabled: true,
                    detected: true,
                    expanded: false,
                    metrics: [],
                  },
                ],
              },
            },
          });
        }
        if (command === 'sync_minihub_layout' && payload) {
          layoutCalls.push(payload);
          return Promise.resolve('right');
        }
        return Promise.resolve(null);
      },
    );

    const { container } = render(MiniHubApp);
    const codexDial = await screen.findByLabelText('Codex');
    const antigravityDial = await screen.findByLabelText('Antigravity');
    const pod = container.querySelector('.minihub-pod') as HTMLElement;

    // Entering outer pod shell NEVER auto-expands Antigravity or Codex
    await fireEvent.mouseEnter(pod);
    expect(codexDial.classList.contains('is-open')).toBe(false);
    expect(antigravityDial.classList.contains('is-open')).toBe(false);

    // Entering Codex waits for initial hover dwell (never instant at 0ms) and keeps canvasWidth constant (>= 520px)
    await fireEvent.mouseEnter(codexDial);
    expect(codexDial.classList.contains('is-open')).toBe(false);
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(true));
    expect(antigravityDial.classList.contains('is-open')).toBe(false);

    await waitFor(() => {
      expect(layoutCalls.some((c) => c.openExtraWidth > 0)).toBe(true);
    });
    const widths = new Set(layoutCalls.map((c) => c.canvasWidth));
    expect(widths.size).toBe(1);
    expect(layoutCalls[0].canvasWidth).toBeGreaterThanOrEqual(520);

    // Native cursor-left resets openExtraWidth back to 0 and closes Codex
    eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
    await waitFor(() => expect(codexDial.classList.contains('is-open')).toBe(false));
    await waitFor(() => expect(layoutCalls.at(-1)?.openExtraWidth).toBe(0));

    // Drag grip delegates to backend numbered drag session without mid-drag relayout timer
    const grip = container.querySelector('.mh-drag-grip') as HTMLElement;
    await fireEvent.pointerDown(grip, { button: 0 });
    expect(invokeMock).toHaveBeenCalledWith('begin_minihub_drag');
  });

  it('flushes trailing openExtraWidth=0 collapse when pointer leaves while expand layout IPC is still in flight', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    let resolveInFlightExpand: ((edge: 'left' | 'right') => void) | null = null;
    const extraHistory: number[] = [];

    invokeMock.mockImplementation((command: string, payload?: { openExtraWidth: number }) => {
      if (command === 'get_bootstrap_state') {
        return Promise.resolve({
          catalog: providerCatalog,
          usage: {
            providers: {
              codex: {
                ...antigravityState,
                snapshot: {
                  ...antigravityState.snapshot!,
                  providerId: 'codex',
                  quotas: [
                    {
                      id: 'session',
                      label: 'Session',
                      usedPercent: 20,
                      resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                      periodSeconds: 18_000,
                      format: 'percent',
                      usedValue: null,
                      limitValue: null,
                      estimated: false,
                    },
                  ],
                },
              },
            },
          },
          settings: {
            ...settingsState,
            settings: { ...settingsState.settings, language: 'zhCn' as const },
          },
        });
      }
      if (command === 'sync_minihub_layout' && payload) {
        extraHistory.push(payload.openExtraWidth);
        if (payload.openExtraWidth > 0 && !resolveInFlightExpand) {
          return new Promise<'left' | 'right'>((resolve) => {
            resolveInFlightExpand = resolve;
          });
        }
        return Promise.resolve('right');
      }
      return Promise.resolve(null);
    });

    render(MiniHubApp);
    const codexDial = await screen.findByLabelText('Codex');
    await waitFor(() => expect(extraHistory).toContain(0));

    // Hover Codex -> triggers openExtraWidth > 0 IPC that stays in flight
    await fireEvent.mouseEnter(codexDial);
    await waitFor(() => expect(resolveInFlightExpand).not.toBeNull());

    // Leave Codex BEFORE expand IPC resolves -> must queue and flush openExtraWidth=0 once expand resolves
    await fireEvent.mouseLeave(codexDial);
    resolveInFlightExpand!('right');

    await waitFor(() => {
      expect(extraHistory.at(-1)).toBe(0);
      expect(extraHistory.filter((v) => v > 0).length).toBeGreaterThanOrEqual(1);
    });
  });

  it('rejects stale bootstrap settings when a newer settings-state event arrived earlier and retries transient layout failures', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    let resolveBootstrap: ((value: unknown) => void) | null = null;
    let layoutAttempts = 0;

    invokeMock.mockImplementation((command: string) => {
      if (command === 'get_bootstrap_state') {
        return new Promise((resolve) => {
          resolveBootstrap = resolve;
        });
      }
      if (command === 'sync_minihub_layout') {
        layoutAttempts += 1;
        if (layoutAttempts === 1) {
          return Promise.reject(new Error('transient WebView2 bounds error'));
        }
        return Promise.resolve('right');
      }
      return Promise.resolve(null);
    });

    const { container } = render(MiniHubApp);
    await waitFor(() => expect(resolveBootstrap).not.toBeNull());

    // Newer settings-state (settingsRevision=5, theme='light') arrives BEFORE getBootstrapState resolves!
    eventListeners.get('settings-state')?.({
      payload: {
        ...settingsState,
        settingsRevision: 5,
        accountRevision: 2,
        settings: {
          ...settingsState.settings,
          theme: 'light' as const,
          language: 'zhCn' as const,
        },
      },
    });

    // Delayed bootstrap resolves with older settingsRevision=4 and theme='dark' -> must be ignored!
    resolveBootstrap!({
      catalog: providerCatalog,
      usage: {
        providers: {
          codex: {
            ...antigravityState,
            snapshot: {
              ...antigravityState.snapshot!,
              providerId: 'codex',
              quotas: [
                {
                  id: 'session',
                  label: 'Session',
                  usedPercent: 10,
                  resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                  periodSeconds: 18_000,
                  format: 'percent',
                  usedValue: null,
                  limitValue: null,
                  estimated: false,
                },
              ],
            },
          },
        },
      },
      settings: {
        ...settingsState,
        settingsRevision: 4,
        accountRevision: 2,
        settings: {
          ...settingsState.settings,
          theme: 'dark' as const,
          language: 'en' as const,
        },
      },
    });

    await screen.findByLabelText('Codex');
    const viewport = container.querySelector('.minihub-viewport') as HTMLElement;
    expect(viewport.dataset.surface).toBe('light');

    // First sync_minihub_layout failed, automatic bounded retry recovers and updates data-anchor='right'
    await waitFor(
      () => {
        expect(layoutAttempts).toBeGreaterThanOrEqual(2);
        expect(viewport.dataset.anchor).toBe('right');
      },
      { timeout: 1500 },
    );
  });

  it('constrains an 8-dial pod and open drawer within a narrow 384px logical work area while keeping grip and expand button pinned', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    const eightIds = [
      'codex',
      'claude',
      'cursor',
      'antigravity',
      'copilot',
      'devin',
      'grok',
      'openrouter',
    ];
    const eightCatalog = {
      ...providerCatalog,
      providers: eightIds.map((id) => ({
        ...providerCatalog.providers[0],
        id,
        displayName: id === 'codex' ? 'Codex' : id.toUpperCase(),
        shortName: id.slice(0, 2).toUpperCase(),
        metrics: providerCatalog.providers[0].metrics.map((m) => ({
          ...m,
          id: m.id.replace(/^claude\./, `${id}.`),
        })),
      })),
    };
    const providersUsage: Record<string, typeof antigravityState> = {};
    for (const id of eightIds) {
      providersUsage[id] = {
        ...antigravityState,
        snapshot: {
          ...antigravityState.snapshot!,
          providerId: id,
          quotas: [
            {
              id: 'session',
              label: 'Session',
              usedPercent: 20,
              resetsAt: new Date(Date.now() + 3600_000).toISOString(),
              periodSeconds: 18_000,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
          ],
        },
      };
    }

    const layoutCalls: Array<{
      collapsedWidth: number;
      canvasWidth: number;
      height: number;
      openExtraWidth: number;
    }> = [];

    invokeMock.mockImplementation(
      (
        command: string,
        payload?: {
          collapsedWidth: number;
          canvasWidth: number;
          height: number;
          openExtraWidth: number;
        },
      ) => {
        if (command === 'get_bootstrap_state') {
          return Promise.resolve({
            catalog: eightCatalog,
            usage: { providers: providersUsage },
            settings: {
              ...settingsState,
              settings: {
                ...settingsState.settings,
                providers: eightIds.map((id) => ({
                  id,
                  enabled: true,
                  detected: true,
                  expanded: false,
                  metrics: [],
                })),
              },
            },
          });
        }
        if (command === 'sync_minihub_layout' && payload) {
          layoutCalls.push(payload);
          return Promise.resolve({ anchor: 'right' as const, maxWorkWidth: 384 });
        }
        return Promise.resolve(null);
      },
    );

    // Pure geometry check under right-anchored offset (rail left = 264, rail width = 291, open unit = 242):
    expect(
      computeRailScrollTarget({
        railClientLeft: 264,
        railClientWidth: 291,
        currentScrollLeft: 0,
        unitClientLeft: 264,
        finalUnitWidth: 242,
      }),
    ).toBe(0);
    expect(
      computeRailScrollTarget({
        railClientLeft: 264,
        railClientWidth: 291,
        currentScrollLeft: 0,
        unitClientLeft: 264 + 3 * 48,
        finalUnitWidth: 242,
      }),
    ).toBe(95);
    expect(
      computeRailScrollTarget({
        railClientLeft: 264,
        railClientWidth: 291,
        currentScrollLeft: 0,
        unitClientLeft: 264 + 7 * 48,
        finalUnitWidth: 242,
      }),
    ).toBe(287);

    const { container } = render(MiniHubApp);
    await screen.findByLabelText('Codex');

    await waitFor(() => {
      const pod = container.querySelector('.minihub-pod') as HTMLElement;
      expect(pod.style.getPropertyValue('--mh-max-pod-width')).toBe('352px');
      expect(layoutCalls.at(-1)!.collapsedWidth).toBeLessThanOrEqual(384);
    });

    // Simulate right-anchored 8-dial rail at canvas x=264 without mocking offsetLeft:
    const rail = container.querySelector('.mh-dial-rail') as HTMLElement;
    Object.defineProperty(rail, 'clientWidth', { value: 291, configurable: true });
    rail.getBoundingClientRect = () =>
      ({ left: 264, top: 9, right: 555, bottom: 55, width: 291, height: 46 }) as DOMRect;

    const dials = Array.from(rail.querySelectorAll<HTMLElement>('.dial-unit'));
    expect(dials.length).toBe(8);
    dials.forEach((dial, idx) => {
      dial.getBoundingClientRect = () => {
        const isOpen = dial.classList.contains('is-open');
        const width = isOpen ? 242 : 46;
        const left = 264 + idx * 48 - rail.scrollLeft;
        return { left, top: 13, right: left + width, bottom: 51, width, height: 38 } as DOMRect;
      };
    });

    // First dial under right-anchor offset (left=264) stays at scrollLeft=0 (never overscrolls!)
    await fireEvent.mouseEnter(dials[0], { clientX: 280 });
    expect(dials[0].classList.contains('is-open')).toBe(false);
    await waitFor(() => expect(dials[0].classList.contains('is-open')).toBe(true));
    expect(rail.scrollLeft).toBe(0);
    await fireEvent.transitionEnd(dials[0].querySelector('.unit-drawer') as HTMLElement, {
      propertyName: 'width',
    });
    expect(rail.scrollLeft).toBe(0);
    await fireEvent.mouseLeave(dials[0]);

    // Middle dial (#4, [408..454] before expand, pointer at clientX=424 / rail offset 160):
    // MUST NOT scroll prematurely before width transition finishes, and after transitionend
    // scrolls to 95 while keeping pointer clientX=424 inside dials[3] ([313..555])!
    await fireEvent.mouseEnter(dials[3], { clientX: 424 });
    await waitFor(() => expect(dials[3].classList.contains('is-open')).toBe(true));
    expect(rail.scrollLeft).toBe(0);
    await fireEvent.transitionEnd(dials[3].querySelector('.unit-drawer') as HTMLElement, {
      propertyName: 'width',
    });
    expect(rail.scrollLeft).toBe(95);
    const dial3After = dials[3].getBoundingClientRect();
    expect(dial3After.left).toBeLessThanOrEqual(424);
    expect(dial3After.right).toBeGreaterThanOrEqual(424);
    await fireEvent.mouseLeave(dials[3]);

    // Last dial (#8, [600..646] before expand, scrolled into view at rail.scrollLeft=355, pointer at clientX=520):
    rail.scrollLeft = 355;
    await fireEvent.mouseEnter(dials[7], { clientX: 520 });
    await waitFor(() => expect(dials[7].classList.contains('is-open')).toBe(true));
    expect(rail.scrollLeft).toBe(355);
    await waitFor(() => {
      const last = layoutCalls.at(-1)!;
      expect(last.collapsedWidth + last.openExtraWidth).toBeLessThanOrEqual(384);
      const drawer = dials[7].querySelector('.unit-drawer') as HTMLElement;
      expect(Number.parseInt(drawer.style.width, 10)).toBeGreaterThanOrEqual(196);
    });
    await fireEvent.transitionEnd(dials[7].querySelector('.unit-drawer') as HTMLElement, {
      propertyName: 'width',
    });
    const dial7After = dials[7].getBoundingClientRect();
    expect(dial7After.left).toBeLessThanOrEqual(520);
    expect(dial7After.right).toBeGreaterThanOrEqual(520);

    expect(container.querySelector('.mh-drag-grip')).not.toBeNull();
    expect(container.querySelector('.mh-expand-btn')).not.toBeNull();
    expect(container.querySelector('.mh-dial-rail')).not.toBeNull();
  });

  it('enforces 300ms initial hover dwell, cancels transient brush-overs, warm-switches neighbors in 100ms, and toggles immediately on click', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    Object.defineProperty(window, 'matchMedia', {
      writable: true,
      value: vi.fn().mockImplementation((query: string) => ({
        matches: query.includes('dark'),
        media: query,
        addEventListener: vi.fn(),
        removeEventListener: vi.fn(),
      })),
    });

    invokeMock.mockImplementation((command: string) => {
      if (command === 'get_bootstrap_state') {
        return Promise.resolve({
          catalog: providerCatalog,
          usage: {
            providers: {
              codex: {
                ...antigravityState,
                snapshot: {
                  ...antigravityState.snapshot!,
                  providerId: 'codex',
                  quotas: [
                    {
                      id: 'session',
                      label: 'Session',
                      usedPercent: 20,
                      resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                      periodSeconds: 18_000,
                      format: 'percent',
                      usedValue: null,
                      limitValue: null,
                      estimated: false,
                    },
                  ],
                },
              },
              antigravity: {
                ...antigravityState,
                snapshot: {
                  ...antigravityState.snapshot!,
                  providerId: 'antigravity',
                  quotas: [
                    {
                      id: 'geminiPro',
                      label: 'Gemini · 5h',
                      usedPercent: 25,
                      resetsAt: new Date(Date.now() + 3600_000).toISOString(),
                      periodSeconds: 18_000,
                      format: 'percent',
                      usedValue: null,
                      limitValue: null,
                      estimated: false,
                    },
                  ],
                },
              },
            },
          },
          settings: {
            ...settingsState,
            settings: {
              ...settingsState.settings,
              language: 'zhCn' as const,
              providers: [
                ...settingsState.settings.providers,
                {
                  id: 'antigravity',
                  enabled: true,
                  detected: true,
                  expanded: false,
                  metrics: [],
                },
              ],
            },
          },
        });
      }
      if (command === 'sync_minihub_layout') {
        return Promise.resolve('left');
      }
      return Promise.resolve(null);
    });

    const { container } = render(MiniHubApp);
    const codexDial = await screen.findByLabelText('Codex');
    const antigravityDial = await screen.findByLabelText('Antigravity');
    const expandButton = container.querySelector('.mh-expand-btn') as HTMLElement;

    vi.useFakeTimers();
    try {
      // 1) Transient brush-over (< 300ms) never opens drawer
      await fireEvent.mouseEnter(codexDial);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      await vi.advanceTimersByTimeAsync(220);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      await fireEvent.mouseLeave(codexDial);
      await vi.advanceTimersByTimeAsync(400);
      expect(codexDial.classList.contains('is-open')).toBe(false);

      // 2) Intentional hover (>= 300ms) opens drawer
      await fireEvent.mouseEnter(codexDial);
      await vi.advanceTimersByTimeAsync(290);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      await vi.advanceTimersByTimeAsync(15);
      expect(codexDial.classList.contains('is-open')).toBe(true);

      // 3) Warm neighbor handoff across rail switches smoothly at 100ms without intermediate collapse
      await fireEvent.mouseLeave(codexDial, { relatedTarget: antigravityDial });
      await fireEvent.mouseEnter(antigravityDial);
      await vi.advanceTimersByTimeAsync(50);
      expect(codexDial.classList.contains('is-open')).toBe(true);
      expect(antigravityDial.classList.contains('is-open')).toBe(false);
      await vi.advanceTimersByTimeAsync(55);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      expect(antigravityDial.classList.contains('is-open')).toBe(true);

      // 4) Moving out of rail onto expand button collapses immediately at 0ms
      await fireEvent.mouseLeave(antigravityDial, { relatedTarget: expandButton });
      expect(antigravityDial.classList.contains('is-open')).toBe(false);

      // 5) Explicit click toggles immediately at 0ms without waiting for dwell
      await fireEvent.click(codexDial);
      expect(codexDial.classList.contains('is-open')).toBe(true);

      // 6) Right-clicking the pod collapses open drawer and invokes native context menu
      const pod = container.querySelector('.minihub-pod') as HTMLElement;
      await fireEvent.contextMenu(pod);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      expect(invokeMock).toHaveBeenCalledWith('show_minihub_context_menu');
    } finally {
      vi.useRealTimers();
    }
  });
});
