use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use chrono::{DateTime, Utc};
use rusqlite::{params, OptionalExtension};

use crate::{
    analytics::{
        collector::{GRANULARITY_DAY, GRANULARITY_INFERRED, TRACK_ISOLATED},
        ledger::{
            event_local_day_bounds_ms, load_resolved_usage_events, resolve_account_display_name,
            resolve_account_snapshot, ResolvedUsageEvent,
        },
        models::{
            CapacityAnalyticsQuery, CapacityAnalyticsResult, CapacityConfidence,
            CapacityEstimateSample, CapacityPoolSummary,
        },
        timeline::{
            has_timeline_gap_in_window, is_shared_log_multi_account_family,
            load_timeline_by_family, TimelineSegment,
        },
    },
    i18n,
    models::{AppSettings, ProviderSnapshot, QuotaFormat},
    providers::{provider_family, ProviderRegistry},
    service::ProviderService,
    storage::{Storage, StorageError},
};

const DAY_MS: i64 = 86_400_000;
const RESETS_JITTER_SECONDS: i64 = 300;
const RESET_PASS_GRACE_MS: i64 = 60_000;

#[derive(Debug, Clone)]
pub struct QuotaObservationRow {
    pub observed_at_ms: i64,
    pub provider_id: String,
    pub family_id: String,
    pub quota_id: String,
    pub quota_label: String,
    pub plan: Option<String>,
    pub used_percent: f64,
    pub resets_at: Option<String>,
    pub period_seconds: u64,
}

