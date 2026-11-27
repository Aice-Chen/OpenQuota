import { fireEvent, render, screen } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { i18n } from './i18n.svelte';
import { ProviderCatalogIndex } from './metrics';
import {
  buildMiniHubItems,
  formatMiniHubCompactDuration,
  formatMiniHubResetLabel,
  miniHubBrandColor,
} from './miniHub';
import MiniHubApp from './MiniHubApp.svelte';
import { antigravityState, providerCatalog, settingsState } from '../test/appFixtures';
import type { ProviderDefinition, QuotaWindow, SettingsViewState, UsageViewState } from './types';

const invokeMock = vi.fn();
const listenMock = vi.fn((...args: unknown[]) => {
  void args;
  return Promise.resolve(() => {});
});

vi.mock('@tauri-apps/api/core', () => ({
  invoke: (...args: unknown[]) => invokeMock(...args),
}));

vi.mock('@tauri-apps/api/event', () => ({
  listen: (...args: unknown[]) => listenMock(...args),
}));

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    startDragging: vi.fn(() => Promise.resolve()),
  }),
}));

describe('miniHub projection and formatting', () => {
  const now = Date.parse('2026-07-10T12:00:00.000Z');

  beforeEach(() => {
    i18n.setPreference('zhCn');
    invokeMock.mockReset();
  });

  it('formats compact reset durations without verbose words', () => {
    expect(formatMiniHubCompactDuration(45 * 60)).toBe('45m');
    expect(formatMiniHubCompactDuration((2 * 60 + 15) * 60)).toBe('2h 15m');
    expect(formatMiniHubCompactDuration(3 * 3600)).toBe('3h');
    expect(formatMiniHubCompactDuration((5 * 24 + 4) * 3600)).toBe('5d 4h');
    expect(formatMiniHubCompactDuration(12 * 24 * 3600)).toBe('12d');
  });

  it('renders localized reset labels and fresh session state', () => {
    const activeQuota: QuotaWindow = {
      id: 'session',
      label: 'Session',
      usedPercent: 32,
      resetsAt: new Date(now + (2 * 60 + 15) * 60 * 1000).toISOString(),
      periodSeconds: 18_000,
      format: 'percent',
      usedValue: null,
      limitValue: null,
      estimated: false,
    };
    expect(formatMiniHubResetLabel(activeQuota, true, now)).toBe('2h 15m 重置');

    const freshQuota: QuotaWindow = {
      ...activeQuota,
      usedPercent: 0,
    };
    expect(formatMiniHubResetLabel(freshQuota, true, now)).toBe('尚未开始');
  });

  it('uses brand colors above 25% remaining and switches to amber/red at 25% and 10%', () => {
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
          id: 'claude',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'claude.session', enabled: true, section: 'alwaysVisible', pinned: true },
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
          id: 'codex',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [{ id: 'codex.session', enabled: true, section: 'alwaysVisible', pinned: true }],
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

    const customUsage: UsageViewState = {
      providers: {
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
                usedPercent: 8,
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
                usedPercent: 82, // 18% remaining -> warning
                resetsAt: new Date(now + 45 * 60 * 1000).toISOString(),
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
                id: 'pro',
                label: 'Pro',
                usedPercent: 91, // 9% remaining -> critical
                resetsAt: new Date(now + 190 * 60 * 1000).toISOString(),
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
    };

    const items = buildMiniHubItems(customSettings, customUsage, catalog, {}, now, false);
    expect(items).toHaveLength(3);

    // 1. Claude: 68% healthy -> brand color, plain number '68', multi-account label '主力', NO plan
    expect(items[0].dialNumber).toBe('68');
    expect(items[0].ringColor).toBe(miniHubBrandColor('claude', false));
    expect(items[0].activeAccountLabel).toBe('主力');
    expect(items[0].sublineText).toBe('5h · 2h 15m 重置');
    expect(JSON.stringify(items[0])).not.toContain('Max 5x');

    // 2. Codex: 18% warning -> amber, single-account has null activeAccountLabel (no badge!)
    expect(items[1].dialNumber).toBe('18');
    expect(items[1].severity).toBe('warning');
    expect(items[1].ringColor).toBe('var(--mh-amber)');
    expect(items[1].activeAccountLabel).toBeNull();

    // 3. Antigravity: 9% critical -> red
    expect(items[2].dialNumber).toBe('9');
    expect(items[2].severity).toBe('critical');
    expect(items[2].ringColor).toBe('var(--mh-red)');

    // Manual account switch on Claude -> '备用' (92%)
    const switched = buildMiniHubItems(
      customSettings,
      customUsage,
      catalog,
      { claude: 'claude@deadbeef' },
      now,
      false,
    );
    expect(switched[0].dialNumber).toBe('92');
    expect(switched[0].activeAccountLabel).toBe('备用');
  });

  it('renders MiniHubApp without plan badges and invokes main window toggle', async () => {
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
                },
              },
            },
          },
          settings: settingsState,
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

    render(MiniHubApp);
    const expandButton = await screen.findByRole('button', { name: '打开或收起主面板' });
    expect(screen.queryByText('Plus')).toBeNull();

    await fireEvent.click(expandButton);
    expect(invokeMock).toHaveBeenCalledWith('toggle_main_window_visibility');
  });
});
