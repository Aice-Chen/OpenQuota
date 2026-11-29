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
    saveAppSettings: vi.fn(),
    getAppSettings: vi.fn(),
    getTokenAnalytics: vi.fn(),
    exportTokenAnalytics: vi.fn(),
    getCapacityAnalytics: vi.fn(),
    getAnalyticsStorageStats: vi.fn(),
    clearAnalyticsData: vi.fn(),
    getProviderApiKeyState: vi.fn(),
    getPricingStatus: vi.fn(),
    takePendingDashboardSection: vi.fn(() => Promise.resolve(null as DashboardSection | null)),
    onUsageState: vi.fn(() => Promise.resolve(() => {})),
    onSettingsState: vi.fn(() => Promise.resolve(() => {})),
    onCatalogState: vi.fn(() => Promise.resolve(() => {})),
    onUpdateProgress: vi.fn(() => Promise.resolve(() => {})),
    onPanelHeightModeChanged: vi.fn(() => Promise.resolve(() => {})),
    onDashboardNavigate: vi.fn((handler: (section: DashboardSection | string) => void) => {
      dashboardNavigateHandler = handler;
      return Promise.resolve(() => {
        if (dashboardNavigateHandler === handler) dashboardNavigateHandler = null;
      });
    }),
    emitNavigate(section: DashboardSection | string) {
      dashboardNavigateHandler?.(section);
    },
  };
});

vi.mock('../backend', async () => {
  const actual = await vi.importActual<typeof import('../backend')>('../backend');
  return {
    ...actual,
    getBootstrapState: mocks.getBootstrapState,
    refreshUsage: mocks.refreshUsage,
    refreshProviderUsage: mocks.refreshProviderUsage,
    saveAppSettings: mocks.saveAppSettings,
    getAppSettings: mocks.getAppSettings,
    getTokenAnalytics: mocks.getTokenAnalytics,
    exportTokenAnalytics: mocks.exportTokenAnalytics,
    getCapacityAnalytics: mocks.getCapacityAnalytics,
    getAnalyticsStorageStats: mocks.getAnalyticsStorageStats,
    clearAnalyticsData: mocks.clearAnalyticsData,
    getProviderApiKeyState: mocks.getProviderApiKeyState,
    getPricingStatus: mocks.getPricingStatus,
    takePendingDashboardSection: mocks.takePendingDashboardSection,
    onUsageState: mocks.onUsageState,
    onSettingsState: mocks.onSettingsState,
    onCatalogState: mocks.onCatalogState,
    onUpdateProgress: mocks.onUpdateProgress,
    onPanelHeightModeChanged: mocks.onPanelHeightModeChanged,
    onDashboardNavigate: mocks.onDashboardNavigate,
  };
});

const FIXED_NOW_MS = Date.UTC(2026, 6, 15, 12, 0, 0);

