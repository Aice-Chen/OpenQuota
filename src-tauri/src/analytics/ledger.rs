use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Datelike, Days, Local, TimeZone, Timelike, Utc};
use rusqlite::params;

use crate::{
    analytics::{
        collector::{
            local_day_bounds_ms, GRANULARITY_DAY, GRANULARITY_INFERRED, TRACK_ISOLATED,
            TRACK_UNATTRIBUTED,
        },
        models::{
            AccountModelTokenAnalyticsRow, AccountTokenAnalyticsRow, AnalyticsFilterOption,
            AnalyticsTimePreset, FamilyTrendSlice, ModelTokenAnalyticsRow,
            TokenAnalyticsFilterCatalog, TokenAnalyticsQuery, TokenAnalyticsResult,
            TokenAnalyticsSummary, TokenTrendPoint,
        },
        timeline::{
            archived_slot_id, is_shared_log_multi_account_family, load_timeline_by_family,
            resolve_shared_span, resolve_shared_timestamp,
        },
    },
    i18n,
    models::{AppSettings, ProviderSnapshot, ProviderViewState},
    providers::{claude::ClaudeProvider, provider_family, CacheIdentity, ProviderRegistry},
    service::ProviderService,
    storage::{Storage, StorageError, PRIMARY_CLEARED_IDENTITY},
};

const MINUTE_15_MS: i64 = 900_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

#[derive(Debug, Clone)]
pub struct ResolvedUsageEvent {
    pub timestamp_ms: i64,
    pub time_granularity: String,
    pub span_start_ms: Option<i64>,
    pub family_id: String,
    pub source_track: String,
    pub resolved_account_id: String,
    pub is_unattributed: bool,
    pub quota_pool: String,
    pub model: String,
    pub reasoning_effort: String,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub turn_count: u64,
    pub estimated_cost_usd: f64,
}

impl ResolvedUsageEvent {
    pub fn prompt_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens)
    }

    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens().saturating_add(self.output_tokens)
    }
}

pub fn event_local_day_bounds_ms(timestamp_ms: i64) -> (i64, i64) {
    if let Some(utc_dt) = DateTime::from_timestamp_millis(timestamp_ms) {
        let local_date = utc_dt.with_timezone(&Local).date_naive();
        if let Some(bounds) = local_day_bounds_ms(local_date) {
            return bounds;
        }
    }
    let start = timestamp_ms.div_euclid(DAY_MS) * DAY_MS;
    (start, start.saturating_add(DAY_MS - 1))
}

pub fn unattributed_account_id(family_id: &str) -> String {
    format!("{family_id}::unattributed")
}

pub fn unattributed_display_name(zh: bool) -> &'static str {
    if zh {
        "未归因（家族汇总）"
    } else {
        "Unattributed (Family)"
    }
}

