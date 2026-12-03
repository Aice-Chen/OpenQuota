use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::models::{MetricValue, MetricValueKind, QuotaFormat, QuotaWindow, ValueMetric};

use super::rules::AntigravityRules;

#[derive(Debug)]
pub struct ModelConfig {
    label: String,
    model_id: Option<String>,
    remaining_fraction: f64,
    resets_at: Option<chrono::DateTime<chrono::Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum QuotaSlot {
    GeminiSession,
    GeminiWeekly,
    ClaudeSession,
    ClaudeWeekly,
}

impl QuotaSlot {
    const ALL: [Self; 4] = [
        Self::GeminiSession,
        Self::GeminiWeekly,
        Self::ClaudeSession,
        Self::ClaudeWeekly,
    ];

    const fn metadata(self) -> (&'static str, &'static str, u64) {
        match self {
            Self::GeminiSession => ("geminiPro", "Gemini · 5h", 5 * 60 * 60),
            Self::GeminiWeekly => ("geminiWeekly", "Gemini · Week", 7 * 24 * 60 * 60),
            Self::ClaudeSession => ("claude", "Claude · 5h", 5 * 60 * 60),
            Self::ClaudeWeekly => ("claudeWeekly", "Claude · Week", 7 * 24 * 60 * 60),
        }
    }