function makeCatalog(): ProviderCatalog {
  return {
    multiAccountProviderIds: ['claude'],
    apiKeyProviderIds: ['openrouter'],
    removableProviderIds: ['claude@1234abcd'],
    providers: [
      {
        id: 'claude',
        displayName: 'Claude',
        shortName: 'Cl',
        fallbackEnabled: false,
        localUsageSourceNote: 'From your Claude usage history (estimated)',
        links: [],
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
        localUsageSourceNote: null,
        links: [],
        metrics: [
          {
            id: 'codex.weekly',
            label: 'Weekly',
            source: { kind: 'quota', sourceId: 'weekly', sessionWindow: false },
            pinnable: true,
            defaultEnabled: true,
            defaultSection: 'alwaysVisible',
            defaultPinned: true,
            tray: { shortLabel: 'W', suffix: null },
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
    ],
  };
}

function makeBootstrap(language: 'zhCn' | 'en' = 'zhCn'): BootstrapState {
  // 5h window (18000s): resets in 2h (7200s remaining -> 10800s = 3h elapsed).
  // Used 81.818% -> burn rate = 27.27%/h -> runs out at 3.6667h elapsed = 3h40m -> 1h20m early before 5h reset!
  const claudeResetIso = new Date(FIXED_NOW_MS + 2 * 3_600_000).toISOString();
  // 5h window (18000s): resets in 2.5h (9000s remaining -> 2.5h elapsed), used 31% -> projected 62% used -> 38% remaining at reset!
  const backupResetIso = new Date(FIXED_NOW_MS + 2.5 * 3_600_000).toISOString();
  // 7d window (604800s): resets in 5d (2d elapsed), used 24% -> 12%/day, projected 84% used -> 16% remaining at reset.
  const codexResetIso = new Date(FIXED_NOW_MS + 5 * 86_400_000).toISOString();

  const usage: UsageViewState = {
    lastFullRefreshAt: new Date(FIXED_NOW_MS - 120_000).toISOString(),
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
              usedPercent: 81.82,
              resetsAt: claudeResetIso,
              periodSeconds: 18_000,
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
            today: {
              tokens: 1_500_000,
              estimatedCostUsd: 12.5,
              costEstimated: true,
              estimateComplete: true,
            },
            yesterday: null,
            last30Days: {
              tokens: 24_000_000,
              estimatedCostUsd: 180.0,
              costEstimated: true,
              estimateComplete: true,
            },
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
        accountLabel: 'Backup',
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
              usedPercent: 31,
              resetsAt: backupResetIso,
              periodSeconds: 18_000,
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
        activeAccount: true,
        snapshot: {
          providerId: 'codex',
          plan: 'Plus',
          refreshedAt: new Date(FIXED_NOW_MS - 60_000).toISOString(),
          warnings: [],
          quotas: [
            {
              id: 'weekly',
              label: 'Weekly',
              usedPercent: 24,
              resetsAt: codexResetIso,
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
            today: {
              tokens: 500_000,
              estimatedCostUsd: 2.32,
              costEstimated: true,
              estimateComplete: true,
            },
            yesterday: null,
            last30Days: {
              tokens: 6_000_000,
              estimatedCostUsd: 28.5,
              costEstimated: true,
              estimateComplete: true,
            },
            daily: [],
            unknownModels: [],
          },
        },
      },
    },
  };

  const customSettings: SettingsViewState = {
    ...settingsState,
    settingsRevision: 1,
    accountRevision: 1,
    settings: {
      ...settingsState.settings,
      language,
      analyticsRetentionDays: 365,
      subscriptionMonthlyCents: { claude: 2000 },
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
          metrics: [{ id: 'codex.weekly', enabled: true, section: 'alwaysVisible', pinned: true }],
        },
        {
          id: 'openrouter',
          enabled: false,
          detected: false,
          expanded: false,
          metrics: [],
        },
      ],
    },
  };

  return {
    catalog: makeCatalog(),
    usage,
    settings: customSettings,
  };
}