pub fn family_display_name(family_id: &str, registry: &ProviderRegistry) -> String {
    if let Some(def) = registry.definition(family_id) {
        return def.display_name;
    }
    match family_id {
        "antigravity" => "Antigravity".to_owned(),
        "claude" => "Claude".to_owned(),
        "codex" => "Codex".to_owned(),
        "cursor" => "Cursor".to_owned(),
        "copilot" => "Copilot".to_owned(),
        "devin" => "Devin".to_owned(),
        "grok" => "Grok".to_owned(),
        "opencode" => "OpenCode".to_owned(),
        "openrouter" => "OpenRouter".to_owned(),
        "zai" => "Z.ai".to_owned(),
        "kimi" => "Kimi".to_owned(),
        "minimax" => "MiniMax".to_owned(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

pub fn quota_pool_label(pool: &str, zh: bool) -> String {
    match (pool, zh) {
        ("claude_gpt", _) => "Claude & GPT".to_owned(),
        ("gemini_pro", _) => "Gemini Pro".to_owned(),
        ("gemini_flash", _) => "Gemini Flash".to_owned(),
        ("antigravity_other", true) => "Antigravity 其他".to_owned(),
        ("antigravity_other", false) => "Antigravity Other".to_owned(),
        ("session_weekly", true) => "Claude 常规池".to_owned(),
        ("session_weekly", false) => "Claude Session / Weekly".to_owned(),
        ("codex_main", _) => "Codex Main".to_owned(),
        ("spark", _) => "Codex Spark".to_owned(),
        ("weekly", true) => "周限额池".to_owned(),
        ("weekly", false) => "Weekly Pool".to_owned(),
        ("opencode", _) => "OpenCode".to_owned(),
        ("default", true) => "默认配额池".to_owned(),
        ("default", false) => "Default Pool".to_owned(),
        (other, _) => other.to_owned(),
    }
}

pub fn infer_plan_monthly_fee_usd(plan: Option<&str>) -> Option<f64> {
    let lower = plan?.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.contains("free") {
        return None;
    }
    if lower.contains("20x") || lower.contains("ultra") {
        Some(200.0)
    } else if lower.contains("5x") || lower.contains("max") {
        Some(100.0)
    } else if lower.contains("team") || lower.contains("business") {
        Some(30.0)
    } else if lower.contains("pro") || lower.contains("plus") || lower.contains("copilot") {
        Some(20.0)
    } else {
        None
    }
}

pub fn resolve_account_monthly_fee_usd(
    account_id: &str,
    family_id: &str,
    plan: Option<&str>,
    settings: &AppSettings,
) -> Option<f64> {
    if let Some(cents) = settings
        .subscription_monthly_cents
        .get(account_id)
        .copied()
        .filter(|c| *c > 0)
    {
        return Some(f64::from(cents) / 100.0);
    }
    if let Some(cents) = settings
        .subscription_monthly_cents
        .get(family_id)
        .copied()
        .filter(|c| *c > 0)
    {
        return Some(f64::from(cents) / 100.0);
    }
    infer_plan_monthly_fee_usd(plan)
}

pub fn resolve_account_snapshot(
    account_id: &str,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    storage: &Storage,
    registry: &ProviderRegistry,
) -> Option<ProviderSnapshot> {
    if let Some(snap) = usage_providers
        .get(account_id)
        .and_then(|state| state.snapshot.clone())
    {
        return Some(snap);
    }
    let cache_id = registry.cache_identity(account_id);
    storage
        .load_snapshot_for_identity(account_id, cache_id.as_borrowed())
        .ok()
        .flatten()
        .or_else(|| {
            storage
                .load_snapshot_for_identity(account_id, CacheIdentity::Unresolved)
                .ok()
                .flatten()
        })
}

pub fn resolve_account_display_name(
    account_id: &str,
    family_id: &str,
    is_unattributed: bool,
    zh: bool,
    settings: &AppSettings,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    registry: &ProviderRegistry,
) -> String {
    if is_unattributed {
        return unattributed_display_name(zh).to_owned();
    }
    if let Some(custom) = settings
        .account_names
        .get(account_id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return custom.to_owned();
    }
    if let Some(custom) = settings
        .provider_names
        .get(account_id)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return custom.to_owned();
    }
    let account_label = usage_providers
        .get(account_id)
        .and_then(|s| s.account_label.clone())
        .or_else(|| {
            registry
                .runtime(account_id)
                .and_then(|rt| rt.account_label())
        })
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let family_label = family_display_name(family_id, registry);
    if let Some(label) = account_label {
        return format!("{family_label} · {label}");
    }
    if let Some(def) = registry.definition(account_id) {
        return def.display_name;
    }
    account_id.to_owned()
}

struct IsolatedAccountResolver {
    identity_to_provider: HashMap<(String, String), String>,
    slot_to_identity: HashMap<String, String>,
}

impl IsolatedAccountResolver {
    fn build(storage: &Storage, registry: &ProviderRegistry) -> Result<Self, StorageError> {
        let mut identity_to_provider = HashMap::<(String, String), String>::new();
        let mut slot_to_identity = HashMap::<String, String>::new();

        let stored_rows = storage.with_connection(|connection| {
            let mut stmt = connection.prepare(
                "SELECT provider_family, identity_key, provider_id
                 FROM provider_account_records
                 WHERE identity_key != ?1",
            )?;
            let rows = stmt
                .query_map([PRIMARY_CLEARED_IDENTITY], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;

        for (raw_family, id_key, provider_id) in stored_rows {
            if raw_family.ends_with("-ignored") || id_key.trim().is_empty() {
                continue;
            }
            let norm_family = if raw_family == "claude-managed" {
                "claude".to_owned()
            } else {
                provider_family(&provider_id).to_owned()
            };
            let is_primary = provider_id == norm_family;
            match identity_to_provider.get(&(norm_family.clone(), id_key.clone())) {
                Some(existing) if existing == &norm_family && !is_primary => {}
                _ => {
                    identity_to_provider.insert((norm_family, id_key.clone()), provider_id.clone());
                }
            }
            slot_to_identity.insert(provider_id, id_key);
        }

        for def in &registry.catalog().providers {
            let Some(rt) = registry.runtime(&def.id) else {
                continue;
            };
            let fam = provider_family(&def.id).to_owned();
            let claude_analytics_id = rt
                .as_any()
                .and_then(|any| any.downcast_ref::<ClaudeProvider>())
                .and_then(ClaudeProvider::live_analytics_identity)
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && s != PRIMARY_CLEARED_IDENTITY);
            let live_id = claude_analytics_id.or_else(|| {
                rt.account_identity()
                    .or_else(|| rt.cache_identity().resolved_value().map(str::to_owned))
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty() && s != PRIMARY_CLEARED_IDENTITY)
            });

            if let Some(id_key) = live_id {
                identity_to_provider
                    .retain(|(f, k), pid| !(f == &fam && pid == &def.id && k != &id_key));
                let is_primary = def.id == fam;
                match identity_to_provider.get(&(fam.clone(), id_key.clone())) {
                    Some(existing) if existing == &fam && !is_primary => {}
                    _ => {
                        identity_to_provider.insert((fam, id_key.clone()), def.id.clone());
                    }
                }
                slot_to_identity.insert(def.id.clone(), id_key);
            } else {
                slot_to_identity.remove(&def.id);
                identity_to_provider.retain(|_, pid| pid != &def.id);
            }
        }

        Ok(Self {
            identity_to_provider,
            slot_to_identity,
        })
    }

    fn resolve(
        &self,
        family_id: &str,
        isolated_identity_key: Option<&str>,
        isolated_account_id: Option<&str>,
        registry: &ProviderRegistry,
    ) -> String {
        if let Some(id_key) = isolated_identity_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if id_key == family_id {
                return family_id.to_owned();
            }
            if let Some(pid) = self
                .identity_to_provider
                .get(&(family_id.to_owned(), id_key.to_owned()))
            {
                return pid.clone();
            }
            if let Some(fb_slot) = isolated_account_id.map(str::trim).filter(|s| !s.is_empty()) {
                let occupied_by_other = self
                    .slot_to_identity
                    .get(fb_slot)
                    .is_some_and(|curr_id| curr_id != id_key);
                if !occupied_by_other && id_key.starts_with("path:") {
                    return fb_slot.to_owned();
                }
                if !occupied_by_other && fb_slot != family_id && registry.runtime(fb_slot).is_some()
                {
                    return fb_slot.to_owned();
                }
            }
            return archived_slot_id(family_id, id_key, "", family_id);
        }

        isolated_account_id
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| family_id.to_owned())
    }
}

pub fn load_resolved_usage_events(
    storage: &Storage,
    registry: &ProviderRegistry,
    retention_days: u32,
    now_ms: i64,
) -> Result<Vec<ResolvedUsageEvent>, StorageError> {
    let timeline_by_family = load_timeline_by_family(storage)?;
    let cleared_before_ms = super::schema::load_cleared_before_ms(storage)?;
    let isolated_resolver = IsolatedAccountResolver::build(storage, registry)?;
    let cutoff_ms = (retention_days > 0)
        .then(|| now_ms.saturating_sub(i64::from(retention_days).saturating_mul(DAY_MS)));
    let sql_lower_bound = match (cutoff_ms, cleared_before_ms) {
        (Some(a), Some(b)) => Some(a.max(b).saturating_sub(2 * DAY_MS)),
        (Some(a), None) => Some(a.saturating_sub(2 * DAY_MS)),
        (None, Some(b)) => Some(b.saturating_sub(2 * DAY_MS)),
        (None, None) => None,
    };

    storage.with_connection(|connection| {
        let mut events = Vec::new();
        let sql_with_cutoff = "SELECT timestamp_ms, family_id, source_track,
                                      isolated_account_id, isolated_identity_key,
                                      time_granularity, span_start_ms,
                                      quota_pool, model, reasoning_effort,
                                      uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                                      output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                               FROM analytics_usage_events
                               WHERE timestamp_ms >= ?1
                               ORDER BY timestamp_ms ASC";
        let sql_all = "SELECT timestamp_ms, family_id, source_track,
                              isolated_account_id, isolated_identity_key,
                              time_granularity, span_start_ms,
                              quota_pool, model, reasoning_effort,
                              uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                              output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                       FROM analytics_usage_events
                       ORDER BY timestamp_ms ASC";

        let mut map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<()> {
            let timestamp_ms: i64 = row.get(0)?;
            let family_id: String = row.get(1)?;
            let source_track: String = row.get(2)?;
            let isolated_account_id: Option<String> = row.get(3)?;
            let isolated_identity_key: Option<String> = row.get(4)?;
            let time_granularity: String = row.get(5)?;
            let span_start_ms: Option<i64> = row.get(6)?;
            let quota_pool: String = row.get(7)?;
            let model: String = row.get(8)?;
            let reasoning_effort: String = row.get(9)?;
            let uncached_input_tokens = u64::try_from(row.get::<_, i64>(10)?).unwrap_or(0);
            let cache_write_tokens = u64::try_from(row.get::<_, i64>(11)?).unwrap_or(0);
            let cache_read_tokens = u64::try_from(row.get::<_, i64>(12)?).unwrap_or(0);
            let output_tokens = u64::try_from(row.get::<_, i64>(13)?).unwrap_or(0);
            let reasoning_tokens = u64::try_from(row.get::<_, i64>(14)?).unwrap_or(0);
            let turn_count = u64::try_from(row.get::<_, i64>(15)?).unwrap_or(0);
            let estimated_cost_usd: f64 = row.get(16)?;

            let (day_start_ms, day_end_ms) = if time_granularity == GRANULARITY_DAY {
                event_local_day_bounds_ms(timestamp_ms)
            } else {
                (timestamp_ms, timestamp_ms)
            };
            if cutoff_ms.is_some_and(|c| day_end_ms < c) {
                return Ok(());
            }
            if let Some(clear_ms) = cleared_before_ms {
                if time_granularity == GRANULARITY_DAY {
                    if day_end_ms <= clear_ms {
                        return Ok(());
                    }
                    if day_start_ms <= clear_ms && span_start_ms.unwrap_or(day_start_ms) <= clear_ms
                    {
                        return Ok(());
                    }
                } else if time_granularity == GRANULARITY_INFERRED {
                    if timestamp_ms <= clear_ms
                        || span_start_ms.unwrap_or(timestamp_ms) <= clear_ms
                    {
                        return Ok(());
                    }
                } else if timestamp_ms <= clear_ms {
                    return Ok(());
                }
            }

            let (resolved_account_id, is_unattributed) = if source_track == TRACK_ISOLATED {
                let acc = isolated_resolver.resolve(
                    &family_id,
                    isolated_identity_key.as_deref(),
                    isolated_account_id.as_deref(),
                    registry,
                );
                (acc, false)
            } else if source_track == TRACK_UNATTRIBUTED {
                (unattributed_account_id(&family_id), true)
            } else if is_shared_log_multi_account_family(&family_id, registry) {
                let matched = timeline_by_family.get(&family_id).and_then(|segments| {
                    if time_granularity == GRANULARITY_INFERRED {
                        resolve_shared_span(
                            segments,
                            span_start_ms.unwrap_or(timestamp_ms),
                            timestamp_ms,
                        )
                    } else {
                        resolve_shared_timestamp(segments, timestamp_ms)
                    }
                });
                if let Some(provider_id) = matched {
                    (provider_id.to_owned(), false)
                } else {
                    (unattributed_account_id(&family_id), true)
                }
            } else {
                (family_id.clone(), false)
            };

            events.push(ResolvedUsageEvent {
                timestamp_ms,
                time_granularity,
                span_start_ms,
                family_id,
                source_track,
                resolved_account_id,
                is_unattributed,
                quota_pool,
                model,
                reasoning_effort,
                uncached_input_tokens,
                cache_write_tokens,
                cache_read_tokens,
                output_tokens,
                reasoning_tokens,
                turn_count,
                estimated_cost_usd,
            });
            Ok(())
        };

        if let Some(lower_bound) = sql_lower_bound {
            let mut stmt = connection.prepare(sql_with_cutoff)?;
            let mut rows = stmt.query(params![lower_bound])?;
            while let Some(row) = rows.next()? {
                map_row(row)?;
            }
        } else {
            let mut stmt = connection.prepare(sql_all)?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                map_row(row)?;
            }
        }
        Ok(events)
    })
}

