import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { i18n } from '../i18n.svelte';
import { settingsState } from '../../test/appFixtures';
import type {
  AnalyticsStorageStats,
  BootstrapState,
  CapacityAnalyticsResult,
  DashboardSection,
  ProviderCatalog,
  SettingsViewState,
  TokenAnalyticsResult,
  UsageViewState,
} from '../types';
import DesktopDashboardApp from './DesktopDashboardApp.svelte';

const mocks = vi.hoisted(() => {
  let dashboardNavigateHandler: ((section: DashboardSection | string) => void) | null = null;
  return {
    getBootstrapState: vi.fn(),
    refreshUsage: vi.fn(),
    refreshProviderUsage: vi.fn(),
    claimCodexResetCredit: vi.fn(),
    saveAppSettings: vi.fn(),
    getAppSettings: vi.fn(),
    getTokenAnalytics: vi.fn(),
    exportTokenAnalytics: vi.fn(),
    getCapacityAnalytics: vi.fn(),
    getAnalyticsStorageStats: vi.fn(),
    clearAnalyticsData: vi.fn(),
    getProviderApiKeyState: vi.fn(),
    saveProviderApiKey: vi.fn(),
    openProviderLink: vi.fn(),
    checkForApplicationUpdates: vi.fn(),
    getPricingStatus: vi.fn(),
    refreshPricing: vi.fn(),
    getLogPath: vi.fn(),
    openLogFolder: vi.fn(),
    openNotificationSettings: vi.fn(),
    resetAllSettings: vi.fn(),
    getPanelHeightMode: vi.fn(() => Promise.resolve('automatic' as const)),
    setPanelHeightAutomatic: vi.fn(() => Promise.resolve()),
    setPanelHeightManual: vi.fn(() => Promise.resolve()),
    onPanelHeightModeChanged: vi.fn(() => Promise.resolve(() => {})),
    takePendingDashboardSection: vi.fn(() =>
      Promise.resolve(null as DashboardSection | string | null),
    ),
    onUsageState: vi.fn(() => Promise.resolve(() => {})),
    onSettingsState: vi.fn(() => Promise.resolve(() => {})),
    onCatalogState: vi.fn(() => Promise.resolve(() => {})),
    onUpdateProgress: vi.fn(() => Promise.resolve(() => {})),
    onDashboardNavigate: vi.fn((handler: (section: DashboardSection | string) => void) => {
      dashboardNavigateHandler = handler;
      return Promise.resolve(() => {
        if (dashboardNavigateHandler === handler) dashboardNavigateHandler = null;
      });
    }),
    emitNavigate(section: DashboardSection | string) {
      dashboardNavigateHandler?.(section);
    },
    winClose: vi.fn(() => Promise.resolve()),
    winMin: vi.fn(() => Promise.resolve()),
    winMax: vi.fn(() => Promise.resolve()),
    winIsMax: vi.fn(() => Promise.resolve(false)),
    winDrag: vi.fn(() => Promise.resolve()),
  };
});

vi.mock('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({
    close: mocks.winClose,
    minimize: mocks.winMin,
    toggleMaximize: mocks.winMax,
    isMaximized: mocks.winIsMax,
    startDragging: mocks.winDrag,
  }),
}));

vi.mock('../backend', async () => {
  const actual = await vi.importActual<typeof import('../backend')>('../backend');
  return {
    ...actual,
    getBootstrapState: mocks.getBootstrapState,
    refreshUsage: mocks.refreshUsage,
    refreshProviderUsage: mocks.refreshProviderUsage,
    claimCodexResetCredit: mocks.claimCodexResetCredit,
    saveAppSettings: mocks.saveAppSettings,
    getAppSettings: mocks.getAppSettings,
    getTokenAnalytics: mocks.getTokenAnalytics,
    exportTokenAnalytics: mocks.exportTokenAnalytics,
    getCapacityAnalytics: mocks.getCapacityAnalytics,
    getAnalyticsStorageStats: mocks.getAnalyticsStorageStats,
    clearAnalyticsData: mocks.clearAnalyticsData,
    getProviderApiKeyState: mocks.getProviderApiKeyState,
    saveProviderApiKey: mocks.saveProviderApiKey,
    openProviderLink: mocks.openProviderLink,
    checkForApplicationUpdates: mocks.checkForApplicationUpdates,
    getPricingStatus: mocks.getPricingStatus,
    refreshPricing: mocks.refreshPricing,
    getLogPath: mocks.getLogPath,
    openLogFolder: mocks.openLogFolder,
    openNotificationSettings: mocks.openNotificationSettings,
    resetAllSettings: mocks.resetAllSettings,
    getPanelHeightMode: mocks.getPanelHeightMode,
    setPanelHeightAutomatic: mocks.setPanelHeightAutomatic,
    setPanelHeightManual: mocks.setPanelHeightManual,
    onPanelHeightModeChanged: mocks.onPanelHeightModeChanged,
    takePendingDashboardSection: mocks.takePendingDashboardSection,
    onUsageState: mocks.onUsageState,
    onSettingsState: mocks.onSettingsState,
    onCatalogState: mocks.onCatalogState,
    onUpdateProgress: mocks.onUpdateProgress,
    onDashboardNavigate: mocks.onDashboardNavigate,
  };
});

const FIXED_NOW_MS = Date.UTC(2026, 11, 2, 12, 0, 0);