function makeTokenAnalyticsFixture(): TokenAnalyticsResult {
  return {
    summary: {
      windowStartMs: FIXED_NOW_MS - 30 * 86_400_000,
      windowEndMs: FIXED_NOW_MS,
      uncachedInputTokens: 400_000,
      cacheWriteTokens: 700_000,
      cacheReadTokens: 2_900_000,
      outputTokens: 250_000,
      reasoningTokens: 80_000,
      promptTokens: 4_000_000,
      totalTokens: 4_250_000,
      turnCount: 100,
      cacheHitRate: 0.725,
      avgContextLength: 40_000,
      estimatedCostUsd: 128.4,
      subscriptionMonthlyFeeUsd: 20,
      subscriptionMultiplier: 6.42,
      attributedTokens: 3_800_000,
      unattributedTokens: 450_000,
      hasUnattributedUsage: true,
    },
    hourlySeries: [
      {
        bucketStartMs: FIXED_NOW_MS - 3_600_000,
        label: '11:00',
        uncachedInputTokens: 50_000,
        cacheWriteTokens: 80_000,
        cacheReadTokens: 300_000,
        outputTokens: 30_000,
        reasoningTokens: 10_000,
        totalTokens: 460_000,
        turnCount: 12,
        estimatedCostUsd: 14.2,
      },
    ],
    dailySeries: [
      {
        bucketStartMs: FIXED_NOW_MS - 86_400_000,
        label: '2026-07-14',
        uncachedInputTokens: 200_000,
        cacheWriteTokens: 350_000,
        cacheReadTokens: 1_450_000,
        outputTokens: 125_000,
        reasoningTokens: 40_000,
        totalTokens: 2_125_000,
        turnCount: 50,
        estimatedCostUsd: 64.2,
      },
      {
        bucketStartMs: FIXED_NOW_MS,
        label: '2026-07-15',
        uncachedInputTokens: 200_000,
        cacheWriteTokens: 350_000,
        cacheReadTokens: 1_450_000,
        outputTokens: 125_000,
        reasoningTokens: 40_000,
        totalTokens: 2_125_000,
        turnCount: 50,
        estimatedCostUsd: 64.2,
      },
    ],
    byAccount: [
      {
        accountId: 'claude',
        familyId: 'claude',
        displayName: 'Claude · Work',
        plan: 'Max 5x',
        isUnattributed: false,
        isActiveAccount: true,
        uncachedInputTokens: 350_000,
        cacheWriteTokens: 600_000,
        cacheReadTokens: 2_600_000,
        outputTokens: 250_000,
        reasoningTokens: 80_000,
        totalTokens: 3_800_000,
        turnCount: 88,
        cacheHitRate: 0.732,
        avgContextLength: 40_340,
        estimatedCostUsd: 112.0,
        subscriptionMonthlyFeeUsd: 20,
        subscriptionMultiplier: 5.6,
      },
      {
        accountId: 'claude::unattributed',
        familyId: 'claude',
        displayName: '未归因（家族汇总）',
        plan: null,
        isUnattributed: true,
        isActiveAccount: false,
        uncachedInputTokens: 50_000,
        cacheWriteTokens: 100_000,
        cacheReadTokens: 300_000,
        outputTokens: 0,
        reasoningTokens: 0,
        totalTokens: 450_000,
        turnCount: 12,
        cacheHitRate: 0.667,
        avgContextLength: 37_500,
        estimatedCostUsd: 16.4,
        subscriptionMonthlyFeeUsd: null,
        subscriptionMultiplier: null,
      },
    ],
    byModel: [
      {
        model: 'claude-opus-4-6',
        familyId: 'claude',
        quotaPool: 'session_weekly',
        reasoningEffort: 'xhigh',
        uncachedInputTokens: 400_000,
        cacheWriteTokens: 700_000,
        cacheReadTokens: 2_900_000,
        outputTokens: 250_000,
        reasoningTokens: 80_000,
        totalTokens: 4_250_000,
        turnCount: 100,
        cacheHitRate: 0.725,
        avgContextLength: 40_000,
        estimatedCostUsd: 128.4,
      },
    ],
    availableFilters: {
      families: [
        { id: 'claude', label: 'Claude' },
        { id: 'codex', label: 'Codex' },
      ],
      accounts: [
        { id: 'claude', label: 'Claude · Work', familyId: 'claude', isUnattributed: false },
        {
          id: 'claude::unattributed',
          label: '未归因（家族汇总）',
          familyId: 'claude',
          isUnattributed: true,
        },
      ],
      quotaPools: [
        { id: 'session_weekly', label: 'Session & Weekly' },
        { id: 'codex_main', label: 'Codex Main' },
      ],
      models: ['claude-opus-4-6', 'gpt-5-codex'],
      reasoningEfforts: ['xhigh', 'high', 'standard'],
    },
  };
}