fn event_matches_query_window(
    event: &ResolvedUsageEvent,
    preset: AnalyticsTimePreset,
    window_start_ms: i64,
    window_end_ms: i64,
) -> bool {
    if event.time_granularity == GRANULARITY_DAY {
        match preset {
            AnalyticsTimePreset::Current5h => false,
            AnalyticsTimePreset::Custom => {
                let (day_start_ms, day_end_ms) = event_local_day_bounds_ms(event.timestamp_ms);
                day_start_ms <= window_end_ms && day_end_ms >= window_start_ms
            }
            _ => event.timestamp_ms >= window_start_ms && event.timestamp_ms <= window_end_ms,
        }
    } else {
        event.timestamp_ms >= window_start_ms && event.timestamp_ms <= window_end_ms
    }
}

pub fn execute_token_analytics_query(
    query: &TokenAnalyticsQuery,
    storage: &Storage,
    registry: &ProviderRegistry,
    service: &ProviderService,
    settings: &AppSettings,
    now: DateTime<Utc>,
) -> Result<TokenAnalyticsResult, StorageError> {
    let now_ms = now.timestamp_millis();
    let zh = i18n::is_zh(settings.language);
    let usage_providers = service.state().providers;

    let all_events =
        load_resolved_usage_events(storage, registry, settings.analytics_retention_days, now_ms)?;

    let (window_start_ms, window_end_ms) =
        resolve_time_window(query, &usage_providers, storage, registry, now);

    let catalog_upper_ms = now_ms.max(window_end_ms);
    let catalog_events = all_events
        .iter()
        .filter(|e| e.timestamp_ms <= catalog_upper_ms)
        .collect::<Vec<_>>();
    let available_filters =
        build_filter_catalog(&catalog_events, zh, settings, &usage_providers, registry);

    let include_unattributed = query.include_unattributed.unwrap_or(true);
    let family_filter: HashSet<&str> = query.families.iter().map(String::as_str).collect();
    let account_filter: HashSet<&str> = query.account_ids.iter().map(String::as_str).collect();
    let pool_filter: HashSet<&str> = query.quota_pools.iter().map(String::as_str).collect();
    let model_filter: HashSet<&str> = query.models.iter().map(String::as_str).collect();
    let effort_filter: HashSet<&str> = query.reasoning_efforts.iter().map(String::as_str).collect();

    let filtered = all_events
        .iter()
        .filter(|event| {
            event_matches_query_window(event, query.preset, window_start_ms, window_end_ms)
                && (include_unattributed || !event.is_unattributed)
                && (family_filter.is_empty() || family_filter.contains(event.family_id.as_str()))
                && (account_filter.is_empty()
                    || account_filter.contains(event.resolved_account_id.as_str()))
                && (pool_filter.is_empty() || pool_filter.contains(event.quota_pool.as_str()))
                && (model_filter.is_empty() || model_filter.contains(event.model.as_str()))
                && (effort_filter.is_empty()
                    || effort_filter.contains(event.reasoning_effort.as_str()))
        })
        .collect::<Vec<_>>();

    let mut summary_uncached = 0_u64;
    let mut summary_cache_write = 0_u64;
    let mut summary_cache_read = 0_u64;
    let mut summary_output = 0_u64;
    let mut summary_reasoning = 0_u64;
    let mut summary_turns = 0_u64;
    let mut summary_cost = 0.0_f64;
    let mut attributed_tokens = 0_u64;
    let mut unattributed_tokens = 0_u64;

    let mut hourly_buckets = BTreeMap::<i64, TokenTrendPoint>::new();
    let mut daily_buckets = BTreeMap::<i64, TokenTrendPoint>::new();
    let mut account_accumulators = HashMap::<String, AccountAccum>::new();
    let mut model_accumulators = HashMap::<(String, String, String, String), ModelAccum>::new();
    let mut account_model_accumulators =
        HashMap::<(String, String, String, bool), ModelAccum>::new();

    for event in &filtered {
        let total = event.total_tokens();
        summary_uncached = summary_uncached.saturating_add(event.uncached_input_tokens);
        summary_cache_write = summary_cache_write.saturating_add(event.cache_write_tokens);
        summary_cache_read = summary_cache_read.saturating_add(event.cache_read_tokens);
        summary_output = summary_output.saturating_add(event.output_tokens);
        summary_reasoning = summary_reasoning.saturating_add(event.reasoning_tokens);
        summary_turns = summary_turns.saturating_add(event.turn_count);
        summary_cost += event.estimated_cost_usd;

        if event.is_unattributed {
            unattributed_tokens = unattributed_tokens.saturating_add(total);
        } else {
            attributed_tokens = attributed_tokens.saturating_add(total);
        }

        let (hour_start_ms, hour_label) = local_hour_bucket(event.timestamp_ms);
        accumulate_trend(
            hourly_buckets
                .entry(hour_start_ms)
                .or_insert_with(|| TokenTrendPoint {
                    bucket_start_ms: hour_start_ms,
                    label: hour_label,
                    ..TokenTrendPoint::default()
                }),
            event,
        );

        let (day_start_ms, day_label) = local_day_bucket(event.timestamp_ms);
        accumulate_trend(
            daily_buckets
                .entry(day_start_ms)
                .or_insert_with(|| TokenTrendPoint {
                    bucket_start_ms: day_start_ms,
                    label: day_label,
                    ..TokenTrendPoint::default()
                }),
            event,
        );

        account_accumulators
            .entry(event.resolved_account_id.clone())
            .or_insert_with(|| AccountAccum {
                account_id: event.resolved_account_id.clone(),
                family_id: event.family_id.clone(),
                is_unattributed: event.is_unattributed,
                ..AccountAccum::default()
            })
            .add(event);

        let model_key = (
            event.model.clone(),
            event.family_id.clone(),
            event.quota_pool.clone(),
            event.reasoning_effort.clone(),
        );
        model_accumulators.entry(model_key).or_default().add(event);

        let account_model_key = (
            event.resolved_account_id.clone(),
            event.family_id.clone(),
            event.model.clone(),
            event.is_unattributed,
        );
        account_model_accumulators
            .entry(account_model_key)
            .or_default()
            .add(event);
    }

    let mut by_account = Vec::with_capacity(account_accumulators.len());
    let mut matched_real_account_fees = BTreeMap::<String, f64>::new();

    for (_, acc) in account_accumulators {
        let snapshot = if acc.is_unattributed {
            None
        } else {
            resolve_account_snapshot(&acc.account_id, &usage_providers, storage, registry)
        };
        let plan = snapshot.and_then(|s| s.plan);
        let display_name = resolve_account_display_name(
            &acc.account_id,
            &acc.family_id,
            acc.is_unattributed,
            zh,
            settings,
            &usage_providers,
            registry,
        );
        let is_active_account = !acc.is_unattributed
            && (usage_providers
                .get(&acc.account_id)
                .is_some_and(|s| s.active_account)
                || registry
                    .runtime(&acc.account_id)
                    .is_some_and(|rt| rt.is_active_account()));

        let monthly_fee = if acc.is_unattributed {
            None
        } else {
            resolve_account_monthly_fee_usd(
                &acc.account_id,
                &acc.family_id,
                plan.as_deref(),
                settings,
            )
        };
        if let Some(fee) = monthly_fee.filter(|f| *f > 0.0) {
            matched_real_account_fees.insert(acc.account_id.clone(), fee);
        }
        let multiplier = monthly_fee
            .filter(|f| *f > 0.0)
            .map(|fee| acc.estimated_cost_usd / fee);

        let prompt_tokens = acc.prompt_tokens();
        let total_tokens = prompt_tokens.saturating_add(acc.output_tokens);
        let cache_hit_rate = if prompt_tokens > 0 {
            acc.cache_read_tokens as f64 / prompt_tokens as f64
        } else {
            0.0
        };
        let avg_context_length = if acc.turn_count > 0 {
            prompt_tokens as f64 / acc.turn_count as f64
        } else {
            0.0
        };

        by_account.push(AccountTokenAnalyticsRow {
            account_id: acc.account_id,
            family_id: acc.family_id,
            display_name,
            plan,
            is_unattributed: acc.is_unattributed,
            is_active_account,
            uncached_input_tokens: acc.uncached_input_tokens,
            cache_write_tokens: acc.cache_write_tokens,
            cache_read_tokens: acc.cache_read_tokens,
            output_tokens: acc.output_tokens,
            reasoning_tokens: acc.reasoning_tokens,
            total_tokens,
            turn_count: acc.turn_count,
            cache_hit_rate,
            avg_context_length,
            estimated_cost_usd: acc.estimated_cost_usd,
            subscription_monthly_fee_usd: monthly_fee,
            subscription_multiplier: multiplier,
        });
    }

    if matched_real_account_fees.is_empty() && !query.account_ids.is_empty() {
        for selected_id in &query.account_ids {
            if selected_id.ends_with("::unattributed") {
                continue;
            }
            let fam = provider_family(selected_id);
            let plan = resolve_account_snapshot(selected_id, &usage_providers, storage, registry)
                .and_then(|s| s.plan);
            if let Some(fee) =
                resolve_account_monthly_fee_usd(selected_id, fam, plan.as_deref(), settings)
                    .filter(|f| *f > 0.0)
            {
                matched_real_account_fees.insert(selected_id.clone(), fee);
            }
        }
    }

    by_account.sort_by(|a, b| {
        a.is_unattributed
            .cmp(&b.is_unattributed)
            .then_with(|| {
                b.estimated_cost_usd
                    .partial_cmp(&a.estimated_cost_usd)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.total_tokens.cmp(&a.total_tokens))
            .then_with(|| a.account_id.cmp(&b.account_id))
    });

    let mut by_model = model_accumulators
        .into_iter()
        .map(|((model, family_id, quota_pool, reasoning_effort), acc)| {
            let prompt_tokens = acc.prompt_tokens();
            let total_tokens = prompt_tokens.saturating_add(acc.output_tokens);
            let cache_hit_rate = if prompt_tokens > 0 {
                acc.cache_read_tokens as f64 / prompt_tokens as f64
            } else {
                0.0
            };
            let avg_context_length = if acc.turn_count > 0 {
                prompt_tokens as f64 / acc.turn_count as f64
            } else {
                0.0
            };
            ModelTokenAnalyticsRow {
                model,
                family_id,
                quota_pool,
                reasoning_effort,
                uncached_input_tokens: acc.uncached_input_tokens,
                cache_write_tokens: acc.cache_write_tokens,
                cache_read_tokens: acc.cache_read_tokens,
                output_tokens: acc.output_tokens,
                reasoning_tokens: acc.reasoning_tokens,
                total_tokens,
                turn_count: acc.turn_count,
                cache_hit_rate,
                avg_context_length,
                estimated_cost_usd: acc.estimated_cost_usd,
            }
        })
        .collect::<Vec<_>>();

    by_model.sort_by(|a, b| {
        b.estimated_cost_usd
            .partial_cmp(&a.estimated_cost_usd)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.total_tokens.cmp(&a.total_tokens))
            .then_with(|| a.model.cmp(&b.model))
            .then_with(|| a.reasoning_effort.cmp(&b.reasoning_effort))
    });

    let mut by_account_model = account_model_accumulators
        .into_iter()
        .map(|((account_id, family_id, model, is_unattributed), acc)| {
            let prompt_tokens = acc.prompt_tokens();
            let total_tokens = prompt_tokens.saturating_add(acc.output_tokens);
            AccountModelTokenAnalyticsRow {
                account_id,
                family_id,
                model,
                is_unattributed,
                prompt_tokens,
                cache_read_tokens: acc.cache_read_tokens,
                total_tokens,
                estimated_cost_usd: acc.estimated_cost_usd,
            }
        })
        .collect::<Vec<_>>();

    by_account_model.sort_by(|a, b| {
        a.account_id
            .cmp(&b.account_id)
            .then_with(|| {
                b.estimated_cost_usd
                    .partial_cmp(&a.estimated_cost_usd)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| b.total_tokens.cmp(&a.total_tokens))
            .then_with(|| a.model.cmp(&b.model))
    });

    let prompt_tokens = summary_uncached
        .saturating_add(summary_cache_write)
        .saturating_add(summary_cache_read);
    let total_tokens = prompt_tokens.saturating_add(summary_output);
    let cache_hit_rate = if prompt_tokens > 0 {
        summary_cache_read as f64 / prompt_tokens as f64
    } else {
        0.0
    };
    let avg_context_length = if summary_turns > 0 {
        prompt_tokens as f64 / summary_turns as f64
    } else {
        0.0
    };

    let total_monthly_fee: f64 = matched_real_account_fees.values().sum();
    let subscription_monthly_fee_usd = (total_monthly_fee > 0.0).then_some(total_monthly_fee);
    let subscription_multiplier = subscription_monthly_fee_usd.map(|fee| summary_cost / fee);

    let summary = TokenAnalyticsSummary {
        window_start_ms,
        window_end_ms,
        uncached_input_tokens: summary_uncached,
        cache_write_tokens: summary_cache_write,
        cache_read_tokens: summary_cache_read,
        output_tokens: summary_output,
        reasoning_tokens: summary_reasoning,
        prompt_tokens,
        total_tokens,
        turn_count: summary_turns,
        cache_hit_rate,
        avg_context_length,
        estimated_cost_usd: summary_cost,
        subscription_monthly_fee_usd,
        subscription_multiplier,
        attributed_tokens,
        unattributed_tokens,
        has_unattributed_usage: unattributed_tokens > 0,
    };

    let trend_series = build_trend_series(
        query,
        &usage_providers,
        storage,
        registry,
        window_start_ms,
        window_end_ms,
        now,
        zh,
        &filtered,
    );

    let hourly_series = hourly_buckets
        .into_values()
        .map(|mut p| {
            p.by_family.sort_by(|a, b| a.family_id.cmp(&b.family_id));
            p
        })
        .collect();
    let daily_series = daily_buckets
        .into_values()
        .map(|mut p| {
            p.by_family.sort_by(|a, b| a.family_id.cmp(&b.family_id));
            p
        })
        .collect();

    Ok(TokenAnalyticsResult {
        summary,
        trend_series,
        hourly_series,
        daily_series,
        by_account,
        by_model,
        by_account_model,
        available_filters,
    })
}

fn build_filter_catalog(
    events: &[&ResolvedUsageEvent],
    zh: bool,
    settings: &AppSettings,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    registry: &ProviderRegistry,
) -> TokenAnalyticsFilterCatalog {
    let mut families_set = BTreeSet::<String>::new();
    let mut accounts_map = BTreeMap::<String, (String, bool)>::new();
    let mut pools_map = BTreeMap::<String, HashSet<String>>::new();
    let mut models_set = BTreeSet::<String>::new();
    let mut efforts_set = HashSet::<String>::new();

    for event in events {
        families_set.insert(event.family_id.clone());
        accounts_map.insert(
            event.resolved_account_id.clone(),
            (event.family_id.clone(), event.is_unattributed),
        );
        pools_map
            .entry(event.quota_pool.clone())
            .or_default()
            .insert(event.family_id.clone());
        if !event.model.is_empty() {
            models_set.insert(event.model.clone());
        }
        if !event.reasoning_effort.is_empty() {
            efforts_set.insert(event.reasoning_effort.clone());
        }
    }

    let families = families_set
        .iter()
        .map(|fam| AnalyticsFilterOption {
            id: fam.clone(),
            label: family_display_name(fam, registry),
            family_id: Some(fam.clone()),
            is_unattributed: false,
        })
        .collect::<Vec<_>>();

    let mut accounts = accounts_map
        .into_iter()
        .map(|(account_id, (family_id, is_unattributed))| {
            let base_label = resolve_account_display_name(
                &account_id,
                &family_id,
                is_unattributed,
                zh,
                settings,
                usage_providers,
                registry,
            );
            let label = if is_unattributed && families_set.len() > 1 {
                format!(
                    "{} · {base_label}",
                    family_display_name(&family_id, registry)
                )
            } else {
                base_label
            };
            AnalyticsFilterOption {
                id: account_id,
                label,
                family_id: Some(family_id),
                is_unattributed,
            }
        })
        .collect::<Vec<_>>();

    accounts.sort_by(|a, b| {
        a.family_id
            .cmp(&b.family_id)
            .then_with(|| a.is_unattributed.cmp(&b.is_unattributed))
            .then_with(|| a.id.cmp(&b.id))
    });

    let quota_pools = pools_map
        .into_iter()
        .map(|(pool_id, fam_set)| {
            let single_family = (fam_set.len() == 1)
                .then(|| fam_set.into_iter().next())
                .flatten();
            AnalyticsFilterOption {
                label: quota_pool_label(&pool_id, zh),
                id: pool_id,
                family_id: single_family,
                is_unattributed: false,
            }
        })
        .collect::<Vec<_>>();

    let mut reasoning_efforts = efforts_set.into_iter().collect::<Vec<_>>();
    reasoning_efforts.sort_by(|a, b| effort_rank(a).cmp(&effort_rank(b)).then_with(|| a.cmp(b)));

    TokenAnalyticsFilterCatalog {
        families,
        accounts,
        quota_pools,
        models: models_set.into_iter().collect(),
        reasoning_efforts,
    }
}

fn effort_rank(effort: &str) -> u8 {
    match effort {
        "xhigh" => 0,
        "high" => 1,
        "medium" => 2,
        "low" => 3,
        "thinking" => 4,
        "fast" => 5,
        "standard" => 6,
        _ => 7,
    }
}

fn local_date_start_ms_ago(now: DateTime<Utc>, days_back: u64, fallback_ms: i64) -> i64 {
    let today = now.with_timezone(&Local).date_naive();
    let target = today
        .checked_sub_days(Days::new(days_back))
        .unwrap_or(today);
    local_day_bounds_ms(target)
        .map(|(start_ms, _)| start_ms)
        .unwrap_or(fallback_ms)
}

fn resolve_time_window(
    query: &TokenAnalyticsQuery,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    storage: &Storage,
    registry: &ProviderRegistry,
    now: DateTime<Utc>,
) -> (i64, i64) {
    let now_ms = now.timestamp_millis();
    match query.preset {
        AnalyticsTimePreset::Current5h => {
            if let Some(start_ms) = find_cycle_window_start_ms(
                query,
                usage_providers,
                storage,
                registry,
                14_400..=21_600,
                now_ms,
            ) {
                (start_ms, now_ms)
            } else {
                (now_ms.saturating_sub(5 * HOUR_MS), now_ms)
            }
        }
        AnalyticsTimePreset::Current7d => {
            if let Some(start_ms) = find_cycle_window_start_ms(
                query,
                usage_providers,
                storage,
                registry,
                500_000..=700_000,
                now_ms,
            ) {
                (start_ms, now_ms)
            } else {
                (now_ms.saturating_sub(7 * DAY_MS), now_ms)
            }
        }
        AnalyticsTimePreset::Today => {
            let start_ms = local_date_start_ms_ago(now, 0, now_ms.saturating_sub(DAY_MS));
            (start_ms.min(now_ms), now_ms)
        }
        AnalyticsTimePreset::Days7 => (now_ms.saturating_sub(7 * DAY_MS), now_ms),
        AnalyticsTimePreset::Days30 => (now_ms.saturating_sub(30 * DAY_MS), now_ms),
        AnalyticsTimePreset::Days90 => (now_ms.saturating_sub(90 * DAY_MS), now_ms),
        AnalyticsTimePreset::Days365 => (now_ms.saturating_sub(365 * DAY_MS), now_ms),
        AnalyticsTimePreset::Custom => {
            let a = query
                .custom_start_ms
                .unwrap_or_else(|| now_ms.saturating_sub(7 * DAY_MS));
            let b = query.custom_end_ms.unwrap_or(now_ms);
            if a <= b {
                (a, b)
            } else {
                (b, a)
            }
        }
    }
}

fn find_cycle_window_start_ms(
    query: &TokenAnalyticsQuery,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    storage: &Storage,
    registry: &ProviderRegistry,
    period_range: std::ops::RangeInclusive<u64>,
    now_ms: i64,
) -> Option<i64> {
    find_cycle_window_bounds_ms(
        query,
        usage_providers,
        storage,
        registry,
        period_range,
        now_ms,
    )
    .map(|(start_ms, _)| start_ms)
}

fn find_cycle_window_bounds_ms(
    query: &TokenAnalyticsQuery,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    storage: &Storage,
    registry: &ProviderRegistry,
    period_range: std::ops::RangeInclusive<u64>,
    now_ms: i64,
) -> Option<(i64, i64)> {
    let mut candidate_ids = Vec::<(String, bool)>::new();
    let mut seen = HashSet::<String>::new();

    for (id, state) in usage_providers {
        if seen.insert(id.clone()) {
            candidate_ids.push((id.clone(), state.active_account));
        }
    }
    for def in &registry.catalog().providers {
        if seen.insert(def.id.clone()) {
            let active = registry
                .runtime(&def.id)
                .is_some_and(|rt| rt.is_active_account());
            candidate_ids.push((def.id.clone(), active));
        }
    }

    let account_set: HashSet<&str> = query
        .account_ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.ends_with("::unattributed"))
        .collect();
    let family_set: HashSet<&str> = query.families.iter().map(String::as_str).collect();

    candidate_ids.retain(|(id, _)| {
        if !account_set.is_empty() {
            account_set.contains(id.as_str())
        } else if !family_set.is_empty() {
            family_set.contains(provider_family(id))
        } else {
            true
        }
    });

    candidate_ids.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    for (provider_id, _) in candidate_ids {
        let Some(snapshot) =
            resolve_account_snapshot(&provider_id, usage_providers, storage, registry)
        else {
            continue;
        };
        for quota in &snapshot.quotas {
            if !period_range.contains(&quota.period_seconds) {
                continue;
            }
            let Some(resets_at) = quota.resets_at else {
                continue;
            };
            let resets_at_ms = resets_at.timestamp_millis();
            let period_ms = (quota.period_seconds as i64).saturating_mul(1_000);
            let start_ms = resets_at_ms.saturating_sub(period_ms);
            if resets_at_ms > now_ms.saturating_sub(60_000) && start_ms <= now_ms {
                return Some((start_ms, resets_at_ms));
            }
        }
    }
    None
}