    fn from_quota_id(id: &str) -> Option<Self> {
        match id {
            "geminiPro" => Some(Self::GeminiSession),
            "geminiWeekly" => Some(Self::GeminiWeekly),
            "claude" => Some(Self::ClaudeSession),
            "claudeWeekly" => Some(Self::ClaudeWeekly),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PoolFamily {
    Gemini { ordinary: bool },
    Claude,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuotaCadence {
    Session,
    Daily,
    Weekly,
}

impl QuotaCadence {
    const fn period_seconds(self) -> u64 {
        match self {
            Self::Session => 5 * 60 * 60,
            Self::Daily => 24 * 60 * 60,
            Self::Weekly => 7 * 24 * 60 * 60,
        }
    }

    const fn short_label(self) -> &'static str {
        match self {
            Self::Session => "5h",
            Self::Daily => "Day",
            Self::Weekly => "Week",
        }
    }
}

struct BestBucket {
    priority: u8,
    remaining: f64,
    resets_at: Option<DateTime<Utc>>,
    label: Option<String>,
    disabled: bool,
}

#[cfg(test)]
pub fn parse_quota_summary(value: &Value) -> Option<Vec<QuotaWindow>> {
    parse_quota_summary_with_rules(value, AntigravityRules::bundled())
}

pub fn parse_quota_summary_with_rules(
    value: &Value,
    rules: &AntigravityRules,
) -> Option<Vec<QuotaWindow>> {
    let groups = value
        .pointer("/response/groups")
        .or_else(|| value.pointer("/summary/groups"))
        .or_else(|| value.get("groups"))?
        .as_array()?;
    let mut found: HashMap<QuotaSlot, BestBucket> = HashMap::new();
    let mut dynamic_quotas: Vec<QuotaWindow> = Vec::new();
    let mut dynamic_ids: HashSet<String> = HashSet::new();

    for group in groups {
        let group_title = group
            .get("displayName")
            .or_else(|| group.get("name"))
            .and_then(Value::as_str)
            .and_then(trimmed);
        let Some(buckets) = group.get("buckets").and_then(Value::as_array) else {
            continue;
        };
        let group_has_enabled_bucket = buckets.iter().any(|bucket| {
            bucket.get("disabled").and_then(Value::as_bool) != Some(true)
                && classify_summary_bucket(bucket, group_title, rules).is_some()
                && extract_remaining_fraction(bucket).is_some()
        });
        for bucket in buckets {
            let disabled = bucket.get("disabled").and_then(Value::as_bool) == Some(true);
            if disabled && !group_has_enabled_bucket {
                continue;
            }
            let Some(fraction) = extract_remaining_fraction(bucket) else {
                continue;
            };
            let reset = bucket
                .get("resetTime")
                .and_then(Value::as_str)
                .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
                .map(|date| date.to_utc());

            if let Some((slot, base_priority)) = classify_summary_bucket(bucket, group_title, rules)
            {
                let priority = if disabled {
                    base_priority.saturating_add(10)
                } else {
                    base_priority
                };
                let is_better = |b: &BestBucket| (priority, fraction) < (b.priority, b.remaining);
                if found.get(&slot).is_none_or(is_better) {
                    let cadence = match slot {
                        QuotaSlot::GeminiSession | QuotaSlot::ClaudeSession => {
                            QuotaCadence::Session
                        }
                        QuotaSlot::GeminiWeekly | QuotaSlot::ClaudeWeekly => QuotaCadence::Weekly,
                    };
                    let label = group_title
                        .and_then(clean_pool_name)
                        .map(|pool| format!("{pool} · {}", cadence.short_label()));
                    found.insert(
                        slot,
                        BestBucket {
                            priority,
                            remaining: fraction,
                            resets_at: reset,
                            label,
                            disabled,
                        },
                    );
                }
            } else if !disabled {
                if let Some(quota) =
                    build_dynamic_bucket(bucket, group_title, fraction, reset, rules)
                {
                    if dynamic_ids.insert(quota.id.clone()) {
                        dynamic_quotas.push(quota);
                    }
                }
            }
        }
    }

    for (session_slot, weekly_slot) in [
        (QuotaSlot::GeminiSession, QuotaSlot::GeminiWeekly),
        (QuotaSlot::ClaudeSession, QuotaSlot::ClaudeWeekly),
    ] {
        let weekly_exhausted = found
            .get(&weekly_slot)
            .filter(|weekly| weekly.remaining <= 0.0)
            .map(|weekly| weekly.resets_at);
        if let Some(weekly_reset) = weekly_exhausted {
            if let Some(session) = found.get_mut(&session_slot) {
                if session.disabled {
                    session.remaining = 0.0;
                    if weekly_reset.is_some() {
                        session.resets_at = weekly_reset;
                    }
                }
            }
        }
    }

    let mut quotas: Vec<QuotaWindow> = QuotaSlot::ALL
        .into_iter()
        .filter_map(|slot| {
            let best = found.get(&slot)?;
            let (quota_id, default_label, period_seconds) = slot.metadata();
            let label = best
                .label
                .clone()
                .unwrap_or_else(|| default_label.to_owned());
            Some(QuotaWindow {
                id: quota_id.into(),
                label,
                used_percent: ((1.0 - best.remaining.clamp(0.0, 1.0)) * 100.0).round(),
                resets_at: best.resets_at,
                period_seconds,
                format: QuotaFormat::Percent,
                used_value: None,
                limit_value: None,
                unit: None,
                estimated: false,
                source_note: None,
            })
        })
        .collect();
    quotas.extend(dynamic_quotas);
    (!quotas.is_empty()).then_some(quotas)
}

pub fn merge_missing_quotas(
    primary: Vec<QuotaWindow>,
    fallback: Vec<QuotaWindow>,
) -> Vec<QuotaWindow> {
    let mut by_id = HashMap::new();
    let mut extra: Vec<QuotaWindow> = Vec::new();
    for quota in primary.into_iter().chain(fallback) {
        if let Some(slot) = QuotaSlot::from_quota_id(&quota.id) {
            by_id.entry(slot).or_insert(quota);
        } else if !extra.iter().any(|existing| existing.id == quota.id) {
            extra.push(quota);
        }
    }
    let mut ordered = QuotaSlot::ALL
        .into_iter()
        .filter_map(|slot| by_id.remove(&slot))
        .collect::<Vec<_>>();
    ordered.extend(extra);
    ordered
}

fn bucket_fields(bucket: &Value) -> (Option<&str>, Option<&str>, Option<&str>) {
    let bucket_id = bucket
        .get("bucketId")
        .or_else(|| bucket.get("id"))
        .and_then(Value::as_str)
        .and_then(trimmed);
    let display_name = bucket
        .get("displayName")
        .or_else(|| bucket.get("name"))
        .and_then(Value::as_str)
        .and_then(trimmed);
    let window = bucket
        .get("window")
        .and_then(Value::as_str)
        .and_then(trimmed);
    (bucket_id, display_name, window)
}

fn classify_summary_bucket(
    bucket: &Value,
    group_title: Option<&str>,
    rules: &AntigravityRules,
) -> Option<(QuotaSlot, u8)> {
    let (bucket_id, display_name, window) = bucket_fields(bucket);
    let cadence = detect_cadence(window, bucket_id, display_name, rules)?;
    let family = detect_family(bucket_id, group_title, display_name, rules)?;

    match (family, cadence) {
        (PoolFamily::Gemini { ordinary }, QuotaCadence::Session) => {
            Some((QuotaSlot::GeminiSession, u8::from(!ordinary)))
        }
        (PoolFamily::Gemini { ordinary }, QuotaCadence::Weekly) => {
            Some((QuotaSlot::GeminiWeekly, u8::from(!ordinary)))
        }
        (PoolFamily::Claude, QuotaCadence::Session) => Some((QuotaSlot::ClaudeSession, 0)),
        (PoolFamily::Claude, QuotaCadence::Weekly) => Some((QuotaSlot::ClaudeWeekly, 0)),
        (_, QuotaCadence::Daily) => None,
    }
}

fn build_dynamic_bucket(
    bucket: &Value,
    group_title: Option<&str>,
    fraction: f64,
    resets_at: Option<DateTime<Utc>>,
    rules: &AntigravityRules,
) -> Option<QuotaWindow> {
    let (bucket_id, display_name, window) = bucket_fields(bucket);
    let cadence = detect_cadence(window, bucket_id, display_name, rules);
    if display_name.is_none() && group_title.is_none() && cadence.is_none() && resets_at.is_none() {
        return None;
    }
    let label = compose_dynamic_label(group_title, display_name, bucket_id, cadence)?;
    let raw_id = bucket_id.or(display_name).unwrap_or(&label);
    let slug = slugify(raw_id);
    if slug.is_empty() {
        return None;
    }
    let period_seconds = cadence
        .map(QuotaCadence::period_seconds)
        .unwrap_or(5 * 60 * 60);
    Some(QuotaWindow {
        id: format!("dyn:{slug}"),
        label,
        used_percent: ((1.0 - fraction.clamp(0.0, 1.0)) * 100.0).round(),
        resets_at,
        period_seconds,
        format: QuotaFormat::Percent,
        used_value: None,
        limit_value: None,
        unit: None,
        estimated: false,
        source_note: None,
    })
}

fn clean_pool_name(raw: &str) -> Option<String> {
    let mut text = raw.trim().to_owned();
    if text.is_empty() {
        return None;
    }
    text = text.replace(" 和 ", " & ");
    // Normalize ASCII " and " case-insensitively to " & " for compact headers.
    let lower = text.to_ascii_lowercase();
    if let Some(pos) = lower.find(" and ") {
        let mut compacted = String::with_capacity(text.len());
        compacted.push_str(&text[..pos]);
        compacted.push_str(" & ");
        compacted.push_str(&text[pos + 5..]);
        text = compacted;
    }
    loop {
        let trimmed_text = text.trim();
        let lower_text = trimmed_text.to_ascii_lowercase();
        let stripped = [
            " remaining",
            " limits",
            " limit",
            " models",
            " model",
            " quota",
            " 模型",
            "模型",
            " 限额",
            "限额",
        ]
        .into_iter()
        .find_map(|suffix| {
            if lower_text.ends_with(suffix) {
                Some(trimmed_text[..trimmed_text.len() - suffix.len()].trim_end())
            } else {
                None
            }
        });
        match stripped {
            Some(next) if !next.is_empty() && next.len() < trimmed_text.len() => {
                text = next.to_owned();
            }
            _ => {
                text = trimmed_text.to_owned();
                break;
            }
        }
    }
    (!text.is_empty()).then_some(text)
}

fn compose_dynamic_label(
    group_title: Option<&str>,
    display_name: Option<&str>,
    bucket_id: Option<&str>,
    cadence: Option<QuotaCadence>,
) -> Option<String> {
    let pool = group_title.and_then(clean_pool_name);
    if let (Some(pool), Some(cadence)) = (&pool, cadence) {
        return Some(format!("{pool} · {}", cadence.short_label()));
    }
    let cleaned_name = display_name.and_then(clean_pool_name);
    match (pool, cleaned_name) {
        (Some(group), Some(name)) => {
            let group_lower = group.to_ascii_lowercase();
            let name_lower = name.to_ascii_lowercase();
            if name_lower.contains(&group_lower) {
                Some(name)
            } else if group_lower.contains(&name_lower) {
                Some(group)
            } else {
                Some(format!("{group} · {name}"))
            }
        }
        (None, Some(name)) => Some(match cadence {
            Some(cadence) => format!("{name} · {}", cadence.short_label()),
            None => name,
        }),
        (Some(group), None) => Some(group),
        (None, None) => bucket_id.map(|id| title_case(&id.replace(['-', '_'], " "))),
    }
}

fn slugify(raw: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    slug.trim_end_matches('-').to_owned()
}

fn detect_family(
    bucket_id: Option<&str>,
    group_title: Option<&str>,
    display_name: Option<&str>,
    rules: &AntigravityRules,
) -> Option<PoolFamily> {
    if let Some(id) = bucket_id {
        let normalized = normalize_token(id);
        if rules
            .gemini_keywords
            .iter()
            .any(|keyword| normalized.contains(keyword))
        {
            let ordinary = is_ordinary_gemini_bucket_id(&normalized, rules);
            return Some(PoolFamily::Gemini { ordinary });
        }
        if rules
            .claude_keywords
            .iter()
            .any(|keyword| normalized.contains(keyword))
        {
            return Some(PoolFamily::Claude);
        }
    }
    for text in [group_title, display_name].into_iter().flatten() {
        let lower = text.to_ascii_lowercase();
        if rules
            .gemini_keywords
            .iter()
            .any(|keyword| lower.contains(keyword))
        {
            let ordinary = !lower.chars().any(|ch| ch.is_ascii_digit());
            return Some(PoolFamily::Gemini { ordinary });
        }
        if rules
            .claude_keywords
            .iter()
            .any(|keyword| lower.contains(keyword))
        {
            return Some(PoolFamily::Claude);
        }
    }
    None
}

fn is_ordinary_gemini_bucket_id(normalized: &str, rules: &AntigravityRules) -> bool {
    let trimmed = normalized.strip_suffix(" limit").unwrap_or(normalized);
    rules
        .session_aliases
        .iter()
        .chain(rules.weekly_aliases.iter())
        .any(|alias| trimmed == format!("gemini-{alias}"))
        || trimmed == "gemini"
}

fn detect_cadence(
    window: Option<&str>,
    bucket_id: Option<&str>,
    display_name: Option<&str>,
    rules: &AntigravityRules,
) -> Option<QuotaCadence> {
    window
        .and_then(|text| cadence_from_text(text, rules))
        .or_else(|| bucket_id.and_then(|text| cadence_from_text(text, rules)))
        .or_else(|| display_name.and_then(|text| cadence_from_text(text, rules)))
}

fn cadence_from_text(raw: &str, rules: &AntigravityRules) -> Option<QuotaCadence> {
    let normalized = normalize_token(raw);
    let stripped = normalized.strip_suffix(" limit").unwrap_or(&normalized);
    if matches_alias(stripped, &rules.session_aliases) {
        return Some(QuotaCadence::Session);
    }
    if matches_alias(stripped, &rules.daily_aliases) {
        return Some(QuotaCadence::Daily);
    }
    if matches_alias(stripped, &rules.weekly_aliases) {
        return Some(QuotaCadence::Weekly);
    }
    None
}

fn matches_alias(value: &str, aliases: &[String]) -> bool {
    aliases.iter().any(|alias| {
        (!alias.is_ascii() && value.contains(alias.as_str()))
            || value == alias
            || value.ends_with(&format!("-{alias}"))
            || value.ends_with(&format!(" {alias}"))
            || value.starts_with(&format!("{alias}-"))
            || value.starts_with(&format!("{alias} "))
            || value.contains(&format!("-{alias}-"))
            || value.contains(&format!(" {alias} "))
    })
}

fn normalize_token(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('_', "-")
}

fn extract_remaining_fraction(bucket: &Value) -> Option<f64> {
    if let Some(fraction) = bucket.get("remainingFraction").and_then(number) {
        return Some(fraction);
    }
    if let Some(remaining) = bucket.get("remaining") {
        if let Some(fraction) = remaining.get("remainingFraction").and_then(number) {
            return Some(fraction);
        }
        if remaining.get("case").and_then(Value::as_str) == Some("remainingFraction") {
            return Some(remaining.get("value").and_then(number).unwrap_or(0.0));
        }
        // Proto3 JSON omits scalar float fields equal to 0.0 (exhausted bucket).
        if remaining.is_object() {
            return Some(0.0);
        }
    }
    if bucket.get("exhausted").and_then(Value::as_bool) == Some(true)
        || bucket.get("isExhausted").and_then(Value::as_bool) == Some(true)
    {
        return Some(0.0);
    }
    // Proto3 omits top-level remainingFraction when 0.0 while keeping an active resetTime.
    let has_reset_time = bucket
        .get("resetTime")
        .and_then(Value::as_str)
        .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
        .is_some();
    if has_reset_time {
        return Some(0.0);
    }
    None
}

pub fn parse_plan(value: &Value) -> Option<String> {
    let raw = value
        .pointer("/userStatus/userTier/name")
        .or_else(|| value.pointer("/userStatus/planStatus/planInfo/planName"))
        .and_then(Value::as_str)?
        .trim();
    if raw.is_empty() {
        return None;
    }
    if let Some(value) = raw.strip_prefix("Google AI ") {
        return Some(title_case(value));
    }
    for tier in ["Ultra", "Pro", "Free"] {
        if raw
            .to_ascii_lowercase()
            .contains(&tier.to_ascii_lowercase())
        {
            return Some(tier.into());
        }
    }
    Some(title_case(raw))
}

pub fn parse_user_email(value: &Value) -> Option<String> {
    let raw = value
        .pointer("/userStatus/email")
        .or_else(|| value.pointer("/userStatus/userEmail"))
        .or_else(|| value.get("email"))
        .or_else(|| value.get("userEmail"))
        .and_then(Value::as_str)?
        .trim();
    (!raw.is_empty()).then(|| raw.to_owned())
}

pub fn parse_user_email_short(value: &Value) -> Option<String> {
    let raw = parse_user_email(value)?;
    let short = raw.split('@').next().unwrap_or(&raw).trim();
    (!short.is_empty()).then(|| short.to_owned())
}

pub fn parse_user_status(value: &Value) -> Option<(Option<String>, Vec<ModelConfig>)> {
    value.get("userStatus")?;
    let configs = value
        .pointer("/userStatus/cascadeModelConfigData/clientModelConfigs")
        .and_then(Value::as_array)
        .map(|values| values.iter().filter_map(model_from_ls).collect())
        .unwrap_or_default();
    Some((parse_plan(value), configs))
}

pub fn parse_command_model_configs(value: &Value) -> Option<Vec<ModelConfig>> {
    Some(
        value
            .get("clientModelConfigs")?
            .as_array()?
            .iter()
            .filter_map(model_from_ls)
            .collect(),
    )
}

pub fn parse_cloud_models(value: &Value) -> Vec<ModelConfig> {
    let Some(models) = value.get("models").and_then(Value::as_object) else {
        return Vec::new();
    };
    models
        .iter()
        .filter_map(|(key, model)| {
            if model.get("isInternal").and_then(Value::as_bool) == Some(true) {
                return None;
            }
            let label = model
                .get("displayName")
                .and_then(Value::as_str)
                .and_then(trimmed)
                .or_else(|| model.get("label").and_then(Value::as_str).and_then(trimmed))?;
            let model_id = model
                .get("model")
                .and_then(Value::as_str)
                .and_then(trimmed)
                .unwrap_or(key)
                .to_owned();
            Some(model_config(label, Some(model_id), model.get("quotaInfo")))
        })
        .collect()
}

pub fn parse_quota_buckets(value: &Value) -> Vec<ModelConfig> {
    value
        .get("buckets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|bucket| {
            let id = bucket
                .get("modelId")
                .and_then(Value::as_str)
                .and_then(trimmed)?
                .to_owned();
            Some(model_config(&id, Some(id.clone()), Some(bucket)))
        })
        .collect()
}

#[cfg(test)]
pub fn build_legacy_quotas(configs: Vec<ModelConfig>) -> Vec<QuotaWindow> {
    build_legacy_quotas_with_rules(configs, AntigravityRules::bundled())
}

pub fn build_legacy_quotas_with_rules(
    configs: Vec<ModelConfig>,
    rules: &AntigravityRules,
) -> Vec<QuotaWindow> {
    let mut gemini: Option<(f64, Option<chrono::DateTime<chrono::Utc>>)> = None;
    let mut claude: Option<(f64, Option<chrono::DateTime<chrono::Utc>>)> = None;
    for config in configs {
        if config.model_id.as_deref().is_some_and(|id| {
            rules
                .model_blacklist
                .iter()
                .any(|blacklisted| blacklisted == id)
        }) {
            continue;
        }
        let is_gemini = rules.gemini_keywords.iter().any(|keyword| {
            config.label.to_ascii_lowercase().contains(keyword)
                || config
                    .model_id
                    .as_deref()
                    .is_some_and(|id| id.to_ascii_lowercase().contains(keyword))
        });
        let pool = if is_gemini { &mut gemini } else { &mut claude };
        if pool
            .as_ref()
            .is_none_or(|(remaining, _)| config.remaining_fraction < *remaining)
        {
            *pool = Some((config.remaining_fraction, config.resets_at));
        }
    }
    [
        ("geminiPro", "Gemini · 5h", gemini),
        ("claude", "Claude · 5h", claude),
    ]
    .into_iter()
    .filter_map(|(id, label, pool)| {
        let (remaining, resets_at) = pool?;
        Some(QuotaWindow {
            id: id.into(),
            label: label.into(),
            used_percent: ((1.0 - remaining.clamp(0.0, 1.0)) * 100.0).round(),
            resets_at,
            period_seconds: 5 * 60 * 60,
            format: QuotaFormat::Percent,
            used_value: None,
            limit_value: None,
            unit: None,
            estimated: false,
            source_note: None,
        })
    })
    .collect()
}

fn model_from_ls(value: &Value) -> Option<ModelConfig> {
    let label = value
        .get("label")
        .and_then(Value::as_str)
        .and_then(trimmed)?;
    let model_id = value
        .pointer("/modelOrAlias/model")
        .and_then(Value::as_str)
        .and_then(trimmed)
        .map(str::to_owned);
    Some(model_config(label, model_id, value.get("quotaInfo")))
}

fn model_config(label: &str, model_id: Option<String>, quota: Option<&Value>) -> ModelConfig {
    ModelConfig {
        label: label.to_owned(),
        model_id,
        remaining_fraction: quota
            .and_then(|value| value.get("remainingFraction"))
            .and_then(number)
            .unwrap_or(0.0),
        resets_at: quota
            .and_then(|value| value.get("resetTime"))
            .and_then(Value::as_str)
            .and_then(|text| DateTime::parse_from_rfc3339(text).ok())
            .map(|date| date.to_utc()),
    }
}

fn trimmed(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

fn title_case(value: &str) -> String {
    value
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

const CREDIT_ARRAY_POINTERS: &[&str] = &[
    "/paidTier/availableCredits",
    "/currentTier/availableCredits",
    "/response/paidTier/availableCredits",
    "/response/currentTier/availableCredits",
    "/userStatus/userTier/availableCredits",
    "/userStatus/paidTier/availableCredits",
    "/userStatus/availableCredits",
    "/availableCredits",
    "/remainingCredits",
    "/response/availableCredits",
    "/summary/availableCredits",
];

pub fn extract_credits_amount(value: &Value) -> Option<f64> {
    for pointer in CREDIT_ARRAY_POINTERS {
        if let Some(entries) = value.pointer(pointer).and_then(Value::as_array) {
            if let Some(amount) = parse_credits_entries(entries) {
                return Some(amount);
            }
        }
    }
    for tiers_pointer in ["/allowedTiers", "/response/allowedTiers"] {
        if let Some(tiers) = value.pointer(tiers_pointer).and_then(Value::as_array) {
            for tier in tiers {
                if let Some(entries) = tier.get("availableCredits").and_then(Value::as_array) {
                    if let Some(amount) = parse_credits_entries(entries) {
                        return Some(amount);
                    }
                }
            }
        }
    }
    None
}

fn parse_credits_entries(entries: &[Value]) -> Option<f64> {
    if entries.is_empty() {
        return None;
    }
    if let Some(google_one_entry) = entries.iter().find(|entry| {
        entry
            .get("creditType")
            .and_then(Value::as_str)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("GOOGLE_ONE_AI"))
    }) {
        // Proto3 JSON omits scalar int64 fields equal to 0 on a present Credits message.
        let amount = google_one_entry
            .get("creditAmount")
            .and_then(number)
            .unwrap_or(0.0);
        return Some(amount.max(0.0));
    }
    entries
        .iter()
        .find_map(|entry| entry.get("creditAmount").and_then(number))
        .map(|amount| amount.max(0.0))
}

const GOOGLE_ONE_CREDIT_USD_RATE: f64 = 0.01;

const OVERAGE_INFO_POINTERS: &[&str] = &[
    "/response/overageInfo",
    "/summary/overageInfo",
    "/overageInfo",
    "/userStatus/overageInfo",
    "/response/userStatus/overageInfo",
];

const OVERAGE_BOOL_POINTERS: &[&str] = &[
    "/overageEnabled",
    "/response/overageEnabled",
    "/summary/overageEnabled",
    "/allowOverages",
    "/response/allowOverages",
    "/useAiCredits",
    "/response/useAiCredits",
    "/userStatus/useAiCredits",
    "/creditsEnabled",
    "/response/creditsEnabled",
    "/userStatus/creditsEnabled",
    "/inAppCreditsEnabled",
    "/response/inAppCreditsEnabled",
];

const OVERAGE_STATE_POINTERS: &[&str] = &[
    "/overageState",
    "/response/overageState",
    "/summary/overageState",
    "/userStatus/overageState",
    "/response/userStatus/overageState",
];

fn overage_object_is_disabled(info: &serde_json::Map<String, Value>) -> bool {
    if let Some(enabled) = info.get("enabled").and_then(Value::as_bool) {
        return !enabled;
    }
    if let Some(state) = info
        .get("overageState")
        .or_else(|| info.get("state"))
        .and_then(Value::as_str)
    {
        let upper = state.trim().to_ascii_uppercase();
        if upper.contains("DISABLED") || upper.contains("OFF") {
            return true;
        }
        if upper.contains("ENABLED") || upper.contains("ON") {
            return false;
        }
    }
    // In Proto3 JSON, a present OverageInfo message whose `bool enabled = false` default
    // was omitted serializes without `"enabled": true`.
    true
}

fn value_reports_overage_disabled(value: &Value) -> bool {
    for pointer in OVERAGE_INFO_POINTERS {
        if let Some(info) = value.pointer(pointer).and_then(Value::as_object) {
            if overage_object_is_disabled(info) {
                return true;
            }
            return false;
        }
    }
    for pointer in OVERAGE_BOOL_POINTERS {
        if value.pointer(pointer).and_then(Value::as_bool) == Some(false) {
            return true;
        }
    }
    for pointer in OVERAGE_STATE_POINTERS {
        if let Some(state) = value.pointer(pointer).and_then(Value::as_str) {
            let upper = state.trim().to_ascii_uppercase();
            if upper.contains("DISABLED") || upper.contains("OFF") {
                return true;
            }
        }
    }
    false
}

pub fn debug_overage_signal(value: &Value) -> String {
    fn collect(val: &Value, prefix: &str, depth: usize, out: &mut Vec<String>) {
        if depth > 4 {
            return;
        }
        let Some(obj) = val.as_object() else {
            return;
        };
        for (k, v) in obj {
            let lower = k.to_ascii_lowercase();
            let path = if prefix.is_empty() {
                k.clone()
            } else {
                format!("{prefix}.{k}")
            };
            if lower.contains("overage") || lower.contains("credit") || lower.contains("tier") {
                match v {
                    Value::Bool(b) => out.push(format!("{path}={b}")),
                    Value::Number(n) => out.push(format!("{path}={n}")),
                    Value::String(s) if s.len() <= 48 && !s.contains('@') => {
                        out.push(format!("{path}={s}"));
                    }
                    Value::Array(arr) => out.push(format!("{path}[len={}]", arr.len())),
                    Value::Object(map) if map.is_empty() => out.push(format!("{path}={{}}")),
                    _ => {}
                }
            }
            if v.is_object() {
                collect(v, &path, depth + 1, out);
            }
        }
    }
    let mut signals = Vec::new();
    collect(value, "", 0, &mut signals);
    signals.join(", ")
}

pub fn debug_quota_summary_shape(value: &Value) -> String {
    fn safe_val(v: &Value, depth: usize) -> Value {
        if depth > 5 {
            return Value::String("...".into());
        }
        match v {
            Value::Null | Value::Bool(_) | Value::Number(_) => v.clone(),
            Value::String(s) => {
                if s.len() <= 80 && !s.contains('@') {
                    Value::String(s.clone())
                } else {
                    Value::String("<redacted>".into())
                }
            }
            Value::Array(arr) => {
                Value::Array(arr.iter().map(|item| safe_val(item, depth + 1)).collect())
            }
            Value::Object(map) => {
                let mut out = serde_json::Map::new();
                for (k, val) in map {
                    let lower = k.to_ascii_lowercase();
                    if lower.contains("email")
                        || lower.contains("token")
                        || lower.contains("project")
                        || lower.contains("user") && !lower.contains("tier")
                    {
                        continue;
                    }
                    out.insert(k.clone(), safe_val(val, depth + 1));
                }
                Value::Object(out)
            }
        }
    }
    serde_json::to_string_pretty(&safe_val(value, 0)).unwrap_or_default()
}

pub fn build_credits_metric(sources: &[&Value], summary: Option<&Value>) -> Option<ValueMetric> {
    if summary.is_some_and(value_reports_overage_disabled)
        || sources.iter().copied().any(value_reports_overage_disabled)
    {
        return None;
    }
    let credits = sources
        .iter()
        .copied()
        .find_map(extract_credits_amount)
        .or_else(|| summary.and_then(extract_credits_amount))?
        .max(0.0)
        .floor();
    if credits <= 0.0 {
        return None;
    }
    Some(ValueMetric {
        id: "credits".into(),
        label: "Extra Usage".into(),
        values: vec![
            MetricValue {
                number: credits * GOOGLE_ONE_CREDIT_USD_RATE,
                kind: MetricValueKind::Dollars,
                label: None,
                estimated: true,
            },
            MetricValue {
                number: credits,
                kind: MetricValueKind::Count,
                label: Some("credits".into()),
                estimated: false,
            },
        ],
        expiries_at: Vec::new(),
    })
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        .filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{
        build_legacy_quotas, merge_missing_quotas, parse_cloud_models, parse_command_model_configs,
        parse_quota_buckets, parse_quota_summary, parse_user_status,
    };

    #[test]
    fn maps_authoritative_pool_summary_in_fixed_order() {
        let value: Value = serde_json::from_str(include_str!("fixtures/quota_summary.json"))
            .expect("valid fixture");
        let quotas = parse_quota_summary(&value).unwrap();
        assert_eq!(quotas.len(), 2);
        assert_eq!(quotas[0].id, "geminiPro");
        assert_eq!(quotas[0].used_percent, 20.0);
        assert_eq!(quotas[1].id, "claudeWeekly");
    }

    #[test]
    fn empty_or_unknown_quota_summary_returns_none_for_fallback() {
        let value = json!({
            "response": {
                "groups": [
                    {
                        "buckets": [
                            { "bucketId": "unknown", "remainingFraction": 1.0 },
                            { "bucketId": "gemini-5h", "remainingFraction": 0.5, "disabled": true }
                        ]
                    }
                ]
            }
        });
        assert!(parse_quota_summary(&value).is_none());
    }

    #[test]
    fn preserves_new_server_buckets_as_dynamic_quotas() {
        let value = json!({
            "response": {
                "groups": [
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            { "bucketId": "gemini-5h", "remainingFraction": 0.8 }
                        ]
                    },
                    {
                        "displayName": "Veo Video",
                        "buckets": [
                            {
                                "bucketId": "veo-daily",
                                "displayName": "Daily Limit",
                                "remainingFraction": 0.35,
                                "resetTime": "2026-11-27T00:00:00Z"
                            }
                        ]
                    }
                ]
            }
        });
        let quotas = parse_quota_summary(&value).unwrap();
        assert_eq!(quotas.len(), 2);
        assert_eq!(quotas[0].id, "geminiPro");
        assert_eq!(quotas[0].label, "Gemini · 5h");
        assert_eq!(quotas[1].id, "dyn:veo-daily");
        assert_eq!(quotas[1].label, "Veo Video · Day");
        assert_eq!(quotas[1].used_percent, 65.0);
        assert_eq!(quotas[1].period_seconds, 24 * 60 * 60);
    }

    #[test]
    fn treats_proto3_omitted_zero_remaining_fraction_as_exhausted_not_missing() {
        let value = json!({
            "response": {
                "groups": [
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            {
                                "bucketId": "gemini-5h",
                                "remainingFraction": 0.77,
                                "resetTime": "2026-11-26T06:00:00Z"
                            }
                        ]
                    },
                    {
                        "displayName": "Claude and GPT models",
                        "buckets": [
                            {
                                "bucketId": "3p-5h",
                                "window": "5h",
                                "resetTime": "2026-11-26T08:00:00Z"
                            },
                            {
                                "bucketId": "3p-weekly",
                                "window": "weekly",
                                "remaining": {},
                                "resetTime": "2026-11-30T00:00:00Z"
                            }
                        ]
                    }
                ]
            }
        });
        let quotas = parse_quota_summary(&value).unwrap();
        let claude_session = quotas.iter().find(|q| q.id == "claude").unwrap();
        let claude_weekly = quotas.iter().find(|q| q.id == "claudeWeekly").unwrap();
        assert_eq!(claude_session.used_percent, 100.0);
        assert!(claude_session.resets_at.is_some());
        assert_eq!(claude_weekly.used_percent, 100.0);
        assert!(claude_weekly.resets_at.is_some());
    }