function makeCapacityAnalyticsFixture(): CapacityAnalyticsResult {
  const highSample1 = {
    id: 'seg-high-1',
    providerId: 'claude',
    familyId: 'claude',
    displayName: 'Claude · Work',
    quotaId: 'session',
    quotaLabel: 'Session',
    plan: 'Max 5x',
    cycleResetsAt: '2026-07-14T15:00:00Z',
    periodSeconds: 18_000,
    windowStartMs: FIXED_NOW_MS - 30 * 3_600_000,
    windowEndMs: FIXED_NOW_MS - 26 * 3_600_000,
    startPercent: 10,
    endPercent: 60,
    deltaPercent: 50,
    quantizationStepPercent: 1,
    attributedCostUsd: 42.5,
    attributedTokens: 1_800_000,
    unattributedTokensInWindow: 0,
    impliedCap100Usd: 85.0,
    lowerBoundCap100Usd: 83.33,
    upperBoundCap100Usd: 86.73,
    impliedCap100Tokens: 3_600_000,
    lowerBoundCap100Tokens: 3_529_411,
    upperBoundCap100Tokens: 3_673_469,
    confidence: 'high' as const,
    lowConfidenceReasons: [],
  };

  const highSample2 = {
    ...highSample1,
    id: 'seg-high-2',
    windowStartMs: FIXED_NOW_MS - 6 * 3_600_000,
    windowEndMs: FIXED_NOW_MS - 2 * 3_600_000,
    startPercent: 15,
    endPercent: 55,
    deltaPercent: 40,
    attributedCostUsd: 36.0,
    attributedTokens: 1_520_000,
    impliedCap100Usd: 90.0,
    lowerBoundCap100Usd: 87.8,
    upperBoundCap100Usd: 92.31,
    impliedCap100Tokens: 3_800_000,
    lowerBoundCap100Tokens: 3_707_317,
    upperBoundCap100Tokens: 3_897_435,
  };

  const lowSample = {
    id: 'seg-low-1',
    providerId: 'claude@1234abcd',
    familyId: 'claude',
    displayName: 'Claude · Backup',
    quotaId: 'session',
    quotaLabel: 'Session',
    plan: 'Pro',
    cycleResetsAt: '2026-07-15T14:00:00Z',
    periodSeconds: 18_000,
    windowStartMs: FIXED_NOW_MS - 3 * 3_600_000,
    windowEndMs: FIXED_NOW_MS - 1 * 3_600_000,
    startPercent: 0,
    endPercent: 12,
    deltaPercent: 12,
    quantizationStepPercent: 20,
    attributedCostUsd: 2.4,
    attributedTokens: 120_000,
    unattributedTokensInWindow: 15_000,
    impliedCap100Usd: 20.0,
    lowerBoundCap100Usd: 7.5,
    upperBoundCap100Usd: null,
    impliedCap100Tokens: 1_000_000,
    lowerBoundCap100Tokens: 375_000,
    upperBoundCap100Tokens: null,
    confidence: 'low' as const,
    lowConfidenceReasons: ['delta_under_20pct', 'single_quantization_step', 'unattributed_gap'],
  };

  return {
    pools: [
      {
        providerId: 'claude',
        familyId: 'claude',
        displayName: 'Claude · Work',
        quotaId: 'session',
        quotaLabel: 'Session',
        plan: 'Max 5x',
        currentUsedPercent: 82,
        currentResetsAt: '2026-07-15T14:00:00Z',
        periodSeconds: 18_000,
        quantizationStepPercent: 1,
        latestEstimate: highSample2,
        highConfidenceCount: 2,
        lowConfidenceCount: 0,
        medianHighConfidenceCap100Usd: 87.5,
        medianHighConfidenceCap100Tokens: 3_700_000,
        trendSeries: [highSample1, highSample2],
      },
      {
        providerId: 'claude@1234abcd',
        familyId: 'claude',
        displayName: 'Claude · Backup',
        quotaId: 'session',
        quotaLabel: 'Session',
        plan: 'Pro',
        currentUsedPercent: 31,
        currentResetsAt: '2026-07-15T14:30:00Z',
        periodSeconds: 18_000,
        quantizationStepPercent: 20,
        latestEstimate: lowSample,
        highConfidenceCount: 0,
        lowConfidenceCount: 1,
        medianHighConfidenceCap100Usd: null,
        medianHighConfidenceCap100Tokens: null,
        trendSeries: [],
      },
    ],
    samples: [highSample2, highSample1, lowSample],
  };
}