fn local_naive_to_ms(naive: chrono::NaiveDateTime, fallback_ms: i64) -> i64 {
    Local
        .from_local_datetime(&naive)
        .earliest()
        .or_else(|| Local.from_local_datetime(&naive).latest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(fallback_ms)
}

fn local_date_from_ms(ts_ms: i64, fallback: chrono::NaiveDate) -> chrono::NaiveDate {
    DateTime::from_timestamp_millis(ts_ms)
        .map(|dt| dt.with_timezone(&Local).date_naive())
        .unwrap_or(fallback)
}

fn format_local_hm(ts_ms: i64) -> String {
    DateTime::from_timestamp_millis(ts_ms)
        .map(|dt| {
            let l = dt.with_timezone(&Local);
            format!("{:02}:{:02}", l.hour(), l.minute())
        })
        .unwrap_or_default()
}

fn month_short_en(month: u32) -> &'static str {
    match month {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "",
    }
}

#[derive(Clone, Copy)]
enum TrendBucketKind {
    Min15,
    Today24h,
    Hour1Span,
    Hour6,
    Day1,
    Week7,
    Month1,
}

#[allow(clippy::too_many_arguments)]
fn build_trend_series(
    query: &TokenAnalyticsQuery,
    usage_providers: &BTreeMap<String, ProviderViewState>,
    storage: &Storage,
    registry: &ProviderRegistry,
    window_start_ms: i64,
    window_end_ms: i64,
    now: DateTime<Utc>,
    zh: bool,
    filtered: &[&ResolvedUsageEvent],
) -> Vec<TokenTrendPoint> {
    let now_ms = now.timestamp_millis();
    let today = now.with_timezone(&Local).date_naive();

    let (kind, span_start_ms, span_end_ms, span_end_exclusive) = match query.preset {
        AnalyticsTimePreset::Current5h => {
            if let Some((cycle_start, cycle_end)) = find_cycle_window_bounds_ms(
                query,
                usage_providers,
                storage,
                registry,
                14_400..=21_600,
                now_ms,
            ) {
                let eff_end = cycle_end.max(cycle_start + MINUTE_15_MS);
                (
                    TrendBucketKind::Min15,
                    cycle_start,
                    eff_end,
                    eff_end > window_end_ms,
                )
            } else {
                (
                    TrendBucketKind::Min15,
                    window_start_ms,
                    window_end_ms,
                    false,
                )
            }
        }
        AnalyticsTimePreset::Today => (
            TrendBucketKind::Today24h,
            window_start_ms,
            window_end_ms,
            false,
        ),
        AnalyticsTimePreset::Current7d => {
            if let Some((cycle_start, cycle_end)) = find_cycle_window_bounds_ms(
                query,
                usage_providers,
                storage,
                registry,
                500_000..=700_000,
                now_ms,
            ) {
                let eff_end = cycle_end.max(window_end_ms);
                (
                    TrendBucketKind::Hour6,
                    cycle_start,
                    eff_end,
                    eff_end > window_end_ms,
                )
            } else {
                (
                    TrendBucketKind::Hour6,
                    window_start_ms,
                    window_end_ms,
                    false,
                )
            }
        }
        AnalyticsTimePreset::Days7 => (
            TrendBucketKind::Hour6,
            window_start_ms,
            window_end_ms,
            false,
        ),
        AnalyticsTimePreset::Days30 => {
            (TrendBucketKind::Day1, window_start_ms, window_end_ms, false)
        }
        AnalyticsTimePreset::Days90 => (
            TrendBucketKind::Week7,
            window_start_ms,
            window_end_ms,
            false,
        ),
        AnalyticsTimePreset::Days365 => (
            TrendBucketKind::Month1,
            window_start_ms,
            window_end_ms,
            false,
        ),
        AnalyticsTimePreset::Custom => {
            let span = window_end_ms.saturating_sub(window_start_ms);
            let k = if span <= 8 * HOUR_MS {
                TrendBucketKind::Min15
            } else if span <= 48 * HOUR_MS {
                TrendBucketKind::Hour1Span
            } else if span <= 10 * DAY_MS {
                TrendBucketKind::Hour6
            } else if span <= 45 * DAY_MS {
                TrendBucketKind::Day1
            } else if span <= 180 * DAY_MS {
                TrendBucketKind::Week7
            } else {
                TrendBucketKind::Month1
            };
            (k, window_start_ms, window_end_ms, false)
        }
    };

    let last_inclusive_ms = if span_end_exclusive {
        span_end_ms.saturating_sub(1)
    } else {
        span_end_ms
    }
    .max(span_start_ms);

    let mut slots = Vec::<TokenTrendPoint>::new();

    match kind {
        TrendBucketKind::Min15 => {
            let first_ms = span_start_ms.div_euclid(MINUTE_15_MS) * MINUTE_15_MS;
            let last_ms = last_inclusive_ms.div_euclid(MINUTE_15_MS) * MINUTE_15_MS;
            let mut cur = first_ms;
            let mut guard = 0usize;
            while cur <= last_ms && guard < 64 {
                let end_label = format_local_hm(cur.saturating_add(MINUTE_15_MS));
                let start_label = format_local_hm(cur);
                slots.push(TokenTrendPoint {
                    bucket_start_ms: cur,
                    label: format!("{start_label}–{end_label}"),
                    is_future: cur > now_ms,
                    ..TokenTrendPoint::default()
                });
                cur = cur.saturating_add(MINUTE_15_MS);
                guard += 1;
            }
            let len = slots.len();
            let step = (len / 5).max(1);
            for (i, slot) in slots.iter_mut().enumerate() {
                let is_last = i + 1 == len;
                let far_from_last = len.saturating_sub(1).saturating_sub(i) >= (step / 2).max(1);
                if is_last || (i % step == 0 && far_from_last) {
                    slot.short_label = format_local_hm(slot.bucket_start_ms);
                }
            }
        }
        TrendBucketKind::Today24h => {
            for hour in 0..24_u32 {
                let fallback = window_start_ms.saturating_add(i64::from(hour) * HOUR_MS);
                let start_ms = today
                    .and_hms_opt(hour, 0, 0)
                    .map(|n| local_naive_to_ms(n, fallback))
                    .unwrap_or(fallback);
                let short_label = if matches!(hour, 0 | 6 | 12 | 18 | 23) {
                    format!("{hour:02}:00")
                } else {
                    String::new()
                };
                slots.push(TokenTrendPoint {
                    bucket_start_ms: start_ms,
                    label: format!("{hour:02}:00–{:02}:00", hour + 1),
                    short_label,
                    is_future: start_ms > now_ms,
                    ..TokenTrendPoint::default()
                });
            }
        }
        TrendBucketKind::Hour1Span => {
            let first_ms = span_start_ms.div_euclid(HOUR_MS) * HOUR_MS;
            let last_ms = last_inclusive_ms.div_euclid(HOUR_MS) * HOUR_MS;
            let mut cur = first_ms;
            let mut guard = 0usize;
            while cur <= last_ms && guard < 72 {
                let (_, lbl) = local_hour_bucket(cur);
                slots.push(TokenTrendPoint {
                    bucket_start_ms: cur,
                    label: lbl,
                    is_future: cur > now_ms,
                    ..TokenTrendPoint::default()
                });
                cur = cur.saturating_add(HOUR_MS);
                guard += 1;
            }
            let len = slots.len();
            let step = (len / 5).max(1);
            for (i, slot) in slots.iter_mut().enumerate() {
                let is_last = i + 1 == len;
                let far_from_last = len.saturating_sub(1).saturating_sub(i) >= (step / 2).max(1);
                if is_last || (i % step == 0 && far_from_last) {
                    slot.short_label = format_local_hm(slot.bucket_start_ms);
                }
            }
        }
        TrendBucketKind::Hour6 => {
            let start_dt =
                DateTime::from_timestamp_millis(span_start_ms).map(|d| d.with_timezone(&Local));
            let mut cur_date = start_dt.map(|d| d.date_naive()).unwrap_or(today);
            let mut block_hour = start_dt.map(|d| (d.hour() / 6) * 6).unwrap_or(0);
            let last_target = last_inclusive_ms;
            let mut midnight_indices = Vec::<(usize, String)>::new();
            let mut guard = 0usize;
            while guard < 64 {
                let fallback = span_start_ms.saturating_add((guard as i64) * 6 * HOUR_MS);
                let start_ms = cur_date
                    .and_hms_opt(block_hour, 0, 0)
                    .map(|n| local_naive_to_ms(n, fallback))
                    .unwrap_or(fallback);
                if guard > 0 && start_ms > last_target {
                    break;
                }
                let md = format!("{:02}/{:02}", cur_date.month(), cur_date.day());
                if block_hour == 0 {
                    midnight_indices.push((slots.len(), md.clone()));
                }
                slots.push(TokenTrendPoint {
                    bucket_start_ms: if guard == 0 {
                        start_ms.min(span_start_ms)
                    } else {
                        start_ms
                    },
                    label: format!("{md} {block_hour:02}:00–{:02}:00", block_hour + 6),
                    is_future: start_ms > now_ms,
                    ..TokenTrendPoint::default()
                });
                if block_hour >= 18 {
                    block_hour = 0;
                    let Some(next_date) = cur_date.succ_opt() else {
                        break;
                    };
                    cur_date = next_date;
                } else {
                    block_hour += 6;
                }
                guard += 1;
            }
            if midnight_indices.is_empty() {
                if let Some(first) = slots.first_mut() {
                    first.short_label = format_local_hm(first.bucket_start_ms);
                }
            } else {
                let stride = if midnight_indices.len() <= 8 { 1 } else { 2 };
                for (m_pos, (slot_idx, md)) in midnight_indices.iter().enumerate() {
                    if m_pos % stride == 0 || m_pos + 1 == midnight_indices.len() {
                        slots[*slot_idx].short_label = md.clone();
                    }
                }
            }
        }
        TrendBucketKind::Day1 => {
            let start_date = local_date_from_ms(span_start_ms, today);
            let end_date = local_date_from_ms(span_end_ms, today).max(start_date);
            let mut cur_date = start_date;
            let mut guard = 0usize;
            while cur_date <= end_date && guard < 64 {
                let fallback = span_start_ms.saturating_add((guard as i64) * DAY_MS);
                let start_ms = cur_date
                    .and_hms_opt(0, 0, 0)
                    .map(|n| local_naive_to_ms(n, fallback))
                    .unwrap_or(fallback);
                slots.push(TokenTrendPoint {
                    bucket_start_ms: if guard == 0 {
                        start_ms.min(span_start_ms)
                    } else {
                        start_ms
                    },
                    label: cur_date.format("%Y-%m-%d").to_string(),
                    is_future: start_ms > now_ms,
                    ..TokenTrendPoint::default()
                });
                let Some(next) = cur_date.succ_opt() else {
                    break;
                };
                cur_date = next;
                guard += 1;
            }
            let len = slots.len();
            let step = (len.saturating_sub(1) / 5).max(1);
            for (i, slot) in slots.iter_mut().enumerate() {
                let is_last = i + 1 == len;
                let far_from_last = len.saturating_sub(1).saturating_sub(i) >= (step / 2).max(1);
                if is_last || (i % step == 0 && far_from_last) {
                    let d = local_date_from_ms(slot.bucket_start_ms.max(span_start_ms), today);
                    slot.short_label = format!("{:02}/{:02}", d.month(), d.day());
                }
            }
        }
        TrendBucketKind::Week7 => {
            let start_date = local_date_from_ms(span_start_ms, today);
            let end_date = local_date_from_ms(span_end_ms, today).max(start_date);
            let num_weeks = if matches!(query.preset, AnalyticsTimePreset::Days90) {
                13usize
            } else {
                (((end_date - start_date).num_days().max(0) as usize) / 7 + 1).clamp(2, 26)
            };
            for k in 0..num_weeks {
                let weeks_from_end = (num_weeks - 1 - k) as u64;
                let w_end = end_date
                    .checked_sub_days(Days::new(weeks_from_end * 7))
                    .unwrap_or(end_date);
                let w_start = w_end.checked_sub_days(Days::new(6)).unwrap_or(w_end);
                let fallback = span_start_ms.saturating_add((k as i64) * 7 * DAY_MS);
                let raw_start_ms = w_start
                    .and_hms_opt(0, 0, 0)
                    .map(|n| local_naive_to_ms(n, fallback))
                    .unwrap_or(fallback);
                let is_last = k + 1 == num_weeks;
                let far_from_last = num_weeks.saturating_sub(1).saturating_sub(k) >= 2;
                let short_label = if is_last || (k % 2 == 0 && far_from_last) {
                    format!("{:02}/{:02}", w_end.month(), w_end.day())
                } else {
                    String::new()
                };
                slots.push(TokenTrendPoint {
                    bucket_start_ms: if k == 0 {
                        raw_start_ms.min(span_start_ms)
                    } else {
                        raw_start_ms
                    },
                    label: format!(
                        "{:02}/{:02} – {:02}/{:02}",
                        w_start.month(),
                        w_start.day(),
                        w_end.month(),
                        w_end.day()
                    ),
                    short_label,
                    is_future: raw_start_ms > now_ms,
                    ..TokenTrendPoint::default()
                });
            }
        }
        TrendBucketKind::Month1 => {
            let start_date = local_date_from_ms(span_start_ms, today);
            let end_date = local_date_from_ms(span_end_ms, today).max(start_date);
            let mut y = start_date.year();
            let mut m = start_date.month();
            let end_ym = (end_date.year(), end_date.month());
            let mut ym_list = Vec::<(i32, u32)>::new();
            let mut guard = 0usize;
            while (y, m) <= end_ym && guard < 36 {
                ym_list.push((y, m));
                if m == 12 {
                    y += 1;
                    m = 1;
                } else {
                    m += 1;
                }
                guard += 1;
            }
            let len = ym_list.len();
            let stride = if len <= 8 { 1 } else { 2 };
            for (k, &(cy, cm)) in ym_list.iter().enumerate() {
                let first_day = chrono::NaiveDate::from_ymd_opt(cy, cm, 1).unwrap_or(start_date);
                let fallback = span_start_ms.saturating_add((k as i64) * 30 * DAY_MS);
                let raw_start_ms = first_day
                    .and_hms_opt(0, 0, 0)
                    .map(|n| local_naive_to_ms(n, fallback))
                    .unwrap_or(fallback);
                let is_last = k + 1 == len;
                let far_from_last = stride == 1 || len.saturating_sub(1).saturating_sub(k) >= 2;
                let short_label = if is_last || (k % stride == 0 && far_from_last) {
                    if k == 0 && cy != end_date.year() {
                        format!("{:02}/{cm:02}", cy.rem_euclid(100))
                    } else if zh {
                        format!("{cm}月")
                    } else {
                        month_short_en(cm).to_owned()
                    }
                } else {
                    String::new()
                };
                slots.push(TokenTrendPoint {
                    bucket_start_ms: if k == 0 {
                        raw_start_ms.min(span_start_ms)
                    } else {
                        raw_start_ms
                    },
                    label: format!("{cy:04}-{cm:02}"),
                    short_label,
                    is_future: raw_start_ms > now_ms,
                    ..TokenTrendPoint::default()
                });
            }
        }
    }

    if !slots.is_empty() {
        let last_non_future = slots.iter().rposition(|s| !s.is_future).unwrap_or(0);
        for event in filtered {
            let idx = slots
                .partition_point(|s| s.bucket_start_ms <= event.timestamp_ms)
                .saturating_sub(1)
                .min(last_non_future);
            accumulate_trend(&mut slots[idx], event);
        }
        for slot in &mut slots {
            slot.by_family.sort_by(|a, b| a.family_id.cmp(&b.family_id));
        }
    }

    slots
}