    #[test]
    fn preserves_disabled_sibling_session_bucket_when_weekly_pool_is_active() {
        let value = json!({
            "response": {
                "groups": [
                    {
                        "displayName": "Claude 和 GPT 模型",
                        "buckets": [
                            {
                                "bucketId": "3p-weekly",
                                "displayName": "每周限额",
                                "remainingFraction": 0.0,
                                "resetTime": "2026-11-30T00:00:00Z"
                            },
                            {
                                "bucketId": "3p-5h",
                                "displayName": "5 小时限额",
                                "remainingFraction": 1.0,
                                "resetTime": "2026-11-26T09:00:00Z",
                                "disabled": true
                            }
                        ]
                    }
                ]
            }
        });
        let quotas = parse_quota_summary(&value).unwrap();
        let claude_session = quotas.iter().find(|q| q.id == "claude").unwrap();
        let claude_weekly = quotas.iter().find(|q| q.id == "claudeWeekly").unwrap();
        assert_eq!(claude_session.used_percent, 100.0);
        assert_eq!(claude_session.resets_at, claude_weekly.resets_at);
        assert_eq!(claude_session.label, "Claude & GPT · 5h");
        assert_eq!(claude_weekly.used_percent, 100.0);
        assert_eq!(claude_weekly.label, "Claude & GPT · Week");
    }

