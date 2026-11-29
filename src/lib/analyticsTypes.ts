export type DashboardSection = 'overview' | 'tokens' | 'capacity' | 'settings' | 'customize';

export type AnalyticsTimePreset =
  'current5h' | 'current7d' | 'today' | '7d' | '30d' | '90d' | '365d' | 'custom';

export type AnalyticsExportFormat = 'csv' | 'json';

export type CapacityConfidence = 'high' | 'low';

export interface TokenAnalyticsQuery {
  preset: AnalyticsTimePreset;
  customStartMs?: number | null;
  customEndMs?: number | null;
  families?: string[];
  accountIds?: string[];
  quotaPools?: string[];
  models?: string[];
  reasoningEfforts?: string[];
  includeUnattributed?: boolean;
}

export interface AnalyticsFilterOption {
  id: string;
  label: string;
  familyId?: string | null;
  isUnattributed?: boolean;
}

export interface TokenAnalyticsFilterCatalog {
  families: AnalyticsFilterOption[];
  accounts: AnalyticsFilterOption[];
  quotaPools: AnalyticsFilterOption[];
  models: string[];
  reasoningEfforts: string[];
}

export interface TokenAnalyticsSummary {
  windowStartMs: number;
  windowEndMs: number;
  uncachedInputTokens: number;
  cacheWriteTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  promptTokens: number;
  totalTokens: number;
  turnCount: number;
  cacheHitRate: number;
  avgContextLength: number;
  estimatedCostUsd: number;
  subscriptionMonthlyFeeUsd: number | null;
  subscriptionMultiplier: number | null;
  attributedTokens: number;
  unattributedTokens: number;
  hasUnattributedUsage: boolean;
}

export interface TokenTrendPoint {
  bucketStartMs: number;
  label: string;
  uncachedInputTokens: number;
  cacheWriteTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  turnCount: number;
  estimatedCostUsd: number;
}

export interface AccountTokenAnalyticsRow {
  accountId: string;
  familyId: string;
  displayName: string;
  plan: string | null;
  isUnattributed: boolean;
  isActiveAccount: boolean;
  uncachedInputTokens: number;
  cacheWriteTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  turnCount: number;
  cacheHitRate: number;
  avgContextLength: number;
  estimatedCostUsd: number;
  subscriptionMonthlyFeeUsd: number | null;
  subscriptionMultiplier: number | null;
}

export interface ModelTokenAnalyticsRow {
  model: string;
  familyId: string;
  quotaPool: string;
  reasoningEffort: string;
  uncachedInputTokens: number;
  cacheWriteTokens: number;
  cacheReadTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  totalTokens: number;
  turnCount: number;
  cacheHitRate: number;
  avgContextLength: number;
  estimatedCostUsd: number;
}

export interface TokenAnalyticsResult {
  summary: TokenAnalyticsSummary;
  hourlySeries: TokenTrendPoint[];
  dailySeries: TokenTrendPoint[];
  byAccount: AccountTokenAnalyticsRow[];
  byModel: ModelTokenAnalyticsRow[];
  availableFilters: TokenAnalyticsFilterCatalog;
}

export interface AnalyticsExportPayload {
  filename: string;
  mimeType: string;
  content: string;
}

export interface CapacityAnalyticsQuery {
  families?: string[];
  accountIds?: string[];
  quotaIds?: string[];
}

export interface CapacityEstimateSample {
  id: string;
  providerId: string;
  familyId: string;
  displayName: string;
  quotaId: string;
  quotaLabel: string;
  plan: string | null;
  cycleResetsAt: string | null;
  periodSeconds: number;
  windowStartMs: number;
  windowEndMs: number;
  startPercent: number;
  endPercent: number;
  deltaPercent: number;
  quantizationStepPercent: number;
  attributedCostUsd: number;
  attributedTokens: number;
  unattributedTokensInWindow: number;
  impliedCap100Usd: number;
  lowerBoundCap100Usd: number;
  upperBoundCap100Usd: number | null;
  impliedCap100Tokens: number;
  lowerBoundCap100Tokens: number;
  upperBoundCap100Tokens: number | null;
  confidence: CapacityConfidence;
  lowConfidenceReasons: string[];
}

export interface CapacityPoolSummary {
  providerId: string;
  familyId: string;
  displayName: string;
  quotaId: string;
  quotaLabel: string;
  plan: string | null;
  currentUsedPercent: number | null;
  currentResetsAt: string | null;
  periodSeconds: number;
  quantizationStepPercent: number;
  latestEstimate: CapacityEstimateSample | null;
  highConfidenceCount: number;
  lowConfidenceCount: number;
  medianHighConfidenceCap100Usd: number | null;
  medianHighConfidenceCap100Tokens: number | null;
  trendSeries: CapacityEstimateSample[];
}

export interface CapacityAnalyticsResult {
  pools: CapacityPoolSummary[];
  samples: CapacityEstimateSample[];
}

export interface AnalyticsStorageStats {
  retentionDays: number;
  earliestBucketStartMs: number | null;
  latestBucketStartMs: number | null;
  totalRollupRows: number;
  totalQuotaObservations: number;
  activeTimelineSegments: number;
}