fn local_hour_bucket(timestamp_ms: i64) -> (i64, String) {
    let Some(utc_dt) = DateTime::from_timestamp_millis(timestamp_ms) else {
        let fallback = timestamp_ms.div_euclid(HOUR_MS) * HOUR_MS;
        return (fallback, String::new());
    };
    let local_dt = utc_dt.with_timezone(&Local);
    let label = format!(
        "{:02}-{:02} {:02}:00",
        local_dt.month(),
        local_dt.day(),
        local_dt.hour()
    );
    let bucket_start_ms = local_dt
        .date_naive()
        .and_hms_opt(local_dt.hour(), 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| timestamp_ms.div_euclid(HOUR_MS) * HOUR_MS);
    (bucket_start_ms, label)
}

fn local_day_bucket(timestamp_ms: i64) -> (i64, String) {
    let Some(utc_dt) = DateTime::from_timestamp_millis(timestamp_ms) else {
        let fallback = timestamp_ms.div_euclid(DAY_MS) * DAY_MS;
        return (fallback, String::new());
    };
    let local_dt = utc_dt.with_timezone(&Local);
    let date = local_dt.date_naive();
    let label = date.format("%Y-%m-%d").to_string();
    let bucket_start_ms = date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|| timestamp_ms.div_euclid(DAY_MS) * DAY_MS);
    (bucket_start_ms, label)
}

