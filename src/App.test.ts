import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import type { PanelHeightMode } from './lib/backend';
import { i18n } from './lib/i18n.svelte';
import type {
  AppSettings,
  DashboardSection,
  ProviderCatalog,
  ProviderViewState,
  SettingsViewState,
  UsageViewState,
} from './lib/types';
import {
  antigravityState,
  claudeState,
  codexState,
  liveState,
  providerCatalog,
  settingsState,
} from './test/appFixtures';

const mocks = vi.hoisted(() => ({
  invoke: vi.fn(),
  listen: vi.fn(),
  currentMonitor: vi.fn(),
  startDragging: vi.fn(),
  startResizeDragging: vi.fn(),
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: mocks.listen }));
vi.mock('@tauri-apps/api/window', () => ({
  currentMonitor: mocks.currentMonitor,
  getCurrentWindow: () => ({
    scaleFactor: () => Promise.resolve(1),
    innerSize: () => Promise.resolve({ width: 320, height: 600 }),
    startDragging: mocks.startDragging,
    startResizeDragging: mocks.startResizeDragging,
  }),
}));

type InvokeArgs = {
  settings?: SettingsViewState['settings'];
  providerId?: string;
  section?: DashboardSection | null;
  height?: number;
};
type InvokeImplementation = (command: string, args?: InvokeArgs) => unknown;

function mockInvoke(
  implementation: InvokeImplementation,
  catalog: ProviderCatalog = providerCatalog,
) {
  mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
    if (command === 'get_bootstrap_state') {
      return Promise.all([
        implementation('get_usage_state', args),
        implementation('get_app_settings', args),
      ]).then(([usage, settings]) => ({ usage, settings, catalog }));
    }
    return implementation(command, args);
  });
}

