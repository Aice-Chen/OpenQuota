import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import type { PanelHeightMode } from './lib/backend';
import type {
  AppSettings,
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
  linkIndex?: number;
  height?: number;
  section?: string | null;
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

describe('OpenQuota tray popup dashboard', () => {
  beforeEach(() => {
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
      if (command === 'open_provider_link') return Promise.resolve();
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
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.reject(new Error(`unexpected command ${command}`));
    });
  });
  afterEach(cleanup);

  it('renders quota, total spend without share button, and streamlined footer actions', async () => {
    const userAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
    });
    try {
      const { container } = render(App);
      expect(await screen.findByText('Plus')).toBeInTheDocument();
      expect(screen.getByRole('progressbar', { name: 'Session used' })).toHaveAttribute(
        'aria-valuenow',
        '32',
      );
      expect(screen.getByRole('progressbar', { name: 'Weekly used' })).toBeInTheDocument();
      const topSummary = screen.getByRole('region', { name: 'Top Summary' });
      expect(topSummary).toBeInTheDocument();
      expect(within(topSummary).queryByLabelText(/Share/)).not.toBeInTheDocument();
      expect(screen.getByRole('region', { name: 'Usage Trend' })).toBeInTheDocument();
      expect(container.querySelector('.spend-ring__label')).toHaveAttribute(
        'data-tooltip',
        '$3.84 · Estimated locally, so it may be off',
      );
      expect(
        screen.queryByText(`OpenQuota ${import.meta.env.APP_VERSION}`),
      ).not.toBeInTheDocument();
      expect(screen.queryByLabelText('Open options')).not.toBeInTheDocument();
      expect(container.querySelector('.floating-chrome')).not.toBeInTheDocument();

      // Verify exact right-side footer icon order: Pin -> MiniHub -> Open Dashboard
      const actionButtons = [
        ...container.querySelectorAll<HTMLButtonElement>('.footer-actions button'),
      ];
      expect(actionButtons.map((b) => b.getAttribute('aria-label'))).toEqual([
        'Pin on Top',
        'Show MiniHub',
        'Open Dashboard',
      ]);

      await fireEvent.click(screen.getByRole('button', { name: 'Open Dashboard' }));
      expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'quotas' });
    } finally {
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
    }
  });

  it('toggles pinned on top mode from the footer pin when a tray is available', async () => {
    render(App);
    await screen.findByText('Plus');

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

    await fireEvent.click(screen.getByRole('button', { name: 'Unpin from Top' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ windowMode: 'popup' }),
        }),
      ),
    );
  });

  it('pins in place without adding extra top chrome and supports dragging from the footer or card background', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const userAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
    });
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, windowMode: 'floating' as const },
        });
      if (command === 'get_panel_resize_edge') return Promise.resolve('top');
      return defaultInvoke(command, args);
    });

    try {
      const { container } = render(App);
      await screen.findByText('Plus');
      expect(container.querySelector('.floating-chrome')).not.toBeInTheDocument();
      expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
        'panel-resize-dragger--top',
      );

      const footer = container.querySelector<HTMLElement>('.footer')!;
      await fireEvent.pointerDown(footer, { button: 0 });
      expect(mocks.startDragging).toHaveBeenCalledTimes(1);

      const content = container.querySelector<HTMLElement>('.content')!;
      await fireEvent.pointerDown(content, { button: 0, clientX: 40, clientY: 40 });
      expect(mocks.startDragging).toHaveBeenCalledTimes(1);
      await fireEvent.pointerMove(window, { buttons: 1, clientX: 48, clientY: 46 });
      expect(mocks.startDragging).toHaveBeenCalledTimes(2);
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
    }
  });

  it('refreshes the resize edge after switching from pinned top-edge placement back to bottom tray popup', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const userAgent = navigator.userAgent;
    Object.defineProperty(navigator, 'userAgent', {
      configurable: true,
      value: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)',
    });
    let appliedMode: AppSettings['windowMode'] = 'floating';
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: { ...settingsState.settings, windowMode: 'floating' as const },
        });
      if (command === 'save_app_settings') {
        appliedMode = args?.settings?.windowMode ?? appliedMode;
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      }
      if (command === 'get_panel_resize_edge')
        return Promise.resolve(appliedMode === 'floating' ? 'bottom' : 'top');
      return defaultInvoke(command, args);
    });

    try {
      render(App);
      await screen.findByText('Plus');
      await waitFor(() =>
        expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
          'panel-resize-dragger--bottom',
        ),
      );
      await fireEvent.click(screen.getByRole('button', { name: 'Unpin from Top' }));
      await waitFor(() =>
        expect(screen.getByRole('separator', { name: 'Resize panel height' })).toHaveClass(
          'panel-resize-dragger--top',
        ),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      Object.defineProperty(navigator, 'userAgent', { configurable: true, value: userAgent });
    }
  });

  it('renders Claude and Antigravity independently with provider-specific quota formats', async () => {
    const multiProviderSettings = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
        providers: [
          {
            id: 'claude',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'claude.session',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
              {
                id: 'claude.extra',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: false,
              },
            ],
          },
          ...settingsState.settings.providers,
          {
            id: 'antigravity',
            enabled: true,
            detected: true,
            expanded: false,
            metrics: [
              {
                id: 'antigravity.geminiPro',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
              {
                id: 'antigravity.geminiWeekly',
                enabled: true,
                section: 'alwaysVisible' as const,
                pinned: true,
              },
            ],
          },
        ],
      },
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: { claude: claudeState, codex: codexState, antigravity: antigravityState },
        });
      if (command === 'get_app_settings') return Promise.resolve(multiProviderSettings);
      if (command === 'check_for_updates')
        return Promise.resolve({
          available: false,
          currentVersion: '0.1.0',
          version: null,
          body: null,
          installable: true,
          releaseUrl: 'https://github.com/deviffyy/OpenQuota/releases/latest',
        });
      return Promise.resolve(multiProviderSettings);
    });

    render(App);
    expect(await screen.findByRole('heading', { name: 'Claude' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Antigravity' })).toBeInTheDocument();
    expect(screen.getByText('$12.50 / $50')).toBeInTheDocument();
    expect(screen.getAllByRole('progressbar')).toHaveLength(5);
    expect(
      within(screen.getByRole('region', { name: 'Top Summary' })).getByRole('img', {
        name: 'Only includes Claude and Codex',
      }),
    ).toBeInTheDocument();
  });

  it('renames an observed Claude card from its context menu', async () => {
    const claudeSettings: SettingsViewState = {
      ...settingsState,
      settings: {
        ...settingsState.settings,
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
        ],
      },
    };
    const claudeUsage: UsageViewState = { providers: { claude: claudeState } };
    mockInvoke((command: string, args?: InvokeArgs) => {
      if (
        command === 'get_usage_state' ||
        command === 'refresh_usage' ||
        command === 'refresh_provider_usage'
      )
        return Promise.resolve(claudeUsage);
      if (command === 'get_app_settings') return Promise.resolve(claudeSettings);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...claudeSettings,
          settings: args?.settings ?? claudeSettings.settings,
        });
      if (command === 'get_panel_resize_edge') return Promise.resolve('bottom');
      if (command === 'get_panel_height_mode') return Promise.resolve('automatic');
      if (command === 'fit_panel_to_content') return Promise.resolve(true);
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'Claude provider' });
    await fireEvent.contextMenu(provider);
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Rename…' }));
    const dialog = screen.getByRole('dialog', { name: 'Rename Card' });
    const input = within(dialog).getByRole('textbox', { name: 'Name' });
    await fireEvent.input(input, { target: { value: 'Personal' } });
    await fireEvent.click(within(dialog).getByRole('button', { name: 'Rename' }));

    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('save_app_settings', {
        expectedSettingsRevision: 0,
        expectedAccountRevision: 0,
        settings: expect.objectContaining({ providerNames: { claude: 'Personal' } }),
      }),
    );
    expect(await screen.findByRole('heading', { name: 'Personal' })).toBeInTheDocument();
  });

  it('persists Top Summary metric and period choices', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('combobox', { name: 'Top Summary Metric' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Tokens' }));
    await fireEvent.click(screen.getByRole('button', { name: '30 Days' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({
          settings: expect.objectContaining({ totalSpendPeriod: 'last30Days' }),
        }),
      ),
    );
  });

  it('explains unavailable cost and reveals measured tokens for the same period', async () => {
    mockInvoke((command: string, args?: { settings?: SettingsViewState['settings'] }) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: {
            codex: {
              ...codexState,
              snapshot: {
                ...codexState.snapshot!,
                usage: {
                  ...codexState.snapshot!.usage,
                  today: {
                    tokens: 2_100_000,
                    estimatedCostUsd: null,
                    costEstimated: true,
                    estimateComplete: false,
                  },
                },
              },
            },
          },
        });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'save_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: args?.settings ?? settingsState.settings,
        });
      return Promise.resolve(liveState);
    });
    render(App);
    const totalSpend = await screen.findByRole('region', { name: 'Top Summary' });
    expect(within(totalSpend).getByText('No cost data for this period')).toBeInTheDocument();
    await fireEvent.click(within(totalSpend).getByRole('combobox', { name: 'Top Summary Metric' }));
    await fireEvent.click(screen.getByRole('option', { name: 'Tokens' }));
    expect(within(totalSpend).getByText('Codex')).toBeInTheDocument();
    expect(within(totalSpend).getAllByText('2.1M')).toHaveLength(2);
  });

  it('reveals On Demand metrics without losing their saved order', async () => {
    render(App);
    await screen.findByText('Plus');
    expect(screen.queryByText('$3.84 · 2.1M tokens')).not.toBeInTheDocument();
    await fireEvent.click(screen.getByRole('button', { name: 'Show more' }));
    expect(screen.getByText('$3.84 · 2.1M tokens')).toBeInTheDocument();
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith('save_app_settings', expect.any(Object)),
    );
  });

  it('renders the Top Summary ring as separated rounded SVG sectors', async () => {
    render(App);
    expect(await screen.findByRole('region', { name: 'Top Summary' })).toBeInTheDocument();
    await waitFor(() => expect(document.querySelector('.spend-ring svg')).not.toBeNull());
    const segment = document.querySelector('.spend-ring__segment');
    expect(segment?.tagName).toBe('path');
    expect(segment?.getAttribute('d')).toMatch(/^M .* A .* Q .* Z$/);
    expect(document.querySelector('.spend-ring__track')).toBeNull();
    expect(document.querySelector('.period-switcher__selection')).not.toBeNull();
  });

  it('persists Used/Left changes made directly from a quota row', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('button', { name: '68% left' }));
    await waitFor(() =>
      expect(mocks.invoke).toHaveBeenCalledWith(
        'save_app_settings',
        expect.objectContaining({ settings: expect.objectContaining({ usageDisplay: 'used' }) }),
      ),
    );
  });

  it('shows standalone floating chrome when tray integration is unavailable', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          trayAvailable: false,
          platformSummary: 'GNOME · Wayland · standalone window',
        });
      return Promise.resolve();
    });
    render(App);
    await screen.findByText('Plus');
    expect(screen.getByRole('button', { name: 'Close OpenQuota' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Pin on Top' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Open Dashboard' })).toBeInTheDocument();
  });

  it('preserves cached values and exposes a retryable stale refresh error', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({
          providers: {
            codex: {
              ...codexState,
              source: 'cache',
              stale: true,
              error: 'Could not connect to Codex.',
              errorKind: 'network',
            },
          },
        });
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'refresh_provider_usage') return Promise.resolve(liveState);
      return Promise.resolve(liveState);
    });
    render(App);
    expect(await screen.findByRole('alert')).toHaveTextContent('Could not connect to Codex.');
    const retry = screen.getByRole('button', { name: 'Retry Codex' });
    retry.focus();
    await fireEvent.click(retry);
    expect(mocks.invoke).toHaveBeenCalledWith('refresh_provider_usage', { providerId: 'codex' });
  });

  it('supports manual refresh, Ctrl+, settings shortcut, Ctrl+Q quit, and Escape close', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.click(screen.getByRole('button', { name: 'Refresh all provider usage' }));
    await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('refresh_usage'));

    await fireEvent.keyDown(document, { key: ',', ctrlKey: true });
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', { section: 'settings' });

    await fireEvent.keyDown(document, { key: 'q', ctrlKey: true });
    expect(mocks.invoke).toHaveBeenCalledWith('quit_app');

    await fireEvent.keyDown(document, { key: 'Escape' });
    expect(mocks.invoke).toHaveBeenCalledWith('dismiss_main_window');
  });

  it('routes Configure button on unauthenticated API-key providers to Desktop Dashboard services', async () => {
    const definition = providerCatalog.providers.find((provider) => provider.id === 'openrouter')!;
    const failedOpenRouter: ProviderViewState = {
      source: 'none',
      refreshing: false,
      stale: false,
      error: 'Add an OpenRouter API key in Customize to view usage.',
      errorKind: 'authentication',
      lastAttemptAt: new Date().toISOString(),
      snapshot: null,
    };
    mockInvoke((command: string) => {
      if (command === 'get_usage_state')
        return Promise.resolve({ providers: { openrouter: failedOpenRouter } });
      if (command === 'get_app_settings')
        return Promise.resolve({
          ...settingsState,
          settings: {
            ...settingsState.settings,
            providers: [
              {
                id: 'openrouter',
                enabled: true,
                detected: false,
                expanded: false,
                metrics: definition.metrics.map((metric) => ({
                  id: metric.id,
                  enabled: metric.defaultEnabled,
                  section: metric.defaultSection,
                  pinned: metric.defaultPinned,
                })),
              },
            ],
          },
        });
      if (command === 'open_dashboard_window') return Promise.resolve();
      return Promise.resolve();
    });

    render(App);
    const provider = await screen.findByRole('group', { name: 'OpenRouter provider' });
    await fireEvent.click(within(provider).getByRole('button', { name: 'Configure OpenRouter' }));
    expect(mocks.invoke).toHaveBeenCalledWith('open_dashboard_window', {
      section: 'services:openrouter',
    });
  });

  it('restores automatic panel height from footer button and resize grip double-click', async () => {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      value: {},
    });
    const defaultInvoke = mocks.invoke.getMockImplementation()!;
    let persistedHeightMode: PanelHeightMode = 'manual';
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

      persistedHeightMode = 'manual';
      const grip = screen.getByRole('separator', { name: 'Resize panel height' });
      await fireEvent.pointerDown(grip, { button: 0, detail: 1 });
      await waitFor(() => expect(mocks.invoke).toHaveBeenCalledWith('lock_panel_resize_axis'));
      await fireEvent.pointerDown(grip, { button: 0, detail: 2 });
      await waitFor(() =>
        expect(
          mocks.invoke.mock.calls.filter(([command]) => command === 'set_panel_height_automatic'),
        ).toHaveLength(2),
      );
    } finally {
      delete (window as Window & { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    }
  });

  it('supports keyboard navigation and metric hiding in dashboard context menus without Share Screenshot', async () => {
    render(App);
    await screen.findByText('Plus');
    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Codex provider' }), {
      clientX: 120,
      clientY: 180,
    });
    expect(screen.queryByRole('menuitem', { name: 'Share Screenshot' })).not.toBeInTheDocument();
    const hide = screen.getByRole('menuitem', { name: 'Hide Codex' });
    await waitFor(() => expect(hide).toHaveFocus());
    await fireEvent.keyDown(hide, { key: 'ArrowDown' });
    expect(screen.getByRole('menuitem', { name: 'Refresh Codex' })).toHaveFocus();
    await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    expect(document.querySelector('.context-menu')).toBeNull();

    await fireEvent.contextMenu(screen.getByRole('group', { name: 'Session options' }), {
      clientX: 120,
      clientY: 180,
    });
    await fireEvent.click(screen.getByRole('menuitem', { name: 'Hide' }));
    await waitFor(() => {
      const save = [...mocks.invoke.mock.calls]
        .reverse()
        .find((call: unknown[]) => call[0] === 'save_app_settings');
      const settings = (save?.[1] as { settings?: AppSettings } | undefined)?.settings;
      const session = settings?.providers
        .find((provider) => provider.id === 'codex')
        ?.metrics.find((metric) => metric.id === 'codex.session');
      expect(session).toMatchObject({ enabled: false, pinned: true });
    });
  });

  it('honors system and app reduced-motion preferences', async () => {
    const originalMatchMedia = window.matchMedia;
    window.matchMedia = vi.fn().mockReturnValue({
      matches: true,
      media: '(prefers-reduced-motion: reduce)',
      onchange: null,
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      addListener: vi.fn(),
      removeListener: vi.fn(),
      dispatchEvent: vi.fn(),
    });
    try {
      render(App);
      await waitFor(() => expect(document.documentElement).toHaveAttribute('data-reduced-motion'));
    } finally {
      window.matchMedia = originalMatchMedia;
    }
  });
});