function makeCatalog(): ProviderCatalog {
  return {
    multiAccountProviderIds: ['claude'],
    apiKeyProviderIds: ['openrouter', 'zai'],
    removableProviderIds: ['claude@1234abcd'],
    providers: [
      {
        id: 'claude',
        displayName: 'Claude',
        shortName: 'Cl',
        fallbackEnabled: false,
        dynamicQuotas: true,
        localUsageSourceNote: 'From your Claude usage history (estimated)',
        links: [
          { label: 'Dashboard', url: 'https://claude.ai/settings/usage' },
          { label: 'Status', url: 'https://status.anthropic.com' },
        ],
        metrics: [
          {
            id: 'claude.session',
            label: 'Session',
            source: { kind: 'quota', sourceId: 'session', sessionWindow: true },
            pinnable: true,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: true,
            tray: { shortLabel: 'S', suffix: null },
          },
          {
            id: 'claude.weekly',
            label: 'Weekly',
            source: { kind: 'quota', sourceId: 'weekly', sessionWindow: false },
            pinnable: true,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: true,
            tray: { shortLabel: 'W', suffix: null },
          },
          {
            id: 'claude.opusWeekly',
            label: 'Opus · Week',
            source: { kind: 'quota', sourceId: 'opusWeekly', sessionWindow: false },
            pinnable: false,
            defaultEnabled: true,
            defaultSection: 'onDemand',
            defaultPinned: false,
            tray: null,
          },
          {
            id: 'claude.extra',
            label: 'Extra Usage',
            source: { kind: 'quotaOrValue', sourceId: 'extra', sessionWindow: false },
            pinnable: false,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: false,
            tray: null,
          },
          {
            id: 'claude.today',
            label: 'Today',
            source: { kind: 'usage', period: 'today' },
            pinnable: false,
            defaultEnabled: true,
            defaultSection: 'onDemand',
            defaultPinned: false,
            tray: null,
          },
        ],
      },
      {
        id: 'claude@1234abcd',
        displayName: 'Claude',
        shortName: 'Cl',
        fallbackEnabled: false,
        localUsageSourceNote: null,
        links: [],
        metrics: [],
      },
      {
        id: 'codex',
        displayName: 'Codex',
        shortName: 'Cx',
        fallbackEnabled: true,
        localUsageSourceNote: 'From your Codex logs (estimated)',
        links: [],
        metrics: [
          {
            id: 'codex.weekly',
            label: 'Codex · Week',
            source: { kind: 'quota', sourceId: 'weekly', sessionWindow: false },
            pinnable: true,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: true,
            tray: { shortLabel: 'W', suffix: null },
          },
          {
            id: 'codex.rateLimitResets',
            label: 'Rate Limit Resets',
            source: { kind: 'value', sourceId: 'rateLimitResets' },
            pinnable: false,
            defaultEnabled: true,
            defaultSection: 'onDemand',
            defaultPinned: false,
            tray: null,
          },
          {
            id: 'codex.today',
            label: 'Today',
            source: { kind: 'usage', period: 'today' },
            pinnable: false,
            defaultEnabled: true,
            defaultSection: 'onDemand',
            defaultPinned: false,
            tray: null,
          },
        ],
      },
      {
        id: 'copilot',
        displayName: 'Copilot',
        shortName: 'Co',
        fallbackEnabled: false,
        localUsageSourceNote: null,
        links: [],
        metrics: [
          {
            id: 'copilot.premium',
            label: 'Credits',
            source: { kind: 'quota', sourceId: 'premium', sessionWindow: false },
            pinnable: true,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: true,
            tray: { shortLabel: 'C', suffix: null },
          },
        ],
      },
      {
        id: 'openrouter',
        displayName: 'OpenRouter',
        shortName: 'OR',
        fallbackEnabled: false,
        localUsageSourceNote: null,
        links: [],
        metrics: [],
      },
      {
        id: 'zai',
        displayName: 'Z.ai',
        shortName: 'Z',
        fallbackEnabled: false,
        localUsageSourceNote: null,
        links: [],
        metrics: [],
      },
    ],
  };
}