fn accumulate_trend(point: &mut TokenTrendPoint, event: &ResolvedUsageEvent) {
    point.uncached_input_tokens = point
        .uncached_input_tokens
        .saturating_add(event.uncached_input_tokens);
    point.cache_write_tokens = point
        .cache_write_tokens
        .saturating_add(event.cache_write_tokens);
    point.cache_read_tokens = point
        .cache_read_tokens
        .saturating_add(event.cache_read_tokens);
    point.output_tokens = point.output_tokens.saturating_add(event.output_tokens);
    point.reasoning_tokens = point
        .reasoning_tokens
        .saturating_add(event.reasoning_tokens);
    point.total_tokens = point.total_tokens.saturating_add(event.total_tokens());
    point.turn_count = point.turn_count.saturating_add(event.turn_count);
    point.estimated_cost_usd += event.estimated_cost_usd;
    if let Some(slice) = point
        .by_family
        .iter_mut()
        .find(|s| s.family_id == event.family_id)
    {
        slice.total_tokens = slice.total_tokens.saturating_add(event.total_tokens());
        slice.estimated_cost_usd += event.estimated_cost_usd;
    } else {
        point.by_family.push(FamilyTrendSlice {
            family_id: event.family_id.clone(),
            total_tokens: event.total_tokens(),
            estimated_cost_usd: event.estimated_cost_usd,
        });
    }
}

