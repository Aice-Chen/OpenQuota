use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AnalyticsTimePreset {
    Current5h,
    Current7d,
    #[default]
    Today,
    #[serde(rename = "7d")]
    Days7,
    #[serde(rename = "30d")]
    Days30,
    #[serde(rename = "90d")]
    Days90,
    #[serde(rename = "365d")]
    Days365,
    Custom,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AnalyticsExportFormat {
    #[default]
    Csv,
    Json,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CapacityConfidence {
    High,
    Low,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TokenAnalyticsQuery {
    pub preset: AnalyticsTimePreset,
    pub custom_start_ms: Option<i64>,
    pub custom_end_ms: Option<i64>,
    pub families: Vec<String>,
    pub account_ids: Vec<String>,
    pub quota_pools: Vec<String>,
    pub models: Vec<String>,
    pub reasoning_efforts: Vec<String>,
    pub include_unattributed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsFilterOption {
    pub id: String,
    pub label: String,
    pub family_id: Option<String>,
    #[serde(default)]
    pub is_unattributed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TokenAnalyticsFilterCatalog {
    pub families: Vec<AnalyticsFilterOption>,
    pub accounts: Vec<AnalyticsFilterOption>,
    pub quota_pools: Vec<AnalyticsFilterOption>,
    pub models: Vec<String>,
    pub reasoning_efforts: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenAnalyticsSummary {
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub prompt_tokens: u64,
    pub total_tokens: u64,
    pub turn_count: u64,
    pub cache_hit_rate: f64,
    pub avg_context_length: f64,
    pub estimated_cost_usd: f64,
    pub subscription_monthly_fee_usd: Option<f64>,
    pub subscription_multiplier: Option<f64>,
    pub attributed_tokens: u64,
    pub unattributed_tokens: u64,
    pub has_unattributed_usage: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FamilyTrendSlice {
    pub family_id: String,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenTrendPoint {
    pub bucket_start_ms: i64,
    pub label: String,
    #[serde(default)]
    pub short_label: String,
    #[serde(default)]
    pub is_future: bool,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub turn_count: u64,
    pub estimated_cost_usd: f64,
    #[serde(default)]
    pub by_family: Vec<FamilyTrendSlice>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountTokenAnalyticsRow {
    pub account_id: String,
    pub family_id: String,
    pub display_name: String,
    pub plan: Option<String>,
    pub is_unattributed: bool,
    pub is_active_account: bool,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub turn_count: u64,
    pub cache_hit_rate: f64,
    pub avg_context_length: f64,
    pub estimated_cost_usd: f64,
    pub subscription_monthly_fee_usd: Option<f64>,
    pub subscription_multiplier: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTokenAnalyticsRow {
    pub model: String,
    pub family_id: String,
    pub quota_pool: String,
    pub reasoning_effort: String,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub total_tokens: u64,
    pub turn_count: u64,
    pub cache_hit_rate: f64,
    pub avg_context_length: f64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountModelTokenAnalyticsRow {
    pub account_id: String,
    pub family_id: String,
    pub model: String,
    pub is_unattributed: bool,
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub total_tokens: u64,
    pub estimated_cost_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenAnalyticsResult {
    pub summary: TokenAnalyticsSummary,
    #[serde(default)]
    pub trend_series: Vec<TokenTrendPoint>,
    pub hourly_series: Vec<TokenTrendPoint>,
    pub daily_series: Vec<TokenTrendPoint>,
    pub by_account: Vec<AccountTokenAnalyticsRow>,
    pub by_model: Vec<ModelTokenAnalyticsRow>,
    #[serde(default)]
    pub by_account_model: Vec<AccountModelTokenAnalyticsRow>,
    pub available_filters: TokenAnalyticsFilterCatalog,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsExportPayload {
    pub filename: String,
    pub mime_type: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CapacityAnalyticsQuery {
    pub families: Vec<String>,
    pub account_ids: Vec<String>,
    pub quota_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapacityEstimateSample {
    pub id: String,
    pub provider_id: String,
    pub family_id: String,
    pub display_name: String,
    pub quota_id: String,
    pub quota_label: String,
    pub plan: Option<String>,
    pub cycle_resets_at: Option<String>,
    pub period_seconds: u64,
    pub window_start_ms: i64,
    pub window_end_ms: i64,
    pub start_percent: f64,
    pub end_percent: f64,
    pub delta_percent: f64,
    pub quantization_step_percent: f64,
    pub attributed_cost_usd: f64,
    pub attributed_tokens: u64,
    pub unattributed_tokens_in_window: u64,
    pub implied_cap_100_usd: f64,
    pub lower_bound_cap_100_usd: f64,
    pub upper_bound_cap_100_usd: Option<f64>,
    pub implied_cap_100_tokens: f64,
    pub lower_bound_cap_100_tokens: f64,
    pub upper_bound_cap_100_tokens: Option<f64>,
    pub confidence: CapacityConfidence,
    pub low_confidence_reasons: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapacityPoolSummary {
    pub provider_id: String,
    pub family_id: String,
    pub display_name: String,
    pub quota_id: String,
    pub quota_label: String,
    pub plan: Option<String>,
    pub current_used_percent: Option<f64>,
    #[serde(default)]
    pub current_cycle_cost_usd: Option<f64>,
    pub current_resets_at: Option<String>,
    pub period_seconds: u64,
    pub quantization_step_percent: f64,
    pub latest_estimate: Option<CapacityEstimateSample>,
    pub high_confidence_count: usize,
    pub low_confidence_count: usize,
    pub median_high_confidence_cap_100_usd: Option<f64>,
    pub median_high_confidence_cap_100_tokens: Option<f64>,
    pub trend_series: Vec<CapacityEstimateSample>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapacityAnalyticsResult {
    pub pools: Vec<CapacityPoolSummary>,
    pub samples: Vec<CapacityEstimateSample>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnalyticsStorageStats {
    pub retention_days: u32,
    pub earliest_bucket_start_ms: Option<i64>,
    pub latest_bucket_start_ms: Option<i64>,
    pub total_rollup_rows: u64,
    pub total_quota_observations: u64,
    pub active_timeline_segments: u64,
}