describe('OpenQuota streamlined Tray Popup', () => {
  beforeEach(() => {
    i18n.setPreference('en');
    mocks.currentMonitor.mockResolvedValue({
      scaleFactor: 1,
      workArea: { size: { width: 1280, height: 700 } },
    });
    mocks.listen.mockReset().mockResolvedValue(vi.fn());
    mocks.startDragging.mockReset().mockResolvedValue(undefined);
    mocks.startResizeDragging.mockReset().mockResolvedValue(undefined);
    mocks.invoke.mockReset();
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (
        command === 'get_usage_state' ||
        command === 'refresh_usage' ||
        command === 'refresh_provider_usage'
      )
        return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      if (command === 'open_dashboard_window') return Promise.resolve();
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      if (command === 'set_panel_height_automatic') return Promise.resolve();
      if (command === 'set_panel_height_manual') return Promise.resolve();
      if (command === 'begin_panel_resize') return Promise.resolve('bottom');
      if (command === 'lock_panel_resize_axis') return Promise.resolve();
      if (command === 'dismiss_main_window') return Promise.resolve();
      if (command === 'quit_app') return Promise.resolve();
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.8.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/Aice-Chen/OpenQuota/releases/latest',
        });
      return Promise.reject(new Error(`unexpected command ${command}`));
    });
  });

  afterEach(() => {
    cleanup();
    i18n.setPreference('system');
  });

  it('renders single-screen quick-glance quotas and Today summary without nested Settings, Customize, or 30-day charts', async () => {
    const { container } = render(App);
    expect(await screen.findByText('Plus')).toBeInTheDocument();
    expect(screen.getByRole('progressbar', { name: 'Session used' })).toHaveAttribute(
      'aria-valuenow',
      '32',
    );
    expect(screen.getByRole('progressbar', { name: 'Weekly used' })).toHaveAttribute(
      'aria-valuenow',
      '59',
    );
    expect(screen.getByText('68% left')).toBeInTheDocument();
    expect(screen.getAllByText(/^Resets in /).length).toBeGreaterThanOrEqual(2);

    // Single-line Today summary replaces the multi-control Spend Ring
    const summaryButton = screen.getByRole('button', { name: 'View details' });
    expect(within(summaryButton).getByText('Today')).toBeInTheDocument();
    expect(within(summaryButton).getByText('$3.84')).toBeInTheDocument();
    expect(within(summaryButton).getByText('2.1M tok')).toBeInTheDocument();
    expect(container.querySelector('.spend-ring')).toBeNull();

    // No nested Settings / Customize / Usage Trend / Options menu inside the Tray Popup
    expect(screen.queryByRole('region', { name: 'Usage Trend' })).not.toBeInTheDocument();
    expect(screen.queryByLabelText('Open options')).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Settings' })).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Customize' })).not.toBeInTheDocument();
  });

  it('renders all enabled accounts with real-time quota cards, active-account badge, and reset countdowns', async () => {
    const workAccountId = 'claude@1234abcd';
    const multiAccountCatalog = structuredClone(providerCatalog);
    const claudeDef = multiAccountCatalog.providers.find((p) => p.id === 'claude')!;
    multiAccountCatalog.providers.push({
      ...claudeDef,
      id: workAccountId,
      displayName: 'Claude — Work',
      localUsageSourceNote: null,
      metrics: claudeDef.metrics.map((metric) => ({
        ...metric,
        id: metric.id.replace('claude.', `${workAccountId}.`),
      })),
    });

    const multiSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        language: 'zhCn',
        accountNames: {
          claude: '个人号',
          [workAccountId]: '工作号',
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
            id: workAccountId,
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: `${workAccountId}.session`,
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
            ],
          },
          ...settingsState.settings.providers,
        ],
      },
    };

    const personalClaude: ProviderViewState = {
      ...claudeState,
      activeAccount: false,
    };
    const workClaude: ProviderViewState = {
      ...claudeState,
      activeAccount: true,
      snapshot: {
        ...claudeState.snapshot!,
        providerId: workAccountId,
        plan: 'Team',
        quotas: [
          {
            id: 'session',
            label: 'Session',
            usedPercent: 45,
            resetsAt: '2099-01-01T00:00:00Z',
            periodSeconds: 18000,
            format: 'percent',
            usedValue: null,
            limitValue: null,
            estimated: false,
          },
        ],
      },
    };
    const multiUsage: UsageViewState = {
      providers: {
        claude: personalClaude,
        [workAccountId]: workClaude,
        codex: { ...codexState, activeAccount: true },
      },
    };

    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(multiUsage);
      if (command === 'get_app_settings') return Promise.resolve(multiSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...multiSettings,
          settings: args?.settings ?? multiSettings.settings,
        });
      if (command === 'open_dashboard_window') return Promise.resolve();
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      return Promise.resolve();
    }, multiAccountCatalog);

    render(App);

    const personalCard = await screen.findByRole('group', { name: 'Claude · 个人号 服务卡片' });
    const workCard = screen.getByRole('group', { name: 'Claude · 工作号 服务卡片' });
    const codexCard = screen.getByRole('group', { name: 'Codex 服务卡片' });

    expect(within(personalCard).getByText('剩余 80%')).toBeInTheDocument();
    expect(within(personalCard).queryByText('当前活跃')).not.toBeInTheDocument();

    expect(within(workCard).getByText('Team')).toBeInTheDocument();
    expect(within(workCard).getByText('剩余 55%')).toBeInTheDocument();
    expect(within(workCard).getByText('当前活跃')).toBeInTheDocument();
    expect(workCard.querySelector('.tray-active-badge__dot')).not.toBeNull();
    expect(within(workCard).getByText(/后重置$/)).toBeInTheDocument();

    expect(within(codexCard).getByText('当前活跃')).toBeInTheDocument();
    expect(codexCard.querySelector('.tray-active-badge__dot')).not.toBeNull();

    // Chinese prominent Open Dashboard button invokes open_dashboard_window with overview
    await fireEvent.click(screen.getByRole('button', { name: '打开主界面' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'overview' });
  });

  it('aggregates Today cost and tokens without double-counting shared multi-account family usage and opens tokens analytics on click', async () => {
    const secondaryCodexId = 'codex@abcd1234';
    const isolatedClaudeId = 'claude@ef567890';
    const customCatalog = structuredClone(providerCatalog);
    const codexDef = customCatalog.providers.find((p) => p.id === 'codex')!;
    const claudeDef = customCatalog.providers.find((p) => p.id === 'claude')!;

    // Shared Codex secondary account (localUsageSourceNote: null)
    customCatalog.providers.push({
      ...codexDef,
      id: secondaryCodexId,
      displayName: 'Codex — Secondary',
      localUsageSourceNote: null,
      metrics: codexDef.metrics.map((m) => ({
        ...m,
        id: m.id.replace('codex.', `${secondaryCodexId}.`),
      })),
    });
    // Isolated Cage Claude secondary account (localUsageSourceNote non-null)
    customCatalog.providers.push({
      ...claudeDef,
      id: isolatedClaudeId,
      displayName: 'Claude — Cage',
      localUsageSourceNote: 'From this Cage profile history',
      metrics: claudeDef.metrics.map((m) => ({
        ...m,
        id: m.id.replace('claude.', `${isolatedClaudeId}.`),
      })),
    });

    const multiSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          settingsState.settings.providers[0],
          {
            id: secondaryCodexId,
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [],
          },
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
            id: isolatedClaudeId,
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: `${isolatedClaudeId}.session`,
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
            ],
          },
        ],
      },
    };

    // Even if secondaryCodexId has a cloned snapshot of codex ($3.84 / 2.1M), it must NOT double-count!
    // Meanwhile claude ($6.00 / 800K) + isolatedClaudeId ($4.98 / 500K) = $10.98 / 1.3M.
    // Grand total = $3.84 + $10.98 = $14.82, 2.1M + 1.3M = 3.4M tok!
    const clonedSecondaryCodex: ProviderViewState = structuredClone(codexState);
    clonedSecondaryCodex.snapshot!.providerId = secondaryCodexId;

    const claudePrimaryUsage: ProviderViewState = {
      ...claudeState,
      snapshot: {
        ...claudeState.snapshot!,
        usage: {
          today: {
            tokens: 800_000,
            estimatedCostUsd: 6.0,
            costEstimated: true,
            estimateComplete: true,
          },
          yesterday: null,
          last30Days: null,
          daily: [],
          unknownModels: [],
        },
      },
    };
    const claudeIsolatedUsage: ProviderViewState = {
      ...claudeState,
      snapshot: {
        ...claudeState.snapshot!,
        providerId: isolatedClaudeId,
        usage: {
          today: {
            tokens: 500_000,
            estimatedCostUsd: 4.98,
            costEstimated: true,
            estimateComplete: true,
          },
          yesterday: null,
          last30Days: null,
          daily: [],
          unknownModels: [],
        },
      },
    };

    const usage: UsageViewState = {
      providers: {
        codex: codexState,
        [secondaryCodexId]: clonedSecondaryCodex,
        claude: claudePrimaryUsage,
        [isolatedClaudeId]: claudeIsolatedUsage,
      },
    };

    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(usage);
      if (command === 'get_app_settings') return Promise.resolve(multiSettings);
      if (command === 'open_dashboard_window') return Promise.resolve();
      return Promise.resolve();
    }, customCatalog);

    render(App);
    const summary = await screen.findByRole('button', { name: 'View details' });
    expect(within(summary).getByText('$14.82')).toBeInTheDocument();
    expect(within(summary).getByText('3.4M tok')).toBeInTheDocument();

    await fireEvent.click(summary);
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'tokens' });
  });

  it('displays empty Today message when zero usage is recorded today', async () => {
    const zeroUsage: UsageViewState = {
      providers: {
        antigravity: antigravityState,
      },
    };
    const zeroSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: 'antigravity',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'antigravity.geminiPro',
                enabled: true,
                section: 'alwaysVisible',
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(zeroUsage);
      if (command === 'get_app_settings') return Promise.resolve(zeroSettings);
      return Promise.resolve();
    });

    render(App);
    const summary = await screen.findByRole('button', { name: 'View details' });
    expect(within(summary).getByText('No usage recorded today')).toBeInTheDocument();
  });

  it('invokes refresh_usage, per-account refresh_provider_usage, and open_dashboard_window from header and footer actions', async () => {
    render(App);
    await screen.findByText('Plus');

    await fireEvent.click(screen.getByRole('button', { name: 'Refresh all provider usage' }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('refresh_usage'));

    await fireEvent.click(screen.getByRole('button', { name: 'Refresh Codex' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' }),
    );

    await fireEvent.click(screen.getByRole('button', { name: 'Open OpenQuota desktop dashboard' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'overview' });

    mocks.invoke.mockClear();
    await fireEvent.click(screen.getByRole('button', { name: 'Open Dashboard' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'overview' });

    await fireEvent.keyDown(document, { key: 'Escape' });
    expect(mocks.invoke).toHaveBeenCalledWith('dismiss_main_window');

    await fireEvent.keyDown(document, { key: 'q', ctrlKey: true });
    expect(mocks.invoke).toHaveBeenCalledWith('quit_app');
  });

  it('forwards open-screen events and Ctrl+, to open_dashboard_window without opening nested screens', async () => {
    let openScreenHandler: ((event: { payload: string }) => void) | undefined;
    mocks.listen.mockImplementation(
      (eventName: string, handler: (event: { payload: string }) => void) => {
        if (eventName === 'open-screen') openScreenHandler = handler;
        return Promise.resolve(vi.fn());
      },
    );

    render(App);
    await screen.findByText('Plus');
    await waitFor(() => expect(openScreenHandler).toBeTypeOf('function'));

    for (const section of [
      'settings',
      'customize',
      'tokens',
      'capacity',
      'overview',
    ] as DashboardSection[]) {
      openScreenHandler!({ payload: section });
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section }),
      );
    }

    mocks.invoke.mockClear();
    await fireEvent.keyDown(document, { key: ',', ctrlKey: true });
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'settings' }),
    );
    expect(screen.queryByRole('heading', { name: 'Settings' })).not.toBeInTheDocument();
  });

  it('toggles MiniHub and Pin on Top from the header and supports dragging when pinned', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    try {
      const { container } = render(App);
      await screen.findByText('Plus');

      const miniHubBtn = screen.getByRole('button', { name: 'Show MiniHub' });
      expect(miniHubBtn).toHaveAttribute('aria-pressed', 'false');
      await fireEvent.click(miniHubBtn);
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith(
          'save_app_settings',
          expect.objectContaining({
            settings: expect.objectContaining({ miniHubEnabled: true }),
          }),
        ),
      );
      expect(screen.getByRole('button', { name: 'Hide MiniHub' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );

      const pin = screen.getByRole('button', { name: 'Pin on Top' });
      expect(pin).toHaveAttribute('aria-pressed', 'false');
      await fireEvent.click(pin);
      await waitFor(() =>
        expect(mocks.invoke).toHaveBeenCalledWith(
          'save_app_settings',
          expect.objectContaining({
            settings: expect.objectContaining({ windowMode: 'floating' }),
          }),
        ),
      );
      expect(screen.getByRole('button', { name: 'Unpin from Top' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
      expect(screen.getByRole('button', { name: 'Hide OpenQuota' })).toBeInTheDocument();

      const footer = container.querySelector<HTMLElement>('.footer')!;
      await fireEvent.pointerDown(footer, { button: 0 });
      expect(mocks.startDragging).toHaveBeenCalledTimes(1);

      const content = container.querySelector<HTMLElement>('.content')!;
      await fireEvent.pointerDown(content, { button: 0, clientX: 40, clientY: 40 });
      await fireEvent.pointerMove(window, { buttons: 1, clientX: 50, clientY: 50 });
      expect(mocks.startDragging).toHaveBeenCalledTimes(2);
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('preserves manual/automatic panel height controls and resize grip handoff', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    let persistedHeightMode: PanelHeightMode = 'manual';
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
      if (command === 'get_panel_height_mode') return Promise.resolve(persistedHeightMode);
      if (command === 'set_panel_height_automatic') {
        persistedHeightMode = 'automatic';
        return Promise.resolve();
      }
      return defaultInvoke(command, args);
    });

    try {
      render(App);
      await screen.findByText('Plus');

      const restoreAutoButton = await screen.findByRole('button', {
        name: 'Restore automatic height',
      });
      await fireEvent.click(restoreAutoButton);
      await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('set_panel_height_automatic'));
      await waitFor(() =>
        expect(
          screen.queryByRole('button', { name: 'Restore automatic height' }),
        ).not.toBeInTheDocument(),
      );

      persistedHeightMode = 'manual';
      const grip = screen.getByRole('separator', { name: 'Resize panel height' });
      await fireEvent.pointerDown(grip, { button: 0, detail: 1 });
      expect(mocks.invoke).toHaveBeenCalledWith('begin_panel_resize');
      await waitFor(() => expect(mocks.startResizeDragging).toHaveBeenCalledWith('South'));
      await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('lock_panel_resize_axis'));

      await fireEvent.pointerDown(grip, { button: 0, detail: 2 });
      await waitFor(() =>
        expect(
          mocks.invoke.mock.calls.filter(([cmd]) => cmd === 'set_panel_height_automatic'),
        ).toHaveLength(2),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('renders value metrics for balance providers, inline retryable errors when snapshot is missing, and empty state calling customize', async () => {
    const openRouterDef = providerCatalog.providers.find((p) => p.id === 'openrouter')!;
    const openRouterLive: ProviderViewState = {
      source: 'live',
      refreshing: false,
      stale: false,
      error: null,
      errorKind: null,
      lastAttemptAt: null,
      snapshot: {
        providerId: 'openrouter',
        plan: 'Pay-as-you-go',
        refreshedAt: '2026-07-11T10:00:00Z',
        warnings: [],
        quotas: [],
        valueMetrics: [
          {
            id: 'balance',
            label: 'Balance',
            values: [{ number: 24.5, kind: 'dollars', estimated: false }],
            expiriesAt: [],
          },
        ],
        statusMetrics: [],
        notices: [],
        usage: { today: null, yesterday: null, last30Days: null, daily: [], unknownModels: [] },
      },
    };
    const failedCodex: ProviderViewState = {
      source: 'none',
      refreshing: false,
      stale: false,
      error: 'Sign in to Codex to load usage.',
      errorKind: 'authentication',
      lastAttemptAt: '2026-07-11T10:00:00Z',
      snapshot: null,
    };

    const mixedSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        showTotalSpend: false,
        providers: [
          {
            id: 'openrouter',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: openRouterDef.metrics.map((m) => ({
              id: m.id,
              enabled: m.defaultEnabled,
              section: m.defaultSection,
              pinned: m.defaultPinned,
            })),
          },
          settingsState.settings.providers[0],
        ],
      },
    };

    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: { openrouter: openRouterLive, codex: failedCodex },
        });
      if (command === 'get_app_settings') return Promise.resolve(mixedSettings);
      if (command === 'refresh_provider_usage') return Promise.resolve(liveState);
      if (command === 'open_dashboard_window') return Promise.resolve();
      return Promise.resolve();
    });

    const { unmount } = render(App);
    const orCard = await screen.findByRole('group', { name: 'OpenRouter provider' });
    expect(within(orCard).getByText('Balance')).toBeInTheDocument();
    expect(within(orCard).getByText('$24.50')).toBeInTheDocument();

    const codexCard = screen.getByRole('group', { name: 'Codex provider' });
    expect(within(codexCard).getByRole('alert')).toHaveTextContent(
      'Sign in to Codex to load usage.',
    );
    expect(within(codexCard).queryByText('No data')).not.toBeInTheDocument();
    await fireEvent.click(within(codexCard).getByRole('button', { name: 'Retry Codex' }));
    expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' });
    unmount();

    // Empty state when no providers are enabled
    const emptySettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: settingsState.settings.providers.map((p) => ({ ...p, enabled: false })),
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve({ providers: {} });
      if (command === 'get_app_settings') return Promise.resolve(emptySettings);
      if (command === 'open_dashboard_window') return Promise.resolve();
      return Promise.resolve();
    });

    render(App);
    expect(
      await screen.findByText('Turn on Customize to choose what to show.'),
    ).toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Open Customize' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'customize' });
  });

  it('persists Used/Left and Reset display toggles directly from quota rows and syncs CSS preferences', async () => {
    const customSettings: SettingsViewState = {
      ...settingsState,
      trayAvailable: false,
      settings: {
        ...settingsState.settings,
        theme: 'dark',
        density: 'compact',
        panelWidth: 360,
        reduceAnimations: true,
      },
    };
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(customSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...customSettings,
          settings: (args?.settings as AppSettings) ?? customSettings.settings,
        });
      return Promise.resolve();
    });

    render(App);
    await screen.findByText('Plus');
    expect(document.documentElement.dataset.theme).toBe('dark');
    expect(document.documentElement.dataset.density).toBe('compact');
    expect(document.documentElement.style.getPropertyValue('--panel-width')).toBe('360px');
    expect(document.documentElement).toHaveAttribute('data-reduced-motion');
    expect(screen.getByRole('button', { name: 'Close OpenQuota' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Pin on Top' })).not.toBeInTheDocument();

    await fireEvent.click(screen.getByRole('button', { name: '68% left' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({ settings: expect.objectContaining({ usageDisplay: 'used' }) }),
      ),
    );
  });
});