pub fn record_snapshot_observations(
    storage: &Storage,
    provider_id: &str,
    identity_key: Option<&str>,
    snapshot: &ProviderSnapshot,
) -> Result<(), StorageError> {
    let percent_quotas = snapshot
        .quotas
        .iter()
        .filter(|q| q.format == QuotaFormat::Percent && !q.estimated && q.used_percent.is_finite())
        .collect::<Vec<_>>();
    if percent_quotas.is_empty() {
        return Ok(());
    }

    let observed_at_ms = snapshot.refreshed_at.timestamp_millis();
    let family_id = provider_family(provider_id);

    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        let cleared_before_ms: Option<i64> = tx
            .query_row(
                "SELECT int_value FROM analytics_meta WHERE key = 'cleared_before_ms'",
                [],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()?
            .flatten();

        if cleared_before_ms.is_some_and(|cut| observed_at_ms <= cut) {
            return Ok(());
        }
        let min_obs_exclusive = cleared_before_ms.unwrap_or(i64::MIN);

        {
            let mut select_prev = tx.prepare(
                "SELECT used_percent, resets_at
                 FROM quota_observations
                 WHERE provider_id = ?1 AND quota_id = ?2 AND observed_at_ms > ?3
                 ORDER BY observed_at_ms DESC, id DESC
                 LIMIT 1",
            )?;
            let mut insert_obs = tx.prepare(
                "INSERT INTO quota_observations (
                   observed_at_ms, provider_id, identity_key, family_id,
                   quota_id, quota_label, plan, used_percent, resets_at, period_seconds
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;

            for quota in percent_quotas {
                let resets_at_str = quota.resets_at.map(|dt| dt.to_rfc3339());
                let prev: Option<(f64, Option<String>)> = match select_prev
                    .query_row(params![provider_id, quota.id, min_obs_exclusive], |row| {
                        Ok((row.get(0)?, row.get(1)?))
                    }) {
                    Ok(found) => Some(found),
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(err) => return Err(StorageError::from(err)),
                };

                let should_record = match prev {
                    None => true,
                    Some((prev_pct, prev_resets)) => {
                        (prev_pct - quota.used_percent).abs() >= 0.01
                            || resets_at_differs_over_jitter(
                                prev_resets.as_deref(),
                                resets_at_str.as_deref(),
                            )
                    }
                };

                if should_record {
                    insert_obs.execute(params![
                        observed_at_ms,
                        provider_id,
                        identity_key,
                        family_id,
                        quota.id,
                        quota.label,
                        snapshot.plan,
                        quota.used_percent,
                        resets_at_str,
                        quota.period_seconds as i64,
                    ])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    })
}

fn resets_at_differs_over_jitter(prev: Option<&str>, current: Option<&str>) -> bool {
    match (prev, current) {
        (None, None) => false,
        (Some(_), None) | (None, Some(_)) => true,
        (Some(a), Some(b)) => match (parse_rfc3339_secs(Some(a)), parse_rfc3339_secs(Some(b))) {
            (Some(ta), Some(tb)) => (ta - tb).abs() > RESETS_JITTER_SECONDS,
            _ => a != b,
        },
    }
}

fn parse_rfc3339_secs(raw: Option<&str>) -> Option<i64> {
    let text = raw?.trim();
    if text.is_empty() {
        return None;
    }
    DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|dt| dt.timestamp())
}

pub fn execute_capacity_analytics_query(
    query: &CapacityAnalyticsQuery,
    storage: &Storage,
    registry: &ProviderRegistry,
    service: &ProviderService,
    settings: &AppSettings,
    now: DateTime<Utc>,
) -> Result<CapacityAnalyticsResult, StorageError> {
    let now_ms = now.timestamp_millis();
    let zh = i18n::is_zh(settings.language);
    let usage_providers = service.state().providers;

    let cleared_before_ms = super::schema::load_cleared_before_ms(storage)?;
    let retention_cutoff_ms = (settings.analytics_retention_days > 0).then(|| {
        now_ms.saturating_sub(i64::from(settings.analytics_retention_days).saturating_mul(DAY_MS))
    });
    let all_events =
        load_resolved_usage_events(storage, registry, settings.analytics_retention_days, now_ms)?;
    let timeline_by_family = load_timeline_by_family(storage)?;
    let observations = load_quota_observations(storage, settings.analytics_retention_days, now_ms)?;

    let mut obs_by_pool = BTreeMap::<(String, String), Vec<QuotaObservationRow>>::new();
    for obs in observations {
        obs_by_pool
            .entry((obs.provider_id.clone(), obs.quota_id.clone()))
            .or_default()
            .push(obs);
    }

    let mut segments_by_pool = BTreeMap::<(String, String), Vec<Vec<QuotaObservationRow>>>::new();
    for (pool_key, rows) in &obs_by_pool {
        segments_by_pool.insert(pool_key.clone(), split_into_cycle_segments(rows));
    }

    let step_by_group = infer_quantization_steps(&segments_by_pool);

    let family_filter: HashSet<&str> = query.families.iter().map(String::as_str).collect();
    let account_filter: HashSet<&str> = query.account_ids.iter().map(String::as_str).collect();
    let quota_filter: HashSet<&str> = query.quota_ids.iter().map(String::as_str).collect();

    let mut all_pool_keys = BTreeSet::<(String, String)>::new();
    for key in obs_by_pool.keys() {
        all_pool_keys.insert(key.clone());
    }
    for def in &registry.catalog().providers {
        if let Some(snap) = resolve_account_snapshot(&def.id, &usage_providers, storage, registry) {
            for quota in &snap.quotas {
                if quota.format == QuotaFormat::Percent && !quota.estimated {
                    all_pool_keys.insert((def.id.clone(), quota.id.clone()));
                }
            }
        }
    }
    for (id, state) in &usage_providers {
        if let Some(snap) = &state.snapshot {
            for quota in &snap.quotas {
                if quota.format == QuotaFormat::Percent && !quota.estimated {
                    all_pool_keys.insert((id.clone(), quota.id.clone()));
                }
            }
        }
    }

    let mut pools = Vec::new();
    let mut all_samples = Vec::new();

    for (provider_id, quota_id) in all_pool_keys {
        let family_id = provider_family(&provider_id).to_owned();
        if !family_filter.is_empty() && !family_filter.contains(family_id.as_str()) {
            continue;
        }
        if !account_filter.is_empty() && !account_filter.contains(provider_id.as_str()) {
            continue;
        }
        if !quota_filter.is_empty() && !quota_filter.contains(quota_id.as_str()) {
            continue;
        }

        let snapshot = resolve_account_snapshot(&provider_id, &usage_providers, storage, registry);
        let live_quota = snapshot
            .as_ref()
            .and_then(|snap| snap.quotas.iter().find(|q| q.id == quota_id));
        let obs_list = obs_by_pool.get(&(provider_id.clone(), quota_id.clone()));
        let latest_obs = obs_list.and_then(|list| list.last());

        let plan = snapshot
            .as_ref()
            .and_then(|s| s.plan.clone())
            .or_else(|| latest_obs.and_then(|o| o.plan.clone()));
        let quota_label = live_quota
            .map(|q| q.label.clone())
            .or_else(|| latest_obs.map(|o| o.quota_label.clone()))
            .unwrap_or_else(|| quota_id.clone());
        let period_seconds = live_quota
            .map(|q| q.period_seconds)
            .or_else(|| latest_obs.map(|o| o.period_seconds))
            .unwrap_or(0);
        let current_used_percent = live_quota
            .map(|q| q.used_percent)
            .or_else(|| latest_obs.map(|o| o.used_percent));
        let current_resets_at = live_quota
            .and_then(|q| q.resets_at.map(|dt| dt.to_rfc3339()))
            .or_else(|| latest_obs.and_then(|o| o.resets_at.clone()));

        let display_name = resolve_account_display_name(
            &provider_id,
            &family_id,
            false,
            zh,
            settings,
            &usage_providers,
            registry,
        );

        let step_key = (
            family_id.clone(),
            quota_id.clone(),
            normalize_plan_key(plan.as_deref()),
        );
        let pool_step = step_by_group
            .get(&step_key)
            .copied()
            .unwrap_or_else(|| default_family_step(&family_id));

        let mut pool_samples = Vec::<CapacityEstimateSample>::new();
        if let Some(segments) = segments_by_pool.get(&(provider_id.clone(), quota_id.clone())) {
            for (seg_idx, seg) in segments.iter().enumerate() {
                if seg.len() < 2 {
                    continue;
                }
                let first = &seg[0];
                let last = seg.last().expect("segment has >= 2 items");
                let delta_percent = last.used_percent - first.used_percent;
                if delta_percent <= 0.01 {
                    continue;
                }
                let seg_plan = last.plan.clone().or_else(|| plan.clone());
                let seg_step_key = (
                    family_id.clone(),
                    quota_id.clone(),
                    normalize_plan_key(seg_plan.as_deref()),
                );
                let s = step_by_group
                    .get(&seg_step_key)
                    .copied()
                    .unwrap_or(pool_step);
                let seg_resets_at = seg
                    .iter()
                    .rev()
                    .find_map(|o| o.resets_at.clone())
                    .filter(|r| !r.trim().is_empty());
                let endpoints_anchored = parse_rfc3339_secs(first.resets_at.as_deref()).is_some()
                    && parse_rfc3339_secs(last.resets_at.as_deref()).is_some();

                let sample = build_estimate_sample(
                    seg_idx,
                    &provider_id,
                    &family_id,
                    &display_name,
                    &quota_id,
                    &last.quota_label,
                    seg_plan,
                    seg_resets_at,
                    endpoints_anchored,
                    last.period_seconds,
                    first.observed_at_ms,
                    last.observed_at_ms,
                    first.used_percent,
                    last.used_percent,
                    delta_percent,
                    s,
                    &all_events,
                    &timeline_by_family,
                    registry,
                );
                pool_samples.push(sample);
            }
        }

        pool_samples.sort_by(|a, b| {
            a.window_start_ms
                .cmp(&b.window_start_ms)
                .then_with(|| a.window_end_ms.cmp(&b.window_end_ms))
        });

        let trend_series = pool_samples
            .iter()
            .filter(|s| s.confidence == CapacityConfidence::High)
            .cloned()
            .collect::<Vec<_>>();
        let high_confidence_count = trend_series.len();
        let low_confidence_count = pool_samples.len().saturating_sub(high_confidence_count);

        let median_high_confidence_cap_100_usd =
            median_f64(trend_series.iter().map(|s| s.implied_cap_100_usd));
        let median_high_confidence_cap_100_tokens =
            median_f64(trend_series.iter().map(|s| s.implied_cap_100_tokens));
        let latest_estimate = pool_samples.last().cloned();
        let current_cycle_cost_usd = match current_used_percent {
            Some(pct) if pct <= 0.01 => Some(0.0),
            Some(pct) => segments_by_pool
                .get(&(provider_id.clone(), quota_id.clone()))
                .and_then(|segments| segments.last())
                .and_then(|seg| {
                    let cur_reset_secs = parse_rfc3339_secs(current_resets_at.as_deref())?;
                    let seg_resets_at = seg
                        .iter()
                        .rev()
                        .find_map(|o| o.resets_at.clone())
                        .filter(|r| !r.trim().is_empty())?;
                    let seg_reset_secs = parse_rfc3339_secs(Some(seg_resets_at.as_str()))?;
                    if (seg_reset_secs - cur_reset_secs).abs() > RESETS_JITTER_SECONDS {
                        return None;
                    }
                    let first = seg.first()?;
                    let last = seg.last()?;
                    let cycle_start_ms = (period_seconds > 0)
                        .then(|| cur_reset_secs.saturating_sub(period_seconds as i64) * 1000);
                    let span_start_ms = if first.used_percent <= 0.01 {
                        first.observed_at_ms
                    } else {
                        let cs = cycle_start_ms?;
                        if first.observed_at_ms > cs + 900_000
                            || first.used_percent > pool_step.max(2.0)
                        {
                            return None;
                        }
                        cs.min(first.observed_at_ms)
                    };
                    if (last.used_percent - pct).abs() > 0.5 {
                        return None;
                    }
                    if cleared_before_ms.is_some_and(|clear_ms| clear_ms >= span_start_ms)
                        || retention_cutoff_ms.is_some_and(|cutoff_ms| cutoff_ms > span_start_ms)
                    {
                        return None;
                    }
                    let span_end_ms = snapshot
                        .as_ref()
                        .map(|s| s.refreshed_at.timestamp_millis())
                        .unwrap_or(last.observed_at_ms)
                        .max(last.observed_at_ms);
                    let check = build_estimate_sample(
                        0,
                        &provider_id,
                        &family_id,
                        &display_name,
                        &quota_id,
                        &quota_label,
                        plan.clone(),
                        current_resets_at.clone(),
                        true,
                        period_seconds,
                        span_start_ms,
                        span_end_ms,
                        0.0,
                        pct,
                        pct.max(1.0),
                        pool_step,
                        &all_events,
                        &timeline_by_family,
                        registry,
                    );
                    let has_coverage_defect = check.low_confidence_reasons.iter().any(|reason| {
                        matches!(
                            reason.as_str(),
                            "missing_reset_anchor"
                                | "ambiguous_quota_scope"
                                | "coarse_daily_log"
                                | "inferred_time_span"
                                | "unattributed_gap"
                                | "no_local_usage"
                        )
                    });
                    (!has_coverage_defect).then_some(check.attributed_cost_usd)
                }),
            None => None,
        };

        all_samples.extend(pool_samples);

        pools.push(CapacityPoolSummary {
            provider_id,
            family_id,
            display_name,
            quota_id,
            quota_label,
            plan,
            current_used_percent,
            current_cycle_cost_usd,
            current_resets_at,
            period_seconds,
            quantization_step_percent: pool_step,
            latest_estimate,
            high_confidence_count,
            low_confidence_count,
            median_high_confidence_cap_100_usd,
            median_high_confidence_cap_100_tokens,
            trend_series,
        });
    }

    all_samples.sort_by(|a, b| {
        b.window_end_ms
            .cmp(&a.window_end_ms)
            .then_with(|| a.provider_id.cmp(&b.provider_id))
            .then_with(|| a.quota_id.cmp(&b.quota_id))
    });

    Ok(CapacityAnalyticsResult {
        pools,
        samples: all_samples,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_estimate_sample(
    seg_idx: usize,
    provider_id: &str,
    family_id: &str,
    display_name: &str,
    quota_id: &str,
    quota_label: &str,
    plan: Option<String>,
    cycle_resets_at: Option<String>,
    endpoints_anchored: bool,
    period_seconds: u64,
    window_start_ms: i64,
    window_end_ms: i64,
    start_percent: f64,
    end_percent: f64,
    delta_percent: f64,
    quantization_step_percent: f64,
    all_events: &[ResolvedUsageEvent],
    timeline_by_family: &HashMap<String, Vec<TimelineSegment>>,
    registry: &ProviderRegistry,
) -> CapacityEstimateSample {
    let scan_from_ms = window_start_ms.saturating_sub(2 * DAY_MS);
    let start_idx = all_events.partition_point(|e| e.timestamp_ms < scan_from_ms);
    let end_idx = all_events.partition_point(|e| e.timestamp_ms <= window_end_ms);

    let mut attributed_cost_usd = 0.0_f64;
    let mut attributed_tokens = 0_u64;
    let mut unattributed_tokens_in_window = 0_u64;
    let mut saw_isolated_event = false;
    let mut saw_shared_event = false;
    let mut saw_ambiguous_scope =
        quota_matches_pool(family_id, quota_id, quota_label, "", "").is_none();
    let mut saw_coarse_daily_overlap = false;
    let mut saw_inferred_time_span = false;

    for ev in &all_events[start_idx..end_idx] {
        if ev.time_granularity == GRANULARITY_DAY {
            let (day_start_ms, day_end_ms) = event_local_day_bounds_ms(ev.timestamp_ms);
            let effective_start_ms = ev.span_start_ms.unwrap_or(day_start_ms).max(day_start_ms);
            let overlaps = effective_start_ms <= window_end_ms && day_end_ms >= window_start_ms;
            if !overlaps {
                continue;
            }
            let full_span_covered =
                window_start_ms <= effective_start_ms && window_end_ms >= day_end_ms;
            if ev.is_unattributed && ev.family_id == family_id {
                let scope_match =
                    quota_matches_pool(family_id, quota_id, quota_label, &ev.quota_pool, &ev.model);
                if scope_match.is_none() {
                    saw_ambiguous_scope = true;
                }
                if scope_match != Some(false) {
                    if full_span_covered {
                        unattributed_tokens_in_window =
                            unattributed_tokens_in_window.saturating_add(ev.total_tokens());
                    } else {
                        saw_coarse_daily_overlap = true;
                    }
                }
                continue;
            }
            if !ev.is_unattributed && ev.resolved_account_id == provider_id {
                match quota_matches_pool(
                    family_id,
                    quota_id,
                    quota_label,
                    &ev.quota_pool,
                    &ev.model,
                ) {
                    Some(true) => {
                        if full_span_covered {
                            attributed_cost_usd += ev.estimated_cost_usd;
                            attributed_tokens = attributed_tokens.saturating_add(ev.total_tokens());
                            if ev.source_track == TRACK_ISOLATED {
                                saw_isolated_event = true;
                            } else {
                                saw_shared_event = true;
                            }
                        } else {
                            saw_coarse_daily_overlap = true;
                        }
                    }
                    Some(false) => {}
                    None => {
                        saw_ambiguous_scope = true;
                    }
                }
            }
            continue;
        }

        if ev.timestamp_ms < window_start_ms || ev.timestamp_ms > window_end_ms {
            continue;
        }

        if ev.is_unattributed && ev.family_id == family_id {
            let scope_match =
                quota_matches_pool(family_id, quota_id, quota_label, &ev.quota_pool, &ev.model);
            if scope_match.is_none() {
                saw_ambiguous_scope = true;
            }
            if scope_match != Some(false) {
                unattributed_tokens_in_window =
                    unattributed_tokens_in_window.saturating_add(ev.total_tokens());
                if ev.time_granularity == GRANULARITY_INFERRED
                    && ev.span_start_ms.unwrap_or(ev.timestamp_ms) < window_start_ms
                {
                    saw_inferred_time_span = true;
                }
            }
            continue;
        }
        if !ev.is_unattributed && ev.resolved_account_id == provider_id {
            match quota_matches_pool(family_id, quota_id, quota_label, &ev.quota_pool, &ev.model) {
                Some(true) => {
                    attributed_cost_usd += ev.estimated_cost_usd;
                    attributed_tokens = attributed_tokens.saturating_add(ev.total_tokens());
                    if ev.source_track == TRACK_ISOLATED {
                        saw_isolated_event = true;
                    } else {
                        saw_shared_event = true;
                    }
                    if ev.time_granularity == GRANULARITY_INFERRED
                        && ev.span_start_ms.unwrap_or(ev.timestamp_ms) < window_start_ms
                    {
                        saw_inferred_time_span = true;
                    }
                }
                Some(false) => {}
                None => {
                    saw_ambiguous_scope = true;
                }
            }
        }
    }

    for ev in &all_events[end_idx..] {
        if ev.time_granularity != GRANULARITY_INFERRED {
            continue;
        }
        let span_start = ev.span_start_ms.unwrap_or(ev.timestamp_ms);
        if span_start > window_end_ms {
            continue;
        }
        let relevant = if ev.is_unattributed {
            ev.family_id == family_id
                && quota_matches_pool(family_id, quota_id, quota_label, &ev.quota_pool, &ev.model)
                    != Some(false)
        } else {
            ev.resolved_account_id == provider_id
                && quota_matches_pool(family_id, quota_id, quota_label, &ev.quota_pool, &ev.model)
                    == Some(true)
        };
        if relevant {
            saw_inferred_time_span = true;
            break;
        }
    }

    let s = quantization_step_percent.max(1.0);
    let implied_cap_100_usd = (100.0 * attributed_cost_usd) / delta_percent;
    let denom_min = (delta_percent + s).min(100.0);
    let lower_bound_cap_100_usd = (100.0 * attributed_cost_usd) / denom_min;
    let upper_bound_cap_100_usd =
        (delta_percent > s).then(|| (100.0 * attributed_cost_usd) / (delta_percent - s));

    let tokens_f = attributed_tokens as f64;
    let implied_cap_100_tokens = (100.0 * tokens_f) / delta_percent;
    let lower_bound_cap_100_tokens = (100.0 * tokens_f) / denom_min;
    let upper_bound_cap_100_tokens =
        (delta_percent > s).then(|| (100.0 * tokens_f) / (delta_percent - s));

    let mut low_confidence_reasons = Vec::<String>::new();
    if delta_percent < 20.0 {
        low_confidence_reasons.push("delta_under_20pct".to_owned());
    }
    if delta_percent <= s {
        low_confidence_reasons.push("single_quantization_step".to_owned());
    }
    if !endpoints_anchored
        || cycle_resets_at
            .as_deref()
            .and_then(|r| parse_rfc3339_secs(Some(r)))
            .is_none()
    {
        low_confidence_reasons.push("missing_reset_anchor".to_owned());
    }
    if saw_ambiguous_scope {
        low_confidence_reasons.push("ambiguous_quota_scope".to_owned());
    }
    if saw_coarse_daily_overlap {
        low_confidence_reasons.push("coarse_daily_log".to_owned());
    }
    if saw_inferred_time_span {
        low_confidence_reasons.push("inferred_time_span".to_owned());
    }

    let family_segments = timeline_by_family
        .get(family_id)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let uses_shared_timeline = account_uses_shared_timeline(
        provider_id,
        family_id,
        family_segments,
        registry,
        saw_isolated_event,
        saw_shared_event,
    );
    let timeline_gap = uses_shared_timeline
        && has_timeline_gap_in_window(family_segments, window_start_ms, window_end_ms);

    if unattributed_tokens_in_window > 0 || timeline_gap {
        low_confidence_reasons.push("unattributed_gap".to_owned());
    }
    if attributed_cost_usd <= 0.0 {
        low_confidence_reasons.push("no_local_usage".to_owned());
    }

    let confidence = if low_confidence_reasons.is_empty() {
        CapacityConfidence::High
    } else {
        CapacityConfidence::Low
    };

    CapacityEstimateSample {
        id: format!("{provider_id}:{quota_id}:{window_start_ms}:{seg_idx}"),
        provider_id: provider_id.to_owned(),
        family_id: family_id.to_owned(),
        display_name: display_name.to_owned(),
        quota_id: quota_id.to_owned(),
        quota_label: quota_label.to_owned(),
        plan,
        cycle_resets_at,
        period_seconds,
        window_start_ms,
        window_end_ms,
        start_percent,
        end_percent,
        delta_percent,
        quantization_step_percent: s,
        attributed_cost_usd,
        attributed_tokens,
        unattributed_tokens_in_window,
        implied_cap_100_usd,
        lower_bound_cap_100_usd,
        upper_bound_cap_100_usd,
        implied_cap_100_tokens,
        lower_bound_cap_100_tokens,
        upper_bound_cap_100_tokens,
        confidence,
        low_confidence_reasons,
    }
}

fn account_uses_shared_timeline(
    provider_id: &str,
    family_id: &str,
    family_segments: &[TimelineSegment],
    registry: &ProviderRegistry,
    saw_isolated_event: bool,
    saw_shared_event: bool,
) -> bool {
    if !is_shared_log_multi_account_family(family_id, registry) {
        return false;
    }
    if saw_isolated_event
        && !saw_shared_event
        && !family_segments
            .iter()
            .any(|seg| seg.provider_id == provider_id)
    {
        return false;
    }
    true
}

pub fn quota_matches_pool(
    family_id: &str,
    quota_id: &str,
    quota_label: &str,
    event_pool: &str,
    event_model: &str,
) -> Option<bool> {
    match family_id {
        "claude" => {
            let qid = quota_id.trim().to_ascii_lowercase();
            if qid == "session" || qid == "weekly" {
                return Some(true);
            }
            let combined = format!("{qid} {}", quota_label.trim().to_ascii_lowercase());
            let model = event_model.trim().to_ascii_lowercase();
            if qid == "sonnet" || qid.starts_with("dyn:sonnet") || combined.contains("sonnet") {
                Some(model.contains("sonnet"))
            } else if qid == "opus" || qid.starts_with("dyn:opus") || combined.contains("opus") {
                Some(model.contains("opus"))
            } else if qid == "haiku" || qid.starts_with("dyn:haiku") || combined.contains("haiku") {
                Some(model.contains("haiku"))
            } else {
                None
            }
        }
        "antigravity" => {
            let qid = quota_id.trim().to_ascii_lowercase();
            let key = format!("{qid} {}", quota_label.trim().to_ascii_lowercase());
            let matched = if key.contains("claude") || key.contains("gpt") {
                event_pool == "claude_gpt"
            } else if qid.starts_with("dyn:") && key.contains("flash") {
                event_pool == "gemini_flash"
            } else if key.contains("gemini") {
                matches!(event_pool, "gemini_pro" | "gemini_flash")
            } else {
                true
            };
            Some(matched)
        }
        "codex" => {
            let key = format!("{quota_id} {quota_label}").to_ascii_lowercase();
            let matched = if key.contains("spark") {
                event_pool == "spark"
            } else {
                event_pool == "codex_main"
            };
            Some(matched)
        }
        _ => Some(true),
    }
}

fn split_into_cycle_segments(rows: &[QuotaObservationRow]) -> Vec<Vec<QuotaObservationRow>> {
    let mut segments = Vec::<Vec<QuotaObservationRow>>::new();
    let mut current = Vec::<QuotaObservationRow>::new();
    let mut anchor_reset_secs: Option<i64> = None;

    for obs in rows {
        let cur_reset_secs = parse_rfc3339_secs(obs.resets_at.as_deref()).filter(|r| {
            obs.observed_at_ms <= r.saturating_mul(1_000).saturating_add(RESET_PASS_GRACE_MS)
        });
        if let Some(prev) = current.last() {
            let seg_start_ms = current[0].observed_at_ms;
            let prev_reset_secs = parse_rfc3339_secs(prev.resets_at.as_deref());
            let pct_dropped = obs.used_percent < prev.used_percent - 0.5;
            let crossed_anchor_reset = anchor_reset_secs.is_some_and(|r| {
                obs.observed_at_ms > r.saturating_mul(1_000).saturating_add(RESET_PASS_GRACE_MS)
            });
            let anchor_jumped = anchor_reset_secs
                .zip(cur_reset_secs)
                .is_some_and(|(a, c)| (c - a).abs() > RESETS_JITTER_SECONDS);
            let prev_jumped = prev_reset_secs
                .zip(cur_reset_secs)
                .is_some_and(|(p, c)| (c - p).abs() > RESETS_JITTER_SECONDS);
            let period_elapsed = obs.period_seconds > 0
                && anchor_reset_secs.is_none()
                && cur_reset_secs.is_none()
                && obs.observed_at_ms.saturating_sub(seg_start_ms)
                    >= (obs.period_seconds as i64).saturating_mul(1_000);

            if pct_dropped || crossed_anchor_reset || anchor_jumped || prev_jumped || period_elapsed
            {
                segments.push(current);
                current = vec![obs.clone()];
                anchor_reset_secs = cur_reset_secs;
                continue;
            }
        } else {
            anchor_reset_secs = cur_reset_secs;
        }
        if anchor_reset_secs.is_none() {
            anchor_reset_secs = cur_reset_secs;
        }
        current.push(obs.clone());
    }

    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

fn infer_quantization_steps(
    segments_by_pool: &BTreeMap<(String, String), Vec<Vec<QuotaObservationRow>>>,
) -> HashMap<(String, String, String), f64> {
    let mut values_by_group = HashMap::<(String, String, String), Vec<f64>>::new();
    let mut deltas_by_group = HashMap::<(String, String, String), Vec<f64>>::new();

    for ((_, quota_id), segments) in segments_by_pool {
        for seg in segments {
            for (idx, obs) in seg.iter().enumerate() {
                let key = (
                    obs.family_id.clone(),
                    quota_id.clone(),
                    normalize_plan_key(obs.plan.as_deref()),
                );
                if obs.used_percent > 0.01 && obs.used_percent < 99.99 {
                    values_by_group
                        .entry(key.clone())
                        .or_default()
                        .push(obs.used_percent);
                }
                if idx > 0 {
                    let delta = obs.used_percent - seg[idx - 1].used_percent;
                    if delta > 0.01 {
                        deltas_by_group.entry(key).or_default().push(delta);
                    }
                }
            }
        }
    }

    let mut all_keys = HashSet::<(String, String, String)>::new();
    all_keys.extend(values_by_group.keys().cloned());
    all_keys.extend(deltas_by_group.keys().cloned());

    let mut result = HashMap::with_capacity(all_keys.len());
    for key in all_keys {
        let values = values_by_group.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        let deltas = deltas_by_group.get(&key).map(Vec::as_slice).unwrap_or(&[]);
        let step = infer_single_group_step(&key.0, values, deltas);
        result.insert(key, step);
    }
    result
}

pub fn infer_single_group_step(family_id: &str, values: &[f64], deltas: &[f64]) -> f64 {
    if values.is_empty() && deltas.is_empty() {
        return default_family_step(family_id);
    }
    let min_delta = deltas.iter().copied().fold(f64::INFINITY, f64::min);
    for candidate in [20.0_f64, 10.0, 5.0] {
        let all_values_align = values.iter().all(|v| is_multiple_of(*v, candidate));
        let all_deltas_align = deltas.iter().all(|d| is_multiple_of(*d, candidate));
        if !all_values_align || !all_deltas_align {
            continue;
        }
        let native_antigravity_20 = family_id == "antigravity" && (candidate - 20.0).abs() < 1e-9;
        let multi_step_evidence = deltas.len() >= 2 && min_delta >= candidate - 0.05;
        if native_antigravity_20 || multi_step_evidence {
            return candidate;
        }
    }
    1.0
}

fn default_family_step(family_id: &str) -> f64 {
    if family_id == "antigravity" {
        20.0
    } else {
        1.0
    }
}

fn is_multiple_of(value: f64, step: f64) -> bool {
    let nearest = (value / step).round() * step;
    (nearest - value).abs() <= 0.05
}

fn normalize_plan_key(plan: Option<&str>) -> String {
    plan.map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| p.to_ascii_lowercase())
        .unwrap_or_default()
}

fn median_f64(iter: impl Iterator<Item = f64>) -> Option<f64> {
    let mut vals = iter.filter(|v| v.is_finite()).collect::<Vec<_>>();
    if vals.is_empty() {
        return None;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 1 {
        Some(vals[mid])
    } else {
        Some((vals[mid - 1] + vals[mid]) / 2.0)
    }
}

fn load_quota_observations(
    storage: &Storage,
    retention_days: u32,
    now_ms: i64,
) -> Result<Vec<QuotaObservationRow>, StorageError> {
    let cleared_before_ms = super::schema::load_cleared_before_ms(storage)?;
    let cutoff_ms = (retention_days > 0)
        .then(|| now_ms.saturating_sub(i64::from(retention_days).saturating_mul(DAY_MS)));
    let min_observed_ms = match (cutoff_ms, cleared_before_ms) {
        (Some(c), Some(cl)) => Some(c.max(cl.saturating_add(1))),
        (Some(c), None) => Some(c),
        (None, Some(cl)) => Some(cl.saturating_add(1)),
        (None, None) => None,
    };

    storage.with_connection(|connection| {
        let mut out = Vec::new();
        let sql_cutoff = "SELECT observed_at_ms, provider_id, family_id,
                                 quota_id, quota_label, plan, used_percent, resets_at, period_seconds
                          FROM quota_observations
                          WHERE observed_at_ms >= ?1
                          ORDER BY provider_id ASC, quota_id ASC, observed_at_ms ASC, id ASC";
        let sql_all = "SELECT observed_at_ms, provider_id, family_id,
                              quota_id, quota_label, plan, used_percent, resets_at, period_seconds
                       FROM quota_observations
                       ORDER BY provider_id ASC, quota_id ASC, observed_at_ms ASC, id ASC";

        let map_row = |row: &rusqlite::Row<'_>| -> rusqlite::Result<QuotaObservationRow> {
            Ok(QuotaObservationRow {
                observed_at_ms: row.get(0)?,
                provider_id: row.get(1)?,
                family_id: row.get(2)?,
                quota_id: row.get(3)?,
                quota_label: row.get(4)?,
                plan: row.get(5)?,
                used_percent: row.get(6)?,
                resets_at: row.get(7)?,
                period_seconds: u64::try_from(row.get::<_, i64>(8)?).unwrap_or(0),
            })
        };

        if let Some(min_ms) = min_observed_ms {
            let mut stmt = connection.prepare(sql_cutoff)?;
            let rows = stmt.query_map(params![min_ms], map_row)?;
            for row in rows {
                out.push(row?);
            }
        } else {
            let mut stmt = connection.prepare(sql_all)?;
            let rows = stmt.query_map([], map_row)?;
            for row in rows {
                out.push(row?);
            }
        }
        Ok(out)
    })
}