describe('DesktopDashboardApp widescreen dashboard', () => {
  beforeEach(() => {
    vi.spyOn(Date, 'now').mockReturnValue(FIXED_NOW_MS);
    window.history.replaceState({}, '', '?view=dashboard');
    i18n.setPreference('zhCn');

    const bootstrap = makeBootstrap('zhCn');
    mocks.getBootstrapState.mockReset().mockResolvedValue(bootstrap);
    mocks.refreshUsage.mockReset().mockResolvedValue(bootstrap.usage);
    mocks.refreshProviderUsage.mockReset().mockResolvedValue(bootstrap.usage);
    mocks.saveAppSettings
      .mockReset()
      .mockImplementation(
        async (
          nextSettings,
          expectedSettingsRevision: number,
          expectedAccountRevision: number,
        ) => ({
          ...bootstrap.settings,
          settings: nextSettings,
          settingsRevision: expectedSettingsRevision + 1,
          accountRevision: expectedAccountRevision,
        }),
      );
    mocks.getAppSettings.mockReset().mockResolvedValue(bootstrap.settings);
    mocks.getTokenAnalytics.mockReset().mockResolvedValue(makeTokenAnalyticsFixture());
    mocks.exportTokenAnalytics.mockReset().mockImplementation(async (_query, format) => ({
      filename: `openquota-tokens.${format}`,
      mimeType: format === 'csv' ? 'text/csv' : 'application/json',
      content: format === 'csv' ? 'section,total_tokens\nsummary,4250000' : '{"ok":true}',
    }));
    mocks.getCapacityAnalytics.mockReset().mockResolvedValue(makeCapacityAnalyticsFixture());
    mocks.getAnalyticsStorageStats.mockReset().mockResolvedValue({
      retentionDays: 365,
      earliestBucketStartMs: FIXED_NOW_MS - 20 * 86_400_000,
      latestBucketStartMs: FIXED_NOW_MS,
      totalRollupRows: 1_240,
      totalQuotaObservations: 318,
      activeTimelineSegments: 9,
    } satisfies AnalyticsStorageStats);
    mocks.clearAnalyticsData.mockReset().mockResolvedValue({
      retentionDays: 365,
      earliestBucketStartMs: null,
      latestBucketStartMs: null,
      totalRollupRows: 0,
      totalQuotaObservations: 0,
      activeTimelineSegments: 1,
    } satisfies AnalyticsStorageStats);
    mocks.getProviderApiKeyState
      .mockReset()
      .mockResolvedValue({ providerId: 'openrouter', status: 'notSet' });
    mocks.getPricingStatus
      .mockReset()
      .mockResolvedValue({ modelCount: 142, openrouterModelCount: 98, lastUpdatedAt: null });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    document.documentElement.classList.remove('dashboard-window-root');
    i18n.setPreference('system');
  });

  it('switches across all 4 left navigation modules and handles ?section=customize and onDashboardNavigate', async () => {
    window.history.replaceState({}, '', '?view=dashboard&section=customize');
    render(DesktopDashboardApp);

    expect(document.documentElement.classList.contains('dashboard-window-root')).toBe(true);

    // Initial ?section=customize selects Settings module + Customize sub-tab
    await waitFor(() => {
      expect(screen.getByTestId('customize-master-detail')).toBeInTheDocument();
    });
    expect(screen.getByRole('tab', { name: '卡片与指标自定义' })).toHaveAttribute(
      'aria-selected',
      'true',
    );

    const nav = screen.getByRole('navigation', { name: '主界面导航' });

    await fireEvent.click(within(nav).getByRole('button', { name: '概览总盘' }));
    expect(await screen.findByTestId('overview-account-matrix')).toBeInTheDocument();

    await fireEvent.click(within(nav).getByRole('button', { name: 'Token 与成本明细' }));
    expect(await screen.findByTestId('token-filter-bar')).toBeInTheDocument();

    await fireEvent.click(within(nav).getByRole('button', { name: '订阅容量监测' }));
    expect(await screen.findByTestId('capacity-filter-bar')).toBeInTheDocument();

    // Backend event navigation to customize and overview
    mocks.emitNavigate('customize');
    await waitFor(() => {
      expect(screen.getByTestId('customize-master-detail')).toBeInTheDocument();
    });

    mocks.emitNavigate('overview');
    await waitFor(() => {
      expect(screen.getByTestId('overview-account-matrix')).toBeInTheDocument();
    });
  });

  it('renders Overview multi-account matrix, active badges, KPI spend without family double-counting, and burn-rate projections', async () => {
    render(DesktopDashboardApp);

    const kpiGrid = await screen.findByTestId('overview-kpi-grid');
    // Today spend = Claude ($12.50) + Codex ($2.32) = $14.82 (not double-counted across Claude accounts)
    expect(within(kpiGrid).getByText('$14.82')).toBeInTheDocument();
    // 30d spend = Claude ($180.00) + Codex ($28.50) = $208.50
    expect(within(kpiGrid).getByText('$208.50')).toBeInTheDocument();

    const matrix = screen.getByTestId('overview-account-matrix');
    expect(within(matrix).getByText('Claude · Work')).toBeInTheDocument();
    expect(within(matrix).getByText('Claude · Backup')).toBeInTheDocument();
    expect(within(matrix).getByText('Codex')).toBeInTheDocument();
    expect(within(matrix).getAllByText('当前活跃')).toHaveLength(2);

    // Burn-rate & exhaustion projection checks:
    // Claude · Work (81.82% used in 3h of 5h -> ~27.3%/h, runs out 1h 20m early)
    expect(within(matrix).getByText('27.3%/h')).toBeInTheDocument();
    expect(within(matrix).getByText('按当前速率预计提前 1h 20m 耗尽')).toBeInTheDocument();

    // Claude · Backup (31% used in 2.5h of 5h -> 12.4%/h, 38% remaining at reset)
    expect(within(matrix).getByText('12.4%/h')).toBeInTheDocument();
    expect(within(matrix).getByText('预计重置时剩余 38%')).toBeInTheDocument();

    // Codex Weekly (24% used in 2d of 7d -> 12%/天, 16% remaining at reset)
    expect(within(matrix).getByText('12%/天')).toBeInTheDocument();
    expect(within(matrix).getByText('预计重置时剩余 16%')).toBeInTheDocument();

    // Per-account refresh & global refresh
    await fireEvent.click(screen.getByRole('button', { name: '刷新 Claude · Work' }));
    expect(mocks.refreshProviderUsage).toHaveBeenCalledWith('claude');

    await fireEvent.click(screen.getByRole('button', { name: '刷新全部服务用量' }));
    expect(mocks.refreshUsage).toHaveBeenCalledTimes(1);
  });

  it('supports Token Analytics multi-dimensional filters, 4-part breakdown, efficiency metrics, multiplier, and CSV/JSON export', async () => {
    const createObjectUrlSpy = vi
      .spyOn(URL, 'createObjectURL')
      .mockReturnValue('blob:openquota-export');
    const revokeObjectUrlSpy = vi.spyOn(URL, 'revokeObjectURL').mockImplementation(() => undefined);

    render(DesktopDashboardApp);
    const nav = await screen.findByRole('navigation', { name: '主界面导航' });
    await fireEvent.click(within(nav).getByRole('button', { name: 'Token 与成本明细' }));

    await waitFor(() => {
      expect(mocks.getTokenAnalytics).toHaveBeenCalledWith(
        expect.objectContaining({ preset: '30d', includeUnattributed: true }),
      );
    });

    // 4-part token breakdown + reasoning sub-note
    const compCard = await screen.findByTestId('token-composition-card');
    expect(within(compCard).getByText('400K')).toBeInTheDocument();
    expect(within(compCard).getByText('700K')).toBeInTheDocument();
    expect(within(compCard).getByText('2.9M')).toBeInTheDocument();
    expect(within(compCard).getByText('250K')).toBeInTheDocument();
    expect(within(compCard).getByText('含推理思考 80K')).toBeInTheDocument();

    // Cache hit rate & avg context length
    const effCard = screen.getByTestId('token-efficiency-card');
    expect(within(effCard).getByText('72.5%')).toBeInTheDocument();
    expect(within(effCard).getByText('40K')).toBeInTheDocument();
    expect(within(effCard).getByText('共 100 轮请求')).toBeInTheDocument();

    // API cost & subscription multiplier
    const costCard = screen.getByTestId('token-cost-card');
    expect(within(costCard).getByText('$128.40')).toBeInTheDocument();
    expect(within(costCard).getByText('6.42× 月费等值')).toBeInTheDocument();

    // Unattributed shared-log callout
    expect(screen.getByTestId('unattributed-callout')).toBeInTheDocument();

    // Apply time preset & multi-dimensional filters
    await fireEvent.click(screen.getByRole('button', { name: '当前 5h 窗口' }));
    await waitFor(() => {
      expect(mocks.getTokenAnalytics).toHaveBeenLastCalledWith(
        expect.objectContaining({ preset: 'current5h' }),
      );
    });

    await fireEvent.change(screen.getByLabelText('Agent 家族'), { target: { value: 'claude' } });
    await fireEvent.change(screen.getByLabelText('模型'), {
      target: { value: 'claude-opus-4-6' },
    });
    await fireEvent.change(screen.getByLabelText('推理档位'), { target: { value: 'xhigh' } });

    await waitFor(() => {
      expect(mocks.getTokenAnalytics).toHaveBeenLastCalledWith(
        expect.objectContaining({
          preset: 'current5h',
          families: ['claude'],
          models: ['claude-opus-4-6'],
          reasoningEfforts: ['xhigh'],
        }),
      );
    });

    // Export CSV & JSON
    await fireEvent.click(screen.getByRole('button', { name: '导出 CSV' }));
    await waitFor(() => {
      expect(mocks.exportTokenAnalytics).toHaveBeenCalledWith(
        expect.objectContaining({ preset: 'current5h', families: ['claude'] }),
        'csv',
      );
    });
    expect(createObjectUrlSpy).toHaveBeenCalledTimes(1);

    await fireEvent.click(screen.getByRole('button', { name: '导出 JSON' }));
    await waitFor(() => {
      expect(mocks.exportTokenAnalytics).toHaveBeenCalledWith(
        expect.objectContaining({ preset: 'current5h', families: ['claude'] }),
        'json',
      );
    });
    expect(createObjectUrlSpy).toHaveBeenCalledTimes(2);
    void revokeObjectUrlSpy;
  });

  it('renders Subscription Capacity Monitor Cap100 cards, quantization bounds, high-confidence trend whiskers, and low-confidence reason tags', async () => {
    render(DesktopDashboardApp);
    const nav = await screen.findByRole('navigation', { name: '主界面导航' });
    await fireEvent.click(within(nav).getByRole('button', { name: '订阅容量监测' }));

    await waitFor(() => {
      expect(mocks.getCapacityAnalytics).toHaveBeenCalledTimes(1);
    });

    // Median high-confidence Cap100 ($87.50) + bounds [$87.80, $92.31] + quantization step ±1%
    expect(await screen.findByText('$87.50')).toBeInTheDocument();
    expect(screen.getByText('量化区间 [$87.80, $92.31]')).toBeInTheDocument();
    expect(screen.getByText('量化步长 ±1%')).toBeInTheDocument();

    // Backup pool with single-step unbounded upper limit [$7.50, ∞] & ±20%
    expect(screen.getByText('量化区间 [$7.50, ∞]')).toBeInTheDocument();
    expect(screen.getByText('量化步长 ±20%')).toBeInTheDocument();

    // High-confidence trend SVG renders exactly the 2 high-confidence points + 2 error whiskers
    expect(screen.getByTestId('capacity-trend-svg')).toBeInTheDocument();
    expect(screen.getAllByTestId('capacity-trend-point')).toHaveLength(2);
    expect(screen.getAllByTestId('capacity-error-whisker')).toHaveLength(2);

    // Selecting Backup pool (0 high-confidence samples) shows informative empty state
    await fireEvent.click(screen.getByRole('button', { name: /Claude · Backup/ }));
    expect(await screen.findByTestId('capacity-trend-empty')).toBeInTheDocument();

    // Observation segments table renders translated low-confidence reason badges
    const table = screen.getByTestId('capacity-samples-table');
    expect(within(table).getAllByText('高置信')).toHaveLength(2);
    expect(within(table).getByText('低置信')).toBeInTheDocument();
    expect(within(table).getByText('消耗跨度 < 20%')).toBeInTheDocument();
    expect(within(table).getByText('单步量化模糊')).toBeInTheDocument();
    expect(within(table).getByText('未归因时间缺口')).toBeInTheDocument();
  });

  it('updates analytics retention duration (365 -> 90 / 0) and executes manual historical data cleanup confirmation flow', async () => {
    render(DesktopDashboardApp);
    const nav = await screen.findByRole('navigation', { name: '主界面导航' });
    await fireEvent.click(within(nav).getByRole('button', { name: '账号与系统设置' }));

    // Switch to Data Retention & Storage sub-tab
    await fireEvent.click(await screen.findByRole('tab', { name: '数据保留与存储' }));

    const storagePane = await screen.findByTestId('storage-retention-pane');
    await waitFor(() => {
      expect(within(storagePane).getByText('1,240')).toBeInTheDocument();
      expect(within(storagePane).getByText('318')).toBeInTheDocument();
    });

    const radio365 = within(storagePane).getByRole('radio', { name: '365 天' });
    expect(radio365).toHaveAttribute('aria-checked', 'true');

    // Change 365 -> 90
    await fireEvent.click(within(storagePane).getByRole('radio', { name: '90 天' }));
    await waitFor(() => {
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({ analyticsRetentionDays: 90 }),
        1,
        1,
      );
    });

    // Change 90 -> 0 (Unlimited)
    await fireEvent.click(within(storagePane).getByRole('radio', { name: '不限期' }));
    await waitFor(() => {
      expect(mocks.saveAppSettings).toHaveBeenCalledWith(
        expect.objectContaining({ analyticsRetentionDays: 0 }),
        2,
        1,
      );
    });

    // Manual cleanup confirmation flow
    await fireEvent.click(within(storagePane).getByRole('button', { name: '清理历史统计数据' }));
    const dialog = await screen.findByRole('alertdialog');
    expect(within(dialog).getByText('确认清理历史统计数据？')).toBeInTheDocument();
    expect(
      within(dialog).getByText(/账号登录凭据、API 密钥和常规设置均不受影响/),
    ).toBeInTheDocument();

    await fireEvent.click(within(dialog).getByRole('button', { name: '确认清理' }));
    await waitFor(() => {
      expect(mocks.clearAnalyticsData).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(await screen.findByText('已清理历史统计数据')).toBeInTheDocument();
  });

  it('consumes pending dashboard section handoff on mount and keeps Today spend identical to Tray summary across shared/isolated/disabled accounts', async () => {
    const bootstrap = makeBootstrap('zhCn');
    const claudeIsolated = bootstrap.catalog.providers.find((p) => p.id === 'claude@1234abcd')!;
    claudeIsolated.localUsageSourceNote = 'From isolated Cage logs';
    bootstrap.usage.providers['claude@1234abcd'].snapshot!.usage = {
      today: {
        tokens: 400_000,
        estimatedCostUsd: 4.0,
        costEstimated: true,
        estimateComplete: true,
      },
      yesterday: null,
      last30Days: null,
      daily: [],
      unknownModels: [],
    };
    bootstrap.catalog.providers.push(
      {
        ...bootstrap.catalog.providers.find((p) => p.id === 'codex')!,
        id: 'codex@deadbeef',
        displayName: 'Codex',
        localUsageSourceNote: null,
        metrics: [],
      },
      {
        ...bootstrap.catalog.providers.find((p) => p.id === 'claude')!,
        id: 'claude@99999999',
        displayName: 'Claude',
        localUsageSourceNote: 'From isolated Cage logs',
        metrics: [],
      },
    );
    bootstrap.settings.settings.providers.push(
      {
        id: 'codex@deadbeef',
        enabled: true,
        detected: true,
        expanded: false,
        metrics: [],
      },
      {
        id: 'claude@99999999',
        enabled: false,
        detected: true,
        expanded: false,
        metrics: [],
      },
    );
    bootstrap.usage.providers['codex@deadbeef'] = {
      ...bootstrap.usage.providers.codex,
      snapshot: structuredClone(bootstrap.usage.providers.codex.snapshot),
      accountLabel: 'Personal',
      activeAccount: false,
    };
    bootstrap.usage.providers['claude@99999999'] = {
      ...bootstrap.usage.providers.claude,
      snapshot: {
        ...structuredClone(bootstrap.usage.providers.claude.snapshot!),
        providerId: 'claude@99999999',
        usage: {
          today: {
            tokens: 9_000_000,
            estimatedCostUsd: 99,
            costEstimated: true,
            estimateComplete: true,
          },
          yesterday: null,
          last30Days: null,
          daily: [],
          unknownModels: [],
        },
      },
      accountLabel: 'Disabled Cage',
      activeAccount: false,
    };
    mocks.getBootstrapState.mockResolvedValue(bootstrap);

    // Overview Today cost must sum enabled isolated sources (claude $12.50 + claude@1234abcd $4.00 + codex $2.32 = $18.82),
    // must NOT double-count shared replica codex@deadbeef ($2.32), and must NOT include disabled claude@99999999 ($99.00).
    render(DesktopDashboardApp);
    const kpiGrid = await screen.findByTestId('overview-kpi-grid');
    expect(within(kpiGrid).getByText('$18.82')).toBeInTheDocument();
    cleanup();

    // Pending section handoff when Tauri internals exist and a concurrent open request targeted 'capacity'
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      value: {},
      configurable: true,
    });
    mocks.takePendingDashboardSection.mockResolvedValueOnce('capacity');
    try {
      render(DesktopDashboardApp);
      expect(
        await screen.findByRole('heading', { level: 1, name: '订阅容量监测' }),
      ).toBeInTheDocument();
      expect(mocks.takePendingDashboardSection).toHaveBeenCalled();
    } finally {
      Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    }
  });
});