    #[test]
    fn parses_nested_remaining_shapes_cadence_aliases_and_prefers_ordinary_gemini() {
        let value = json!({
            "summary": {
                "groups": [
                    {
                        "displayName": "Gemini 4 Argon",
                        "buckets": [
                            {
                                "bucketId": "gemini-argon-wtu-weekly",
                                "displayName": "Weekly Limit",
                                "remaining": { "case": "remainingFraction", "value": 0.25 }
                            }
                        ]
                    },
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            {
                                "id": "gemini_session",
                                "displayName": "5-hour Limit",
                                "remaining": { "remainingFraction": 0.75 }
                            },
                            {
                                "bucketId": "gemini-weekly",
                                "displayName": "Weekly Limit",
                                "remaining": { "remainingFraction": 0.6 }
                            }
                        ]
                    },
                    {
                        "displayName": "Claude and GPT models",
                        "buckets": [
                            {
                                "bucketId": "third-party-5-hour",
                                "window": "5h",
                                "remainingFraction": 0.9
                            }
                        ]
                    }
                ]
            }
        });
        let quotas = parse_quota_summary(&value).unwrap();
        assert_eq!(quotas.len(), 3);
        assert_eq!(quotas[0].id, "geminiPro");
        assert_eq!(quotas[0].used_percent, 25.0);
        assert_eq!(quotas[1].id, "geminiWeekly");
        assert_eq!(quotas[1].used_percent, 40.0);
        assert_eq!(quotas[2].id, "claude");
        assert_eq!(quotas[2].used_percent, 10.0);
    }

    #[test]
    fn falls_back_to_versioned_gemini_and_merges_missing_buckets() {
        let summary = json!({
            "groups": [
                {
                    "displayName": "Gemini 4 Argon",
                    "buckets": [
                        {
                            "bucketId": "gemini-argon-wtu-weekly",
                            "remainingFraction": 0.7
                        }
                    ]
                },
                {
                    "displayName": "Claude and GPT models",
                    "buckets": [
                        { "bucketId": "3p-5h", "remainingFraction": 0.8 }
                    ]
                }
            ]
        });
        let primary = parse_quota_summary(&summary).unwrap();
        let fallback = build_legacy_quotas(parse_quota_buckets(&json!({
            "buckets": [
                { "modelId": "gemini-3-pro", "remainingFraction": 0.6 },
                { "modelId": "claude-sonnet", "remainingFraction": 0.1 }
            ]
        })));
        let merged = merge_missing_quotas(primary, fallback);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].id, "geminiPro");
        assert_eq!(merged[0].used_percent, 40.0);
        assert_eq!(merged[1].id, "geminiWeekly");
        assert_eq!(merged[1].used_percent, 30.0);
        assert_eq!(merged[2].id, "claude");
        assert_eq!(merged[2].used_percent, 20.0);
    }

    #[test]
    fn pools_language_server_models_by_the_worst_remaining_fraction() {
        let value = json!({"userStatus": {
            "userTier": {"name": "Google AI Pro"},
            "cascadeModelConfigData": {"clientModelConfigs": [
                {"label": "Gemini 3 Pro", "quotaInfo": {"remainingFraction": 0.5}},
                {"label": "Gemini Flash", "quotaInfo": {"remainingFraction": 0.8}},
                {"label": "Claude Sonnet", "quotaInfo": {"remainingFraction": 0.7}}
            ]}
        }});
        let (plan, configs) = parse_user_status(&value).unwrap();
        let quotas = build_legacy_quotas(configs);
        assert_eq!(plan.as_deref(), Some("Pro"));
        assert_eq!(
            quotas
                .iter()
                .map(|quota| quota.id.as_str())
                .collect::<Vec<_>>(),
            ["geminiPro", "claude"]
        );
        assert_eq!(quotas[0].used_percent, 50.0);
        assert_eq!(quotas[1].used_percent, 30.0);
    }

    #[test]
    fn command_models_cloud_models_and_quota_buckets_share_pooling_rules() {
        let command = json!({"clientModelConfigs": [
            {"label": "Claude Opus", "quotaInfo": {"remainingFraction": 0.25}}
        ]});
        assert_eq!(
            build_legacy_quotas(parse_command_model_configs(&command).unwrap())[0].id,
            "claude"
        );

        let cloud = json!({"models": {
            "good": {"model": "MODEL_GOOD", "displayName": "Gemini 3 Pro", "quotaInfo": {"remainingFraction": 0.4}},
            "internal": {"displayName": "Claude Internal", "isInternal": true},
            "blacklisted": {"model": "MODEL_GOOGLE_GEMINI_2_5_PRO", "displayName": "Gemini 2.5 Pro"}
        }});
        let quotas = build_legacy_quotas(parse_cloud_models(&cloud));
        assert_eq!(quotas.len(), 1);
        assert_eq!(quotas[0].used_percent, 60.0);

        let buckets = json!({"buckets": [
            {"modelId": "gemini-3-pro", "remainingFraction": 0.5},
            {"modelId": "gemini-3-flash", "remainingFraction": 0.9}
        ]});
        let quotas = build_legacy_quotas(parse_quota_buckets(&buckets));
        assert_eq!(quotas[0].id, "geminiPro");
        assert_eq!(quotas[0].used_percent, 50.0);
    }

    #[test]
    fn maps_google_one_ai_credits_and_proto3_omitted_zero_balance() {
        let load_assist = json!({
            "paidTier": {
                "name": "Google AI Pro",
                "availableCredits": [
                    {
                        "creditType": "GOOGLE_ONE_AI",
                        "creditAmount": "2500",
                        "minimumCreditAmountForUsage": "10"
                    }
                ]
            }
        });
        let metric = super::build_credits_metric(&[&load_assist], None).unwrap();
        assert_eq!(metric.id, "credits");
        assert_eq!(metric.label, "Extra Usage");
        assert_eq!(metric.values[0].number, 25.0);
        assert!(metric.values[0].estimated);
        assert_eq!(metric.values[1].number, 2500.0);
        assert_eq!(metric.values[1].label.as_deref(), Some("credits"));

        // Proto3 JSON omits creditAmount when scalar int64 equals 0 -> hidden when balance is 0.
        let status_zero = json!({
            "userStatus": {
                "userTier": {
                    "availableCredits": [
                        { "creditType": "GOOGLE_ONE_AI" }
                    ]
                }
            }
        });
        assert!(super::build_credits_metric(&[&status_zero], None).is_none());

        // Overage enabled without explicit credit object returns None so unretrieved credits stay hidden.
        let summary_overage = json!({
            "response": {
                "overageInfo": { "enabled": true }
            }
        });
        assert!(super::build_credits_metric(&[], Some(&summary_overage)).is_none());

        // Wrapped GetLoadCodeAssistResponse (/response/paidTier/availableCredits) is parsed when enabled.
        let ls_load_assist = json!({
            "response": {
                "paidTier": {
                    "availableCredits": [
                        { "creditType": "GOOGLE_ONE_AI", "creditAmount": "25000" }
                    ]
                }
            }
        });
        let ls_metric =
            super::build_credits_metric(&[&ls_load_assist], Some(&summary_overage)).unwrap();
        assert_eq!(ls_metric.values[1].number, 25000.0);

        // Positive credits are hidden when overage toggle is disabled (explicit false or Proto3 empty object).
        let summary_disabled = json!({
            "response": {
                "overageInfo": { "enabled": false }
            }
        });
        assert!(super::build_credits_metric(&[&ls_load_assist], Some(&summary_disabled)).is_none());

        let summary_proto3_disabled = json!({
            "response": {
                "overageInfo": {}
            }
        });
        assert!(
            super::build_credits_metric(&[&ls_load_assist], Some(&summary_proto3_disabled))
                .is_none()
        );
    }

    #[test]
    fn parses_hub_3x_gemini4_and_claude_5h_and_weekly_summary() {
        let value = json!({
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "description": "Models within this group: Gemini 4 Neon, Gemini 4 Carbon, Gemini 4 Hydrogen",
                    "buckets": [
                        {
                            "bucketId": "gemini-weekly",
                            "displayName": "Weekly Limit Remaining",
                            "remainingFraction": 0.60,
                            "resetTime": "2026-12-08T06:17:50Z",
                            "window": "weekly"
                        },
                        {
                            "bucketId": "gemini-5h",
                            "displayName": "Five Hour Limit Remaining",
                            "remainingFraction": 0.54,
                            "resetTime": "2026-12-02T09:11:22Z",
                            "window": "5h"
                        }
                    ]
                },
                {
                    "displayName": "Claude and GPT models",
                    "description": "Models within this group: Claude Opus 5.5, Claude Sonnet 5.5",
                    "buckets": [
                        {
                            "bucketId": "3p-weekly",
                            "displayName": "Weekly Limit Remaining",
                            "remainingFraction": 1.0,
                            "window": "weekly"
                        },
                        {
                            "bucketId": "3p-5h",
                            "displayName": "Five Hour Limit Remaining",
                            "remainingFraction": 1.0,
                            "window": "5h"
                        }
                    ]
                }
            ]
        });
        let quotas = parse_quota_summary(&value).unwrap();
        assert_eq!(
            quotas.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(),
            ["geminiPro", "geminiWeekly", "claude", "claudeWeekly"]
        );
        assert_eq!(quotas[0].used_percent, 46.0);
        assert_eq!(quotas[1].used_percent, 40.0);
        assert_eq!(quotas[1].label, "Gemini · Week");
        assert_eq!(quotas[2].used_percent, 0.0);
        assert_eq!(quotas[3].used_percent, 0.0);
    }
}