#[derive(Default)]
struct AccountAccum {
    account_id: String,
    family_id: String,
    is_unattributed: bool,
    uncached_input_tokens: u64,
    cache_write_tokens: u64,
    cache_read_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
    turn_count: u64,
    estimated_cost_usd: f64,
}

impl AccountAccum {
    fn add(&mut self, event: &ResolvedUsageEvent) {
        self.uncached_input_tokens = self
            .uncached_input_tokens
            .saturating_add(event.uncached_input_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(event.cache_write_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(event.cache_read_tokens);
        self.output_tokens = self.output_tokens.saturating_add(event.output_tokens);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(event.reasoning_tokens);
        self.turn_count = self.turn_count.saturating_add(event.turn_count);
        self.estimated_cost_usd += event.estimated_cost_usd;
    }

    fn prompt_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens)
    }
}

#[derive(Default)]
struct ModelAccum {
    uncached_input_tokens: u64,
    cache_write_tokens: u64,
    cache_read_tokens: u64,
    output_tokens: u64,
    reasoning_tokens: u64,
    turn_count: u64,
    estimated_cost_usd: f64,
}

impl ModelAccum {
    fn add(&mut self, event: &ResolvedUsageEvent) {
        self.uncached_input_tokens = self
            .uncached_input_tokens
            .saturating_add(event.uncached_input_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(event.cache_write_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(event.cache_read_tokens);
        self.output_tokens = self.output_tokens.saturating_add(event.output_tokens);
        self.reasoning_tokens = self.reasoning_tokens.saturating_add(event.reasoning_tokens);
        self.turn_count = self.turn_count.saturating_add(event.turn_count);
        self.estimated_cost_usd += event.estimated_cost_usd;
    }

    fn prompt_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens)
    }
}