function makeBootstrap(language: 'zhCn' | 'en' = 'zhCn'): BootstrapState {
  const claudeResetIso = new Date(FIXED_NOW_MS + 2 * 3_600_000).toISOString();
  const weekResetIso = new Date(FIXED_NOW_MS + 4 * 86_400_000).toISOString();
  const backupResetIso = new Date(FIXED_NOW_MS + 3 * 3_600_000).toISOString();

  const usage: UsageViewState = {
    lastFullRefreshAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
    providers: {
      claude: {
        source: 'live',
        refreshing: false,
        stale: false,
        error: null,
        errorKind: null,
        lastAttemptAt: null,
        accountLabel: 'Work',
        activeAccount: true,
        snapshot: {
          providerId: 'claude',
          plan: 'Max 5x',
          refreshedAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
          warnings: [],
          quotas: [
            {
              id: 'session',
              label: 'Session',
              usedPercent: 62,
              resetsAt: claudeResetIso,
              periodSeconds: 18_000,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
            {
              id: 'weekly',
              label: 'Weekly',
              usedPercent: 36,
              resetsAt: weekResetIso,
              periodSeconds: 604_800,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
            {
              id: 'opusWeekly',
              label: 'Opus · Week',
              usedPercent: 82,
              resetsAt: weekResetIso,
              periodSeconds: 604_800,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
            {
              id: 'extra',
              label: 'Extra Usage',
              usedPercent: 36.8,
              resetsAt: null,
              periodSeconds: 0,
              format: 'dollars',
              usedValue: 18.4,
              limitValue: 50,
              estimated: false,
            },
          ],
          valueMetrics: [],
          statusMetrics: [],
          notices: [],
          usage: {
            today: {
              tokens: 1_500_000,
              estimatedCostUsd: 12.5,
              costEstimated: true,
              estimateComplete: true,
            },
            yesterday: null,
            last30Days: null,
            daily: [],
            unknownModels: [],
          },
        },
      },
      'claude@1234abcd': {
        source: 'live',
        refreshing: false,
        stale: false,
        error: null,
        errorKind: null,
        lastAttemptAt: null,
        accountLabel: 'Personal',
        activeAccount: false,
        snapshot: {
          providerId: 'claude@1234abcd',
          plan: 'Pro',
          refreshedAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
          warnings: [],
          quotas: [
            {
              id: 'session',
              label: 'Session',
              usedPercent: 18,
              resetsAt: backupResetIso,
              periodSeconds: 18_000,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
            {
              id: 'weekly',
              label: 'Weekly',
              usedPercent: 9,
              resetsAt: weekResetIso,
              periodSeconds: 604_800,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
          ],
          valueMetrics: [],
          statusMetrics: [],
          notices: [],
          usage: {
            today: null,
            yesterday: null,
            last30Days: null,
            daily: [],
            unknownModels: [],
          },
        },
      },
      codex: {
        source: 'live',
        refreshing: false,
        stale: false,
        error: null,
        errorKind: null,
        lastAttemptAt: null,
        accountEmail: 'chen.work@openai.com',
        activeAccount: true,
        snapshot: {
          providerId: 'codex',
          plan: 'Plus',
          refreshedAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
          warnings: [],
          quotas: [
            {
              id: 'weekly',
              label: 'Codex · Week',
              usedPercent: 29,
              resetsAt: weekResetIso,
              periodSeconds: 604_800,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
          ],
          valueMetrics: [],
          statusMetrics: [],
          notices: [],
          usage: {
            today: null,
            yesterday: null,
            last30Days: null,
            daily: [],
            unknownModels: [],
          },
        },
      },
      copilot: {
        source: 'live',
        refreshing: false,
        stale: false,
        error: null,
        errorKind: null,
        lastAttemptAt: null,
        activeAccount: true,
        snapshot: {
          providerId: 'copilot',
          plan: 'Pro',
          refreshedAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
          warnings: [],
          quotas: [
            {
              id: 'premium',
              label: 'Credits',
              usedPercent: 45,
              resetsAt: weekResetIso,
              periodSeconds: 2_592_000,
              format: 'percent',
              usedValue: null,
              limitValue: null,
              estimated: false,
            },
          ],
          valueMetrics: [],
          statusMetrics: [],
          notices: [],
          usage: {
            today: null,
            yesterday: null,
            last30Days: null,
            daily: [],
            unknownModels: [],
          },
        },
      },
    },
  };

  const viewSettings: SettingsViewState = {
    ...settingsState,
    renamableProviderIds: ['claude', 'codex'],
    settings: {
      ...settingsState.settings,
      language,
      analyticsRetentionDays: 365,
      subscriptionMonthlyCents: { claude: 10000, codex: 2000 },
      providers: [
        {
          id: 'claude',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'claude.session', enabled: true, section: 'alwaysVisible', pinned: true },
            { id: 'claude.weekly', enabled: true, section: 'alwaysVisible', pinned: true },
            { id: 'claude.opusWeekly', enabled: true, section: 'onDemand', pinned: false },
            { id: 'claude.extra', enabled: true, section: 'alwaysVisible', pinned: false },
          ],
        },
        {
          id: 'claude@1234abcd',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [],
        },
        {
          id: 'codex',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'codex.weekly', enabled: true, section: 'alwaysVisible', pinned: true },
            { id: 'codex.rateLimitResets', enabled: true, section: 'onDemand', pinned: false },
          ],
        },
        {
          id: 'copilot',
          enabled: true,
          detected: true,
          expanded: false,
          metrics: [
            { id: 'copilot.premium', enabled: true, section: 'alwaysVisible', pinned: true },
          ],
        },
        {
          id: 'openrouter',
          enabled: false,
          detected: false,
          expanded: false,
          metrics: [],
        },
        {
          id: 'zai',
          enabled: false,
          detected: false,
          expanded: false,
          metrics: [],
        },
      ],
    },
  };

  return {
    usage,
    settings: viewSettings,
    catalog: makeCatalog(),
  };
}

function makeTokenResult(): TokenAnalyticsResult {
  return {
    summary: {
      windowStartMs: FIXED_NOW_MS - 30 * 86_400_000,
      windowEndMs: FIXED_NOW_MS,
      uncachedInputTokens: 27_000_000,
      cacheWriteTokens: 48_000_000,
      cacheReadTokens: 253_000_000,
      outputTokens: 14_800_000,
      reasoningTokens: 2_000_000,
      promptTokens: 328_000_000,
      totalTokens: 342_800_000,
      turnCount: 840,
      cacheHitRate: 0.882,
      avgContextLength: 64_000,
      estimatedCostUsd: 386.4,
      subscriptionMonthlyFeeUsd: 120,
      subscriptionMultiplier: 3.22,
      attributedTokens: 330_400_000,
      unattributedTokens: 12_400_000,
      hasUnattributedUsage: true,
    },
    hourlySeries: [],
    dailySeries: [
      {
        bucketStartMs: FIXED_NOW_MS - 86_400_000,
        label: '12/01',
        uncachedInputTokens: 1_000_000,
        cacheWriteTokens: 2_000_000,
        cacheReadTokens: 10_000_000,
        outputTokens: 500_000,
        reasoningTokens: 0,
        totalTokens: 13_500_000,
        turnCount: 32,
        estimatedCostUsd: 14.2,
        byFamily: [{ familyId: 'claude', totalTokens: 13_500_000, estimatedCostUsd: 14.2 }],
      },
      {
        bucketStartMs: FIXED_NOW_MS,
        label: '12/02',
        uncachedInputTokens: 1_200_000,
        cacheWriteTokens: 2_200_000,
        cacheReadTokens: 12_000_000,
        outputTokens: 600_000,
        reasoningTokens: 0,
        totalTokens: 16_000_000,
        turnCount: 38,
        estimatedCostUsd: 18.6,
        byFamily: [{ familyId: 'codex', totalTokens: 16_000_000, estimatedCostUsd: 18.6 }],
      },
    ],
    byAccount: [
      {
        accountId: 'claude',
        familyId: 'claude',
        displayName: 'Work',
        plan: 'Max 5x',
        isUnattributed: false,
        isActiveAccount: true,
        uncachedInputTokens: 15_000_000,
        cacheWriteTokens: 30_000_000,
        cacheReadTokens: 180_000_000,
        outputTokens: 9_000_000,
        reasoningTokens: 0,
        totalTokens: 234_000_000,
        turnCount: 520,
        cacheHitRate: 0.91,
        avgContextLength: 68_000,
        estimatedCostUsd: 253.8,
        subscriptionMonthlyFeeUsd: 100,
        subscriptionMultiplier: 2.54,
      },
      {
        accountId: 'claude::unattributed',
        familyId: 'claude',
        displayName: 'Unattributed',
        plan: null,
        isUnattributed: true,
        isActiveAccount: false,
        uncachedInputTokens: 1_000_000,
        cacheWriteTokens: 1_400_000,
        cacheReadTokens: 9_500_000,
        outputTokens: 500_000,
        reasoningTokens: 0,
        totalTokens: 12_400_000,
        turnCount: 40,
        cacheHitRate: 0.84,
        avgContextLength: 52_000,
        estimatedCostUsd: 14.1,
        subscriptionMonthlyFeeUsd: null,
        subscriptionMultiplier: null,
      },
      {
        accountId: 'codex',
        familyId: 'codex',
        displayName: 'Main',
        plan: 'Plus',
        isUnattributed: false,
        isActiveAccount: true,
        uncachedInputTokens: 11_000_000,
        cacheWriteTokens: 16_600_000,
        cacheReadTokens: 63_500_000,
        outputTokens: 5_300_000,
        reasoningTokens: 2_000_000,
        totalTokens: 96_400_000,
        turnCount: 280,
        cacheHitRate: 0.86,
        avgContextLength: 58_000,
        estimatedCostUsd: 118.5,
        subscriptionMonthlyFeeUsd: 20,
        subscriptionMultiplier: 5.93,
      },
    ],
    byModel: [
      {
        model: 'claude-sonnet-4-5',
        familyId: 'claude',
        quotaPool: 'Weekly',
        reasoningEffort: 'standard',
        uncachedInputTokens: 16_000_000,
        cacheWriteTokens: 31_400_000,
        cacheReadTokens: 189_500_000,
        outputTokens: 9_500_000,
        reasoningTokens: 0,
        totalTokens: 246_400_000,
        turnCount: 560,
        cacheHitRate: 0.9,
        avgContextLength: 66_000,
        estimatedCostUsd: 267.9,
      },
      {
        model: 'gpt-5.2-codex',
        familyId: 'codex',
        quotaPool: 'Weekly',
        reasoningEffort: 'xhigh',
        uncachedInputTokens: 11_000_000,
        cacheWriteTokens: 16_600_000,
        cacheReadTokens: 63_500_000,
        outputTokens: 5_300_000,
        reasoningTokens: 2_000_000,
        totalTokens: 96_400_000,
        turnCount: 280,
        cacheHitRate: 0.86,
        avgContextLength: 58_000,
        estimatedCostUsd: 118.5,
      },
    ],
    byAccountModel: [
      {
        accountId: 'claude',
        familyId: 'claude',
        model: 'claude-sonnet-4-5',
        isUnattributed: false,
        promptTokens: 225_000_000,
        cacheReadTokens: 180_000_000,
        totalTokens: 234_000_000,
        estimatedCostUsd: 253.8,
      },
      {
        accountId: 'codex',
        familyId: 'codex',
        model: 'gpt-5.2-codex',
        isUnattributed: false,
        promptTokens: 91_100_000,
        cacheReadTokens: 63_500_000,
        totalTokens: 96_400_000,
        estimatedCostUsd: 118.5,
      },
    ],
    availableFilters: {
      families: [],
      accounts: [],
      quotaPools: [],
      models: [],
      reasoningEfforts: [],
    },
  };
}

function makeCapacityResult(): CapacityAnalyticsResult {
  const weekResetIso = new Date(FIXED_NOW_MS + 4 * 86_400_000).toISOString();
  const prevSample = {
    id: 's1',
    providerId: 'claude',
    familyId: 'claude',
    displayName: 'Work',
    quotaId: 'weekly',
    quotaLabel: 'Weekly',
    plan: 'Max 5x',
    cycleResetsAt: new Date(FIXED_NOW_MS - 3 * 86_400_000).toISOString(),
    periodSeconds: 604_800,
    windowStartMs: FIXED_NOW_MS - 10 * 86_400_000,
    windowEndMs: FIXED_NOW_MS - 4 * 86_400_000,
    startPercent: 0,
    endPercent: 72,
    deltaPercent: 72,
    quantizationStepPercent: 1,
    attributedCostUsd: 178.6,
    attributedTokens: 80_000_000,
    unattributedTokensInWindow: 0,
    impliedCap100Usd: 248,
    lowerBoundCap100Usd: 244,
    upperBoundCap100Usd: 252,
    impliedCap100Tokens: 111_000_000,
    lowerBoundCap100Tokens: 109_000_000,
    upperBoundCap100Tokens: 113_000_000,
    confidence: 'high' as const,
    lowConfidenceReasons: [],
  };
  const curSample = {
    ...prevSample,
    id: 's2',
    cycleResetsAt: weekResetIso,
    windowStartMs: FIXED_NOW_MS - 2 * 86_400_000,
    windowEndMs: FIXED_NOW_MS - 3_600_000,
    endPercent: 36,
    deltaPercent: 36,
    attributedCostUsd: 77.0,
    impliedCap100Usd: 214,
    lowerBoundCap100Usd: 204,
    upperBoundCap100Usd: 226,
  };
  const flatPrev = {
    ...prevSample,
    id: 'c1',
    providerId: 'codex',
    familyId: 'codex',
    displayName: 'Main',
    plan: 'Plus',
    impliedCap100Usd: 64.0,
    lowerBoundCap100Usd: 62,
    upperBoundCap100Usd: 66,
    attributedCostUsd: 32.0,
    deltaPercent: 50,
  };
  const flatCur = {
    ...flatPrev,
    id: 'c2',
    cycleResetsAt: weekResetIso,
    windowEndMs: FIXED_NOW_MS - 1_800_000,
    startPercent: 40,
    endPercent: 60,
    deltaPercent: 20,
    impliedCap100Usd: 64.5,
    attributedCostUsd: 12.9,
  };

  return {
    pools: [
      {
        providerId: 'claude',
        familyId: 'claude',
        displayName: 'Work',
        quotaId: 'weekly',
        quotaLabel: 'Weekly',
        plan: 'Max 5x',
        currentUsedPercent: 36,
        currentCycleCostUsd: 77.0,
        currentResetsAt: weekResetIso,
        periodSeconds: 604_800,
        quantizationStepPercent: 1,
        latestEstimate: curSample,
        highConfidenceCount: 2,
        lowConfidenceCount: 0,
        medianHighConfidenceCap100Usd: 231,
        medianHighConfidenceCap100Tokens: 105_000_000,
        trendSeries: [prevSample, curSample],
      },
      {
        providerId: 'codex',
        familyId: 'codex',
        displayName: 'Main',
        quotaId: 'weekly',
        quotaLabel: 'Weekly',
        plan: 'Plus',
        currentUsedPercent: 60,
        currentCycleCostUsd: null,
        currentResetsAt: weekResetIso,
        periodSeconds: 604_800,
        quantizationStepPercent: 1,
        latestEstimate: flatCur,
        highConfidenceCount: 2,
        lowConfidenceCount: 0,
        medianHighConfidenceCap100Usd: 64.25,
        medianHighConfidenceCap100Tokens: 48_000_000,
        trendSeries: [flatPrev, flatCur],
      },
    ],
    samples: [prevSample, curSample, flatPrev, flatCur],
  };
}

const defaultStorageStats: AnalyticsStorageStats = {
  retentionDays: 365,
  earliestBucketStartMs: FIXED_NOW_MS - 30 * 86_400_000,
  latestBucketStartMs: FIXED_NOW_MS,
  totalRollupRows: 920,
  totalQuotaObservations: 320,
  activeTimelineSegments: 4,
};

describe('DesktopDashboardApp five-page UI', () => {
  beforeEach(() => {
    vi.spyOn(Date, 'now').mockReturnValue(FIXED_NOW_MS);
    window.history.replaceState({}, '', '/');
    i18n.setPreference('zhCn');

    const bootstrap = makeBootstrap('zhCn');
    mocks.getBootstrapState.mockReset().mockResolvedValue(bootstrap);
    mocks.refreshUsage.mockReset().mockResolvedValue(bootstrap.usage);
    mocks.refreshProviderUsage.mockReset().mockResolvedValue(bootstrap.usage);
    mocks.claimCodexResetCredit.mockReset().mockResolvedValue('success');
    mocks.saveAppSettings.mockReset().mockImplementation((settings) =>
      Promise.resolve({
        ...bootstrap.settings,
        settings,
      }),
    );
    mocks.getAppSettings.mockReset().mockResolvedValue(bootstrap.settings);
    mocks.getTokenAnalytics.mockReset().mockResolvedValue(makeTokenResult());
    mocks.exportTokenAnalytics.mockReset().mockResolvedValue({
      filename: 'openquota-usage.csv',
      mimeType: 'text/csv',
      content: 'model,tokens\nclaude-sonnet-4-5,246400000\n',
    });
    mocks.getCapacityAnalytics.mockReset().mockResolvedValue(makeCapacityResult());
    mocks.getAnalyticsStorageStats.mockReset().mockResolvedValue(defaultStorageStats);
    mocks.clearAnalyticsData.mockReset().mockResolvedValue({
      ...defaultStorageStats,
      totalRollupRows: 0,
      totalQuotaObservations: 0,
    });
    mocks.getProviderApiKeyState.mockReset().mockImplementation((providerId: string) =>
      Promise.resolve({
        providerId,
        status: 'notSet' as const,
      }),
    );
    mocks.saveProviderApiKey.mockReset().mockImplementation((providerId: string) =>
      Promise.resolve({
        providerId,
        status: 'saved' as const,
        warning: null,
      }),
    );
    mocks.openProviderLink.mockReset().mockResolvedValue(undefined);
    mocks.checkForApplicationUpdates.mockReset().mockResolvedValue({
      available: false,
      currentVersion: '1.0.0',
      version: null,
      body: null,
      installable: true,
      releaseUrl: 'https://github.com/Aice-Chen/OpenQuota/releases/latest',
    });
    mocks.getPricingStatus.mockReset().mockResolvedValue({
      modelCount: 68,
      openrouterModelCount: 52,
      lastUpdatedAt: new Date(FIXED_NOW_MS - 3_600_000).toISOString(),
    });
    mocks.refreshPricing.mockReset().mockResolvedValue({
      modelCount: 70,
      openrouterModelCount: 54,
      lastUpdatedAt: new Date(FIXED_NOW_MS).toISOString(),
    });
    mocks.getLogPath
      .mockReset()
      .mockResolvedValue('C:\\Users\\test\\AppData\\Local\\OpenQuota\\openquota.log');
    mocks.openLogFolder.mockReset().mockResolvedValue(undefined);
    mocks.openNotificationSettings.mockReset().mockResolvedValue(undefined);
    mocks.resetAllSettings
      .mockReset()
      .mockImplementation(() => Promise.resolve(bootstrap.settings));
    mocks.getPanelHeightMode.mockReset().mockResolvedValue('automatic');
    mocks.takePendingDashboardSection.mockReset().mockResolvedValue(null);
    mocks.winClose.mockClear();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it('renders 5 concise sidebar items and routes ?section=services:openrouter and onDashboardNavigate', async () => {
    window.history.replaceState({}, '', '/?view=dashboard&section=services:openrouter');
    render(DesktopDashboardApp);

    const nav = await screen.findByRole('navigation', { name: 'OpenQuota' });
    expect(
      within(nav)
        .getAllByRole('button')
        .map((b) => b.textContent?.trim()),
    ).toEqual(['配额', '用量', '容量', '服务', '设置']);
    expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('服务');
    expect(await screen.findByRole('region', { name: 'OpenRouter API 密钥' })).toBeInTheDocument();

    mocks.emitNavigate('tokens');
    await waitFor(() =>
      expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('用量'),
    );

    mocks.emitNavigate('overview');
    await waitFor(() =>
      expect(screen.getByRole('heading', { level: 1 })).toHaveTextContent('配额'),
    );
  });

  it('renders Quotas Scheme B with unified inner account headers, default accountEmail, click-to-edit remark, and muted/interactive reset credits', async () => {
    const { container } = render(DesktopDashboardApp);

    expect(await screen.findByText('Work')).toBeInTheDocument();
    expect(screen.getByText('Personal')).toBeInTheDocument();
    // Single-account Codex displays its read accountEmail inside a unified inner account header + muted 0 reset voucher
    expect(screen.getByText('chen.work@openai.com')).toBeInTheDocument();
    expect(screen.getByText('Max 5x')).toBeInTheDocument();
    expect(screen.getByText('$18.40 / $50')).toBeInTheDocument();
    expect(screen.queryByText('Opus · Week')).not.toBeInTheDocument();

    // Codex shows muted "限额重置券 0" with ticket outline icon while Claude does NOT show "限额重置券 0"
    const resetButtons = container.querySelectorAll('.dq-kv-btn');
    expect(resetButtons.length).toBe(1);
    expect(resetButtons[0]?.textContent).toContain('0');

    // Expand Work's secondary quota drawer by clicking the account header row (outside the name pill)
    await fireEvent.click(screen.getByText('Max 5x'));
    expect(await screen.findByText('Opus · Week')).toBeInTheDocument();

    // Single-clicking the account name switches it in-place to an auto-sizing input without toggling the drawer
    const emailPill = screen.getByRole('button', { name: 'chen.work@openai.com' });
    expect(emailPill).not.toHaveAttribute('title');
    expect(emailPill).not.toHaveAttribute('data-tooltip');
    await fireEvent.click(emailPill);
    const remarkInput = await screen.findByPlaceholderText('chen.work@openai.com');
    await fireEvent.input(remarkInput, { target: { value: '主力开发' } });
    await fireEvent.keyDown(remarkInput, { key: 'Enter' });
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({
          accountNames: expect.objectContaining({ codex: '主力开发' }),
        }),
        expect.any(Number),
        expect.any(Number),
      ),
    );
    expect(await screen.findByRole('button', { name: '主力开发' })).toBeInTheDocument();

    // Click remaining percentage directly to toggle Left <-> Used
    await fireEvent.click(screen.getByRole('button', { name: '剩余 38%' }));
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({ usageDisplay: 'used' }),
        expect.any(Number),
        expect.any(Number),
      ),
    );
  });

  it('opens opaque ResetCreditsDetail popover and redeems reset voucher with account-scoped providerId', async () => {
    const bootstrap = makeBootstrap('zhCn');
    const expiryIso = new Date(FIXED_NOW_MS + 3 * 86_400_000).toISOString();
    bootstrap.catalog.providers.push({
      id: 'codex@99887766',
      displayName: 'Codex',
      shortName: 'Cx',
      fallbackEnabled: false,
      localUsageSourceNote: null,
      links: [],
      metrics: [],
    });
    bootstrap.settings.settings.providers.push({
      id: 'codex@99887766',
      enabled: true,
      detected: true,
      expanded: false,
      metrics: [],
    });
    bootstrap.usage.providers['codex@99887766'] = {
      source: 'live',
      refreshing: false,
      stale: false,
      error: null,
      errorKind: null,
      lastAttemptAt: null,
      accountEmail: 'team.sec@openai.com',
      activeAccount: false,
      snapshot: {
        providerId: 'codex@99887766',
        plan: 'Pro',
        refreshedAt: new Date(FIXED_NOW_MS - 30_000).toISOString(),
        warnings: [],
        quotas: [
          {
            id: 'weekly',
            label: 'Codex · Week',
            usedPercent: 80,
            resetsAt: expiryIso,
            periodSeconds: 604_800,
            format: 'percent',
            usedValue: null,
            limitValue: null,
            estimated: false,
          },
        ],
        valueMetrics: [
          {
            id: 'rateLimitResets',
            label: 'Rate Limit Resets',
            values: [{ kind: 'count', number: 1, estimated: false }],
            expiriesAt: [expiryIso],
          },
        ],
        statusMetrics: [],
        notices: [],
        usage: {
          today: null,
          yesterday: null,
          last30Days: null,
          daily: [],
          unknownModels: [],
        },
      },
    };
    mocks.getBootstrapState.mockResolvedValue(bootstrap);

    const { container } = render(DesktopDashboardApp);
    await screen.findByText('team.sec@openai.com');

    const secondaryCard = container.querySelector('[data-account-id="codex@99887766"]');
    expect(secondaryCard).not.toBeNull();
    const voucherBtn = secondaryCard!.querySelector<HTMLButtonElement>('.dq-kv-btn');
    expect(voucherBtn).not.toBeNull();
    await fireEvent.click(voucherBtn!);

    const dialog = await screen.findByRole('dialog');
    // ResetCreditsDetail is portaled directly under .desk-win (outside .desk-scroll / .desk-mod-stack) so fixed viewport coordinates are never shifted or clipped
    expect(dialog.closest('.desk-scroll')).toBeNull();
    expect(dialog.closest('.desk-win')).not.toBeNull();

    await fireEvent.click(within(dialog).getByRole('button', { name: /使用/ }));
    await fireEvent.click(await within(dialog).findByRole('button', { name: '使用重置券' }));

    await waitFor(() =>
      expect(mocks.claimCodexResetCredit).toHaveBeenCalledWith(
        expiryIso,
        expect.any(String),
        'codex@99887766',
      ),
    );
    // Reordering sub-quotas via keyboard (Alt+ArrowDown) works even when primary slot is disabled and only secondary slot is enabled
    cleanup();
    const secOnly = makeBootstrap('zhCn');
    secOnly.catalog.providers[1].metrics = [
      {
        id: 'claude@1234abcd.session',
        label: 'Session',
        source: { kind: 'quota', sourceId: 'session', sessionWindow: true },
        pinnable: true,
        defaultEnabled: true,
        defaultSection: 'alwaysVisible',
        defaultPinned: false,
        tray: null,
      },
      {
        id: 'claude@1234abcd.weekly',
        label: 'Weekly',
        source: { kind: 'quota', sourceId: 'weekly', sessionWindow: false },
        pinnable: true,
        defaultEnabled: true,
        defaultSection: 'alwaysVisible',
        defaultPinned: false,
        tray: null,
      },
    ];
    secOnly.settings.settings.providers[0].enabled = false;
    secOnly.settings.settings.providers[1].enabled = true;
    secOnly.settings.settings.providers[1].metrics = [
      { id: 'claude@1234abcd.session', enabled: true, section: 'alwaysVisible', pinned: false },
      { id: 'claude@1234abcd.weekly', enabled: true, section: 'alwaysVisible', pinned: false },
    ];
    mocks.getBootstrapState.mockResolvedValue(secOnly);
    mocks.saveAppSettings.mockClear();

    const secView = render(DesktopDashboardApp);
    await screen.findByText('Personal');
    const firstCell = secView.container.querySelector<HTMLElement>(
      '[data-reorder-id="claude@1234abcd.session"] [data-reorder-handle]',
    );
    expect(firstCell).not.toBeNull();
    await fireEvent.keyDown(firstCell!, { key: 'ArrowRight', altKey: true });
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({
          providers: expect.arrayContaining([
            expect.objectContaining({
              id: 'claude@1234abcd',
              metrics: [
                expect.objectContaining({ id: 'claude@1234abcd.weekly' }),
                expect.objectContaining({ id: 'claude@1234abcd.session' }),
              ],
            }),
          ]),
        }),
        expect.any(Number),
        expect.any(Number),
      ),
    );
  });

  it('renders Usage 4-cell stat strip, topbar range & export controls, pivots, and unattributed hatch bar', async () => {
    render(DesktopDashboardApp);
    await fireEvent.click(await screen.findByRole('button', { name: '用量' }));

    expect(await screen.findByText('$386.40')).toBeInTheDocument();
    expect(screen.getByText('3.2×')).toBeInTheDocument();
    expect(screen.getByText('342.8M')).toBeInTheDocument();
    expect(screen.getByText('88.2%')).toBeInTheDocument();
    expect(screen.getByText('缓存读')).toBeInTheDocument();

    // Unattributed bucket uses diagonal hatch class without verbose prose callout
    expect(screen.getByText('未归因')).toBeInTheDocument();
    expect(document.querySelector('.du-bar i.hatch')).not.toBeNull();

    // Switch pivot to Model
    await fireEvent.click(screen.getByRole('tab', { name: '模型' }));
    expect(await screen.findByText('claude-sonnet-4-5')).toBeInTheDocument();
    expect(screen.getByText('gpt-5.2-codex')).toBeInTheDocument();

    // Switch topbar time range to 7d
    await fireEvent.click(screen.getByRole('button', { name: '7天' }));
    await waitFor(() =>
      expect(mocks.getTokenAnalytics).toHaveBeenCalledWith(
        expect.objectContaining({ preset: '7d' }),
      ),
    );
  });

  it('renders Capacity per-account cards, filters out non-spend Copilot, deduplicates pool labels, and filters via topbar service dropdown', async () => {
    const { container } = render(DesktopDashboardApp);
    await fireEvent.click(await screen.findByRole('button', { name: '容量' }));

    // Left pool list shows downward arrow (-14%), flat horizontal bar (持平), and Evaluating (评估中) for unrecorded live pools
    expect(await screen.findAllByText('14%')).not.toHaveLength(0);
    expect(screen.getAllByText('持平').length).toBeGreaterThan(0);
    expect(screen.getAllByText('评估中').length).toBeGreaterThan(0);

    // Non-spend Copilot is excluded from Capacity even when enabled in Quotas
    expect(container.querySelector('[data-capacity-family="copilot"]')).toBeNull();
    // Separate account cards exist for claude, claude@1234abcd, and codex
    expect(container.querySelector('[data-capacity-account="claude"]')).not.toBeNull();
    expect(container.querySelector('[data-capacity-account="claude@1234abcd"]')).not.toBeNull();
    const codexCard = container.querySelector<HTMLElement>('[data-capacity-account="codex"]');
    expect(codexCard).not.toBeNull();
    expect(codexCard).toHaveTextContent('chen.work@openai.com');

    // Right permanent detail panel shows idiomatic 4-char Chinese labels and zero SVG gradients
    expect(screen.getByText('当前容量')).toBeInTheDocument();
    expect(screen.getByText('本轮已用')).toBeInTheDocument();
    expect(screen.getByText('历史均值')).toBeInTheDocument();
    expect(screen.getByText('$204–$226')).toBeInTheDocument();
    expect(screen.getAllByText('$77.0').length).toBeGreaterThan(0);
    expect(screen.getByText('$100/月')).toBeInTheDocument();
    expect(screen.getByText('历史记录')).toBeInTheDocument();
    expect(container.querySelector('linearGradient')).toBeNull();

    // Selecting mid-cycle partial pool inside Codex account card shows ≈ $18.71 capacity estimate and 40→60% in history
    await fireEvent.click(within(codexCard!).getByRole('option', { name: /Week/ }));
    expect(await screen.findByText('≈ $18.71')).toBeInTheDocument();
    expect(screen.getByText('40→60%')).toBeInTheDocument();

    // Position A Topbar dropdown filters Capacity to Codex only and excludes Claude cards
    const ddTrigger = container.querySelector<HTMLButtonElement>('.desk-cap-trig');
    expect(ddTrigger).not.toBeNull();
    expect(ddTrigger).toHaveTextContent('全部服务');
    await fireEvent.click(ddTrigger!);
    const ddMenu = await screen.findByRole('listbox', { name: '全部服务' });
    await fireEvent.click(within(ddMenu).getByRole('option', { name: /Codex/ }));
    expect(container.querySelector('[data-capacity-family="claude"]')).toBeNull();
    expect(container.querySelector('[data-capacity-family="codex"]')).not.toBeNull();
  });

  it('isolates API key drafts across services, suppresses hidden static quotas on dynamicQuotas providers, and escapes tooltip text', async () => {
    const bootstrap = makeBootstrap('zhCn');
    bootstrap.settings.settings.providerNames = { claude: '<style>body{display:none}</style>' };
    bootstrap.settings.settings.providers[0].metrics[0].enabled = false; // hide claude.session
    mocks.getBootstrapState.mockResolvedValue(bootstrap);

    const { container } = render(DesktopDashboardApp);

    // Hidden static quota claude.session ("5h") must not reappear as dyn:session even though claude.dynamicQuotas is true
    expect(await screen.findByText('Work')).toBeInTheDocument();
    expect(screen.queryByText('5h')).not.toBeInTheDocument();
    expect(screen.getAllByText('Week').length).toBeGreaterThan(0);

    // Usage chart tooltip renders custom provider name as plain text without injecting a <style> tag
    await fireEvent.click(screen.getByRole('button', { name: '用量' }));
    await screen.findByText('$386.40');
    const cols = container.querySelectorAll('.du-col');
    expect(cols.length).toBe(2);
    await fireEvent.mouseEnter(cols[0]);
    const tip = container.querySelector('.desk-tip');
    expect(tip).not.toBeNull();
    expect(tip?.querySelector('style')).toBeNull();
    expect(tip?.textContent).toContain('<style>body{display:none}</style>');
    expect(tip?.textContent).toContain('$14.20');
    expect(tip?.textContent).not.toContain('Codex');

    // Switching API-key providers in Services resets unsaved secret draft and queries the newly selected provider
    await fireEvent.click(screen.getByRole('button', { name: '服务' }));
    await fireEvent.click(await screen.findByText('OpenRouter'));
    const orRegion = await screen.findByRole('region', { name: 'OpenRouter API 密钥' });
    await fireEvent.click(within(orRegion).getByRole('button', { name: '添加' }));
    const orInput = await within(orRegion).findByPlaceholderText('粘贴 API 密钥');
    await fireEvent.input(orInput, { target: { value: 'sk-or-secret-111' } });

    await fireEvent.click(screen.getByText('Z.ai'));
    const zaiRegion = await screen.findByRole('region', { name: 'Z.ai API 密钥' });
    expect(mocks.getProviderApiKeyState).toHaveBeenCalledWith('zai');
    await fireEvent.click(within(zaiRegion).getByRole('button', { name: '添加' }));
    const zaiInput = await within(zaiRegion).findByPlaceholderText('粘贴 API 密钥');
    expect(zaiInput).toHaveValue('');
  });

  it('configures metric visibility & monthly subscription fee in Services and renders SA two-column Settings aligned with Tray', async () => {
    const { container } = render(DesktopDashboardApp);

    // Services tab
    await fireEvent.click(await screen.findByRole('button', { name: '服务' }));
    expect(await screen.findByText('配额项')).toBeInTheDocument();
    expect(screen.getByText('订阅')).toBeInTheDocument();

    const feeInput = screen.getByRole('spinbutton', { name: /Claude Work 月费/ });
    expect(feeInput).toHaveValue(100);
    await fireEvent.change(feeInput, { target: { value: '200' } });
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({
          subscriptionMonthlyCents: expect.objectContaining({ claude: 20000 }),
        }),
        expect.any(Number),
        expect.any(Number),
      ),
    );

    // Settings tab (SA two-column layout with 5 category tabs and zero explanatory <small> prose)
    await fireEvent.click(screen.getByRole('button', { name: '设置' }));
    const settingsTablist = await screen.findByRole('tablist', { name: '设置' });
    expect(
      within(settingsTablist)
        .getAllByRole('tab')
        .map((tEl) => tEl.textContent?.trim()),
    ).toEqual(['常规', '外观', '额度与通知', '数据与高级', '更新']);
    expect(container.querySelector('.dset-detail small')).toBeNull();
    expect(screen.getByText('全局快捷键')).toBeInTheDocument();

    // Readings & Notifications category: 3 independent notification switches
    await fireEvent.click(within(settingsTablist).getByRole('tab', { name: '额度与通知' }));
    expect(await screen.findByText('始终显示消耗预测')).toBeInTheDocument();
    const almostSwitch = screen.getByRole('button', { name: '额度即将耗尽' });
    await fireEvent.click(almostSwitch);
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({
          notifications: expect.objectContaining({
            almostOut: !settingsState.settings.notifications.almostOut,
            cuttingItClose: settingsState.settings.notifications.cuttingItClose,
            willRunOut: settingsState.settings.notifications.willRunOut,
          }),
        }),
        expect.any(Number),
        expect.any(Number),
      ),
    );

    // Data & Advanced category: retention SelectMenu, cleanup, pricing refresh, and reset all settings
    await fireEvent.click(within(settingsTablist).getByRole('tab', { name: '数据与高级' }));
    expect(await screen.findByText('保留时长')).toBeInTheDocument();
    expect(await screen.findByText('1,240')).toBeInTheDocument();
    expect(await screen.findByText('已缓存 68 个模型')).toBeInTheDocument();

    const retentionCombo = screen.getByRole('combobox', { name: '保留时长' });
    await fireEvent.click(retentionCombo);
    const retentionListbox = await screen.findByRole('listbox', { name: '保留时长' });
    await fireEvent.click(within(retentionListbox).getByRole('option', { name: '90天' }));
    await waitFor(() =>
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({ analyticsRetentionDays: 90 }),
        expect.any(Number),
        expect.any(Number),
      ),
    );

    await fireEvent.click(screen.getByRole('button', { name: '清空' }));
    const dialog = await screen.findByRole('alertdialog');
    await fireEvent.click(within(dialog).getByRole('button', { name: '确认清理' }));
    await waitFor(() => expect(mocks.clearAnalyticsData).toHaveBeenCalledTimes(1));

    // Updates category
    await fireEvent.click(within(settingsTablist).getByRole('tab', { name: '更新' }));
    expect(await screen.findByText('1.0.0')).toBeInTheDocument();
    expect(screen.getByText('自动检查更新')).toBeInTheDocument();
  });

  it('renders continuous zero-filled UA trendSeries with zero/future baseline ticks and aligned table column header', async () => {
    const tokenRes = makeTokenResult();
    tokenRes.trendSeries = [
      {
        bucketStartMs: FIXED_NOW_MS - 3_600_000,
        label: '11:00–12:00',
        shortLabel: '11:00',
        isFuture: false,
        uncachedInputTokens: 0,
        cacheWriteTokens: 0,
        cacheReadTokens: 0,
        outputTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        turnCount: 0,
        estimatedCostUsd: 0,
        byFamily: [],
      },
      {
        bucketStartMs: FIXED_NOW_MS,
        label: '12:00–13:00',
        shortLabel: '12:00',
        isFuture: false,
        uncachedInputTokens: 1000,
        cacheWriteTokens: 0,
        cacheReadTokens: 9000,
        outputTokens: 500,
        reasoningTokens: 0,
        totalTokens: 10500,
        turnCount: 1,
        estimatedCostUsd: 8.5,
        byFamily: [{ familyId: 'claude', totalTokens: 10500, estimatedCostUsd: 8.5 }],
      },
      {
        bucketStartMs: FIXED_NOW_MS + 3_600_000,
        label: '13:00–14:00',
        shortLabel: '13:00',
        isFuture: true,
        uncachedInputTokens: 0,
        cacheWriteTokens: 0,
        cacheReadTokens: 0,
        outputTokens: 0,
        reasoningTokens: 0,
        totalTokens: 0,
        turnCount: 0,
        estimatedCostUsd: 0,
        byFamily: [],
      },
    ];
    mocks.getTokenAnalytics.mockResolvedValue(tokenRes);

    const { container } = render(DesktopDashboardApp);
    await fireEvent.click(await screen.findByRole('button', { name: '用量' }));
    await screen.findByText('$386.40');

    expect(screen.getByText('Token 构成')).toBeInTheDocument();
    expect(container.querySelector('.du-head span')?.textContent).toBe('服务');
    expect(container.querySelectorAll('.du-col').length).toBe(3);
    expect(container.querySelectorAll('.du-zero-tick').length).toBe(1);
    expect(container.querySelectorAll('.du-future-tick').length).toBe(1);
  });
});
