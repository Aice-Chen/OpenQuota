import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import App from './App.svelte';
import { i18n } from './lib/i18n.svelte';
import type { SettingsViewState, UsageViewState } from './lib/types';
import {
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
}));
vi.mock('@tauri-apps/api/core', () => ({ invoke: mocks.invoke }));
vi.mock('@tauri-apps/api/event', () => ({ listen: mocks.listen }));
vi.mock('@tauri-apps/api/window', () => ({
  currentMonitor: mocks.currentMonitor,
  getCurrentWindow: () => ({
    scaleFactor: () => Promise.resolve(1),
    innerSize: () => Promise.resolve({ width: 320, height: 600 }),
  }),
}));

type InvokeArgs = { settings?: SettingsViewState['settings']; section?: string | null };
type InvokeImplementation = (command: string, args?: InvokeArgs) => unknown;

function mockInvoke(implementation: InvokeImplementation) {
  mocks.invoke.mockImplementation((command: string, args?: InvokeArgs) => {
    if (command === 'get_bootstrap_state') {
      return Promise.all([
        implementation('get_usage_state', args),
        implementation('get_app_settings', args),
      ]).then(([usage, settings]) => ({ usage, settings, catalog: providerCatalog }));
    }
    return implementation(command, args);
  });
}

describe('OpenQuota Tray Popup customization reflection and Desktop Dashboard delegation', () => {
  beforeEach(() => {
    i18n.setPreference('en');
    mocks.currentMonitor.mockResolvedValue({
      scaleFactor: 1,
      workArea: { size: { width: 1280, height: 700 } },
    });
    mocks.listen.mockReset().mockResolvedValue(vi.fn());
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

  it('keeps the Tray Popup free of nested Customize/Settings screens and drag-reorder grips', async () => {
    const { container } = render(App);
    await screen.findByText('Plus');

    expect(container.querySelector('[data-reorder-handle]')).toBeNull();
    expect(container.querySelector('[data-reorder-touch-handle]')).toBeNull();
    expect(screen.queryByRole('heading', { name: 'Customize' })).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Settings' })).not.toBeInTheDocument();

    // Pressing Enter does not navigate to a nested Customize screen inside the popup
    await fireEvent.keyDown(document, { key: 'Enter' });
    expect(screen.queryByRole('heading', { name: 'Customize' })).not.toBeInTheDocument();
  });

  it('reactively reflects external settings-state updates from the Desktop Dashboard', async () => {
    let emitSettingsState: ((event: { payload: SettingsViewState }) => void) | undefined;
    let emitUsageState: ((event: { payload: UsageViewState }) => void) | undefined;
    mocks.listen.mockImplementation(
      (eventName: string, handler: (event: { payload: unknown }) => void) => {
        if (eventName === 'settings-state') {
          emitSettingsState = handler as (event: { payload: SettingsViewState }) => void;
        }
        if (eventName === 'usage-state') {
          emitUsageState = handler as (event: { payload: UsageViewState }) => void;
        }
        return Promise.resolve(vi.fn());
      },
    );

    render(App);
    await screen.findByRole('group', { name: 'Codex provider' });
    expect(screen.getByRole('button', { name: 'View details' })).toBeInTheDocument();

    await waitFor(() => expect(emitSettingsState).toBeTypeOf('function'));
    emitUsageState?.({
      payload: {
        providers: {
          claude: claudeState,
          codex: codexState,
        },
      },
    });
    emitSettingsState?.({
      payload: {
        ...settingsState,
        settingsRevision: 1,
        settings: {
          ...settingsState.settings,
          showTotalSpend: false,
          providerNames: { claude: 'Anthropic Claude' },
          accountNames: { codex: 'Main' },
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
            settingsState.settings.providers[0],
          ],
        },
      },
    });

    expect(
      await screen.findByRole('group', { name: 'Anthropic Claude provider' }),
    ).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Codex · Main provider' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'View details' })).not.toBeInTheDocument();
  });

  it('reloads persisted settings and shows an alert when a quick setting save fails', async () => {
    mockInvoke((command: string) => {
      if (command === 'get_usage_state') return Promise.resolve(liveState);
      if (command === 'get_app_settings') return Promise.resolve(settingsState);
      if (command === 'save_app_settings') return Promise.reject('MiniHub could not be toggled.');
      return Promise.resolve();
    });

    render(App);
    await screen.findByText('Plus');
    const miniHub = screen.getByRole('button', { name: 'Show MiniHub' });
    await fireEvent.click(miniHub);

    expect(await screen.findByRole('alert')).toHaveTextContent('MiniHub could not be toggled.');
    await waitFor(() => expect(miniHub).toHaveAttribute('aria-pressed', 'false'));
    expect(mocks.invoke).toHaveBeenCalledWith('get_app_settings');
  });
});
