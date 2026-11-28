import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { i18n } from './i18n.svelte';
import { ProviderCatalogIndex } from './metrics';
import {
  buildMiniHubItems,
  formatMiniHubCompactDuration,
  formatMiniHubResetToken,
  miniHubBrandColor,
  miniHubShortQuotaLabel,
} from './miniHub';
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

  it('cancels stale in-flight expansion callbacks when pointer leaves dial before IPC resolves', async () => {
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

    let resolveExpand!: (edge: 'left' | 'right') => void;
    let layoutCalls = 0;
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
            },
          },
          settings: {
            ...settingsState,
            settings: { ...settingsState.settings, language: 'zhCn' as const },
          },
        });
      }
      if (command === 'sync_minihub_layout') {
        layoutCalls += 1;
        if (layoutCalls === 1) {
          return Promise.resolve('left');
        }
        return new Promise<'left' | 'right'>((resolve) => {
          resolveExpand = resolve;
        });
      }
      return Promise.resolve(null);
    });

    const { container } = render(MiniHubApp);
    const codexDial = await screen.findByLabelText('Codex');
    const pod = container.querySelector('.minihub-pod') as HTMLElement;

    // Click dial while sync_minihub_layout(true) is still in flight
    await fireEvent.click(codexDial);
    // Pointer leaves pod and re-enters outer pod shell before IPC finishes
    await fireEvent.mouseLeave(codexDial);
    await fireEvent.mouseLeave(pod);
    await fireEvent.mouseEnter(pod);

    resolveExpand('left');
    await Promise.resolve();
    await Promise.resolve();
    expect(codexDial.classList.contains('is-open')).toBe(false);
  });

  it('keeps collapse timer idempotent across repeated native leave ticks and handles sub-sample re-entry', async () => {
    vi.useFakeTimers();
    try {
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

      const layoutArgs: boolean[] = [];
      invokeMock.mockImplementation((command: string, payload?: { expanded?: boolean }) => {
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
        if (command === 'sync_minihub_layout') {
          layoutArgs.push(Boolean(payload?.expanded));
          return Promise.resolve('left');
        }
        return Promise.resolve(null);
      });

      const { container } = render(MiniHubApp);
      await vi.advanceTimersByTimeAsync(10);
      const codexDial = screen.getByLabelText('Codex');
      const pod = container.querySelector('.minihub-pod') as HTMLElement;

      await fireEvent.mouseEnter(pod);
      await vi.advanceTimersByTimeAsync(5);
      await fireEvent.mouseEnter(codexDial);
      await vi.advanceTimersByTimeAsync(5);
      expect(codexDial.classList.contains('is-open')).toBe(true);

      // First native cursor-left starts 190ms collapse timer; repeated ticks at +60ms/+120ms must NOT reset it
      eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
      await vi.advanceTimersByTimeAsync(60);
      eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
      await vi.advanceTimersByTimeAsync(60);
      eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
      expect(layoutArgs.at(-1)).toBe(true);
      await vi.advanceTimersByTimeAsync(75);
      expect(layoutArgs.at(-1)).toBe(false);

      // Sub-60ms re-entry + exit before next native sample still collapses cleanly on next tick
      await fireEvent.mouseEnter(pod);
      await vi.advanceTimersByTimeAsync(1);
      await fireEvent.mouseEnter(codexDial);
      await vi.advanceTimersByTimeAsync(1);
      expect(codexDial.classList.contains('is-open')).toBe(true);
      eventListeners.get('minihub-cursor-left')?.({ payload: undefined });
      await vi.advanceTimersByTimeAsync(1);
      expect(codexDial.classList.contains('is-open')).toBe(false);
      await vi.advanceTimersByTimeAsync(195);
      expect(layoutArgs.at(-1)).toBe(false);
    } finally {
      vi.useRealTimers();
    }
  });
});
