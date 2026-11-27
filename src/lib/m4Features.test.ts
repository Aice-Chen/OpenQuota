import { fireEvent, render, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { codexState, providerCatalogIndex, settingsState } from '../test/appFixtures';
import Dashboard from './Dashboard.svelte';
import { i18n } from './i18n.svelte';
import SettingsScreen from './SettingsScreen.svelte';
import type { PricingStatus, ProviderViewState, UsageViewState } from './types';

const backendMocks = vi.hoisted(() => ({
  getPricingStatus: vi.fn<() => Promise<PricingStatus>>(),
  refreshPricing: vi.fn<() => Promise<PricingStatus>>(),
}));

vi.mock('./backend', async () => {
  const actual = await vi.importActual<typeof import('./backend')>('./backend');
  return {
    ...actual,
    getPricingStatus: backendMocks.getPricingStatus,
    refreshPricing: backendMocks.refreshPricing,
  };
});

describe('M4 absent quota hiding, 0% exhausted display, and OpenRouter pricing refresh', () => {
  beforeEach(() => {
    i18n.setPreference('en');
    backendMocks.getPricingStatus.mockReset();
    backendMocks.refreshPricing.mockReset();
  });

  it('hides absent static quota rows on valid snapshots (e.g. Codex Pro without 5h or Spark)', () => {
    const proSnapshot = structuredClone(codexState.snapshot!);
    proSnapshot.plan = 'Pro 20x';
    proSnapshot.quotas = [
      {
        id: 'weekly',
        label: 'Weekly',
        usedPercent: 7,
        resetsAt: '2026-12-01T00:00:00Z',
        periodSeconds: 604_800,
        format: 'percent',
        usedValue: null,
        limitValue: null,
        estimated: false,
      },
    ];
    const viewState: UsageViewState = {
      providers: {
        codex: {
          ...codexState,
          snapshot: proSnapshot,
        } as ProviderViewState,
      },
    };
    const settings = structuredClone(settingsState.settings);
    settings.providers[0].expanded = true;

    const { queryByText, getByText } = render(Dashboard, {
      viewState,
      settings,
      now: Date.parse('2026-11-26T00:00:00Z'),
      catalog: providerCatalogIndex,
      renamableProviderIds: [],
      onSettingsChange: vi.fn(),
      onCustomizationChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      onCustomize: vi.fn(),
      onOpenProviderCustomize: vi.fn(),
      onRenameProvider: vi.fn(),
      onShare: vi.fn(),
      onShareTotal: vi.fn(),
      onRefresh: vi.fn(),
      onOpenProviderLink: vi.fn(),
      onContentMorph: vi.fn(),
      reducedMotion: true,
      updateStatus: null,
      installingUpdate: false,
      updateProgress: null,
      updateError: null,
      onInstallUpdate: vi.fn(),
      onOpenUpdatePage: vi.fn(),
    });

    expect(getByText('Weekly')).toBeInTheDocument();
    expect(queryByText('Session')).not.toBeInTheDocument();
    expect(queryByText('Spark')).not.toBeInTheDocument();
    expect(queryByText('Spark Weekly')).not.toBeInTheDocument();
  });

  it('keeps 0% remaining (100% used) quotas visible on the dashboard', () => {
    const exhaustedSnapshot = structuredClone(codexState.snapshot!);
    exhaustedSnapshot.quotas = [
      {
        id: 'session',
        label: 'Session',
        usedPercent: 100,
        resetsAt: '2026-11-26T05:00:00Z',
        periodSeconds: 18_000,
        format: 'percent',
        usedValue: null,
        limitValue: null,
        estimated: false,
      },
    ];
    const viewState: UsageViewState = {
      providers: {
        codex: {
          ...codexState,
          snapshot: exhaustedSnapshot,
        } as ProviderViewState,
      },
    };

    const { getByText } = render(Dashboard, {
      viewState,
      settings: settingsState.settings,
      now: Date.parse('2026-11-26T00:00:00Z'),
      catalog: providerCatalogIndex,
      renamableProviderIds: [],
      onSettingsChange: vi.fn(),
      onCustomizationChange: vi.fn(),
      onReorderStart: vi.fn(),
      onReorderEnd: vi.fn(),
      onCustomize: vi.fn(),
      onOpenProviderCustomize: vi.fn(),
      onRenameProvider: vi.fn(),
      onShare: vi.fn(),
      onShareTotal: vi.fn(),
      onRefresh: vi.fn(),
      onOpenProviderLink: vi.fn(),
      onContentMorph: vi.fn(),
      reducedMotion: true,
      updateStatus: null,
      installingUpdate: false,
      updateProgress: null,
      updateError: null,
      onInstallUpdate: vi.fn(),
      onOpenUpdatePage: vi.fn(),
    });

    expect(getByText('Session')).toBeInTheDocument();
    expect(getByText('0% left')).toBeInTheDocument();
  });

  it('loads pricing status and triggers manual pricing refresh in SettingsScreen', async () => {
    backendMocks.getPricingStatus.mockResolvedValue({
      modelCount: 1200,
      openrouterModelCount: 350,
      lastUpdatedAt: '2026-11-26T00:00:00Z',
    });
    backendMocks.refreshPricing.mockResolvedValue({
      modelCount: 1280,
      openrouterModelCount: 410,
      lastUpdatedAt: '2026-11-26T04:00:00Z',
    });

    const { getByRole, findByText } = render(SettingsScreen, {
      settingsView: settingsState,
      platform: 'windows',
      panelHeightMode: 'automatic',
      onChange: vi.fn(),
      onPanelHeightModeChange: vi.fn(),
      onRequestNotifications: vi.fn(),
      onOpenNotificationSettings: vi.fn(),
      updateError: null,
      checkingUpdate: false,
      onCheckForUpdates: vi.fn(),
      onCustomize: vi.fn(),
      onCopyLogPath: vi.fn().mockResolvedValue(undefined),
      onOpenLogFolder: vi.fn().mockResolvedValue(undefined),
      onResetAllSettings: vi.fn(),
    });

    expect(await findByText('1200 models cached')).toBeInTheDocument();

    await fireEvent.click(getByRole('button', { name: 'Update Prices' }));
    await waitFor(() => {
      expect(backendMocks.refreshPricing).toHaveBeenCalledTimes(1);
    });
    expect(await findByText('Pricing catalog updated (1280 models)')).toBeInTheDocument();
  });
});
