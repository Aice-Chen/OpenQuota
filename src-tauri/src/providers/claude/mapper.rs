use chrono::{DateTime, Utc};
use reqwest::StatusCode;
use serde_json::Value;

use crate::models::{MetricValue, MetricValueKind, QuotaFormat, QuotaWindow, ValueMetric};

use super::{auth::ClaudeOAuth, ClaudeError};

pub struct ClaudeMappedUsage {
    pub plan: Option<String>,
    pub quotas: Vec<QuotaWindow>,
    pub value_metrics: Vec<ValueMetric>,
}

pub fn map_usage(
    status: StatusCode,
    body: &Value,
    credentials: &ClaudeOAuth,
) -> Result<ClaudeMappedUsage, ClaudeError> {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Err(ClaudeError::TokenExpired);
    }
    if !status.is_success() {
        return Err(ClaudeError::RequestFailed(status.as_u16()));
    }
    let object = body.as_object().ok_or(ClaudeError::InvalidResponse)?;
    let mut quotas = Vec::new();
    let mut value_metrics = Vec::new();
    append_window(
        &mut quotas,
        "session",
        "Claude · 5h",
        object.get("five_hour"),
        5 * 60 * 60,
    );
    append_window(
        &mut quotas,
        "weekly",
        "Claude · Week",
        object.get("seven_day"),
        7 * 24 * 60 * 60,
    );
    let mut seen_scoped = std::collections::HashSet::new();
    let mut extra_keys = object.keys().collect::<Vec<_>>();
    extra_keys.sort();
    for key in extra_keys {
        if let Some(model_raw) = key.strip_prefix("five_hour_") {
            let display = title_case_slug(model_raw);
            let slug = slugify(model_raw);
            if !display.is_empty() && !slug.is_empty() && seen_scoped.insert((slug.clone(), "5h")) {
                append_window(
                    &mut quotas,
                    &format!("dyn:{slug}"),
                    &format!("{display} · 5h"),
                    object.get(key),
                    5 * 60 * 60,
                );
            }
        } else if let Some(model_raw) = key.strip_prefix("seven_day_") {
            let display = title_case_slug(model_raw);
            let slug = slugify(model_raw);
            if !display.is_empty() && !slug.is_empty() && seen_scoped.insert((slug.clone(), "Week"))
            {
                let id = if slug == "sonnet" {
                    "sonnet".to_owned()
                } else {
                    format!("dyn:{slug}:weekly")
                };
                append_window(
                    &mut quotas,
                    &id,
                    &format!("{display} · Week"),
                    object.get(key),
                    7 * 24 * 60 * 60,
                );
            }
        }
    }
    if let Some(limits) = object.get("limits").and_then(Value::as_array) {
        for limit in limits {
            let Some(display_name) = limit
                .pointer("/scope/model/display_name")
                .or_else(|| limit.pointer("/scope/display_name"))
                .or_else(|| limit.get("display_name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            else {
                continue;
            };
            let slug = slugify(display_name);
            if slug.is_empty() {
                continue;
            }
            let kind = limit
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("weekly_scoped")
                .to_ascii_lowercase();
            let (cadence, period_seconds) =
                if kind.contains("five_hour") || kind.contains("session") {
                    ("5h", 5 * 60 * 60)
                } else if kind.contains("daily") || kind.contains("day") {
                    ("Day", 24 * 60 * 60)
                } else {
                    ("Week", 7 * 24 * 60 * 60)
                };
            if !seen_scoped.insert((slug.clone(), cadence)) {
                continue;
            }
            let id = if slug == "fable" && cadence == "Week" {
                "fable".to_owned()
            } else if cadence == "5h" {
                format!("dyn:{slug}")
            } else {
                format!("dyn:{slug}:{}", cadence.to_ascii_lowercase())
            };
            let percent = limit
                .get("percent")
                .or_else(|| limit.get("utilization"))
                .and_then(number);
            append_percent(
                &mut quotas,
                &id,
                &format!("{display_name} · {cadence}"),
                percent,
                limit.get("resets_at").and_then(reset_date),
                period_seconds,
            );
        }
    }
    if let Some(extra) = object.get("extra_usage").and_then(Value::as_object) {
        if extra.get("is_enabled").and_then(Value::as_bool) == Some(true) {
            let used = extra
                .get("used_credits")
                .and_then(number)
                .map(|cents| (cents / 100.0).max(0.0))
                .unwrap_or(0.0);
            let limit = extra
                .get("monthly_limit")
                .and_then(number)
                .map(|v| v / 100.0);
            if let Some(limit_value) = limit.filter(|value| *value > 0.0) {
                value_metrics.push(ValueMetric {
                    id: "extra".into(),
                    label: "Extra Usage".into(),
                    values: vec![
                        MetricValue {
                            number: used,
                            kind: MetricValueKind::Dollars,
                            label: Some("used".into()),
                            estimated: false,
                        },
                        MetricValue {
                            number: limit_value,
                            kind: MetricValueKind::Dollars,
                            label: Some("limit".into()),
                            estimated: false,
                        },
                    ],
                    expiries_at: Vec::new(),
                });
            } else if limit.is_none() && used > 0.0 {
                value_metrics.push(ValueMetric {
                    id: "extra".into(),
                    label: "Extra Usage".into(),
                    values: vec![MetricValue {
                        number: used,
                        kind: MetricValueKind::Dollars,
                        label: Some("spent".into()),
                        estimated: false,
                    }],
                    expiries_at: Vec::new(),
                });
            }
        }
    }
    if let Some(resets_metric) = object
        .get("rate_limit_resets")
        .or_else(|| object.get("reset_vouchers"))
        .or_else(|| object.get("reset_credits"))
        .and_then(parse_rate_limit_resets)
    {
        value_metrics.push(resets_metric);
    }
    Ok(ClaudeMappedUsage {
        plan: format_plan(
            credentials.subscription_type.as_deref(),
            credentials.rate_limit_tier.as_deref(),
        ),
        quotas,
        value_metrics,
    })
}

fn append_window(
    output: &mut Vec<QuotaWindow>,
    id: &str,
    label: &str,
    value: Option<&Value>,
    period_seconds: u64,
) {
    let Some(object) = value.and_then(Value::as_object) else {
        return;
    };
    append_percent(
        output,
        id,
        label,
        object.get("utilization").and_then(number),
        object.get("resets_at").and_then(reset_date),
        period_seconds,
    );
}

fn append_percent(
    output: &mut Vec<QuotaWindow>,
    id: &str,
    label: &str,
    percent: Option<f64>,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
) {
    let Some(percent) = percent.filter(|value| value.is_finite()) else {
        return;
    };
    output.push(QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: percent,
        resets_at,
        period_seconds,
        format: QuotaFormat::Percent,
        used_value: None,
        limit_value: None,
        unit: None,
        estimated: false,
        source_note: None,
    });
}

fn title_case_slug(raw: &str) -> String {
    raw.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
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

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

fn reset_date(value: &Value) -> Option<DateTime<Utc>> {
    if let Some(text) = value.as_str() {
        return DateTime::parse_from_rfc3339(text.trim())
            .ok()
            .map(|date| date.to_utc())
            .or_else(|| {
                chrono::NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%dT%H:%M:%S%.f")
                    .ok()
                    .map(|date| date.and_utc())
            });
    }
    let raw = number(value)?;
    let seconds = if raw.abs() < 10_000_000_000.0 {
        raw
    } else {
        raw / 1000.0
    };
    DateTime::from_timestamp_millis((seconds * 1000.0) as i64)
}

pub(super) fn parse_rate_limit_resets(value: &Value) -> Option<ValueMetric> {
    if let Some(count) = number(value).map(f64::floor) {
        if count <= 0.0 {
            return None;
        }
        return Some(ValueMetric {
            id: "rateLimitResets".into(),
            label: "Rate Limit Resets".into(),
            values: vec![MetricValue {
                number: count,
                kind: MetricValueKind::Count,
                label: Some("available".into()),
                estimated: false,
            }],
            expiries_at: Vec::new(),
        });
    }
    if let Some(items) = value.as_array() {
        if items.is_empty() {
            return None;
        }
        let mut expiries_at = items
            .iter()
            .filter_map(|item| {
                item.get("expires_at")
                    .or_else(|| item.get("expiresAt"))
                    .or_else(|| item.get("expiry"))
                    .or(Some(item))
                    .and_then(reset_date)
            })
            .collect::<Vec<_>>();
        expiries_at.sort();
        return Some(ValueMetric {
            id: "rateLimitResets".into(),
            label: "Rate Limit Resets".into(),
            values: vec![MetricValue {
                number: items.len() as f64,
                kind: MetricValueKind::Count,
                label: Some("available".into()),
                estimated: false,
            }],
            expiries_at,
        });
    }
    let obj = value.as_object()?;
    let count = obj
        .get("available")
        .or_else(|| obj.get("count"))
        .or_else(|| obj.get("remaining"))
        .and_then(number)?
        .floor();
    if count <= 0.0 {
        return None;
    }
    let mut expiries_at = obj
        .get("expiries_at")
        .or_else(|| obj.get("expiriesAt"))
        .or_else(|| obj.get("expires_at"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(reset_date).collect::<Vec<_>>())
        .unwrap_or_default();
    expiries_at.sort();
    Some(ValueMetric {
        id: "rateLimitResets".into(),
        label: "Rate Limit Resets".into(),
        values: vec![MetricValue {
            number: count,
            kind: MetricValueKind::Count,
            label: Some("available".into()),
            estimated: false,
        }],
        expiries_at,
    })
}

fn format_plan(subscription: Option<&str>, tier: Option<&str>) -> Option<String> {
    let subscription = subscription?.trim();
    if subscription.is_empty() {
        return None;
    }
    let mut plan = subscription
        .to_ascii_lowercase()
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    if let Some(multiplier) = tier.and_then(|tier| {
        tier.split(|character: char| !character.is_ascii_alphanumeric())
            .find(|part| part.ends_with('x') && part[..part.len() - 1].parse::<u32>().is_ok())
    }) {
        plan.push(' ');
        plan.push_str(multiplier);
    }
    Some(plan)
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;
    use serde_json::Value;

    use super::map_usage;
    use crate::providers::claude::auth::ClaudeOAuth;

    #[test]
    fn maps_live_windows_scoped_limit_and_extra_usage() {
        let body: Value =
            serde_json::from_str(include_str!("fixtures/usage.json")).expect("valid fixture");
        let mapped = map_usage(
            StatusCode::OK,
            &body,
            &ClaudeOAuth {
                subscription_type: Some("pro".into()),
                rate_limit_tier: Some("default_5x".into()),
                ..ClaudeOAuth::default()
            },
        )
        .unwrap();
        assert_eq!(mapped.plan.as_deref(), Some("Pro 5x"));
        assert_eq!(mapped.quotas.len(), 4);
        assert_eq!(mapped.value_metrics.len(), 1);
        assert_eq!(mapped.value_metrics[0].id, "extra");
        assert_eq!(mapped.value_metrics[0].values[0].number, 12.5);
        assert_eq!(
            mapped.value_metrics[0].values[0].label.as_deref(),
            Some("used")
        );
        assert_eq!(mapped.value_metrics[0].values[1].number, 50.0);
        assert_eq!(
            mapped.value_metrics[0].values[1].label.as_deref(),
            Some("limit")
        );
    }

    #[test]
    fn maps_uncapped_extra_usage_as_an_unbounded_value() {
        let body = serde_json::json!({
            "extra_usage": {
                "is_enabled": true,
                "used_credits": 123456,
                "monthly_limit": null
            }
        });
        let mapped = map_usage(StatusCode::OK, &body, &ClaudeOAuth::default()).unwrap();
        assert!(mapped.quotas.is_empty());
        assert_eq!(mapped.value_metrics[0].id, "extra");
        assert_eq!(mapped.value_metrics[0].values[0].number, 1234.56);
        assert_eq!(
            mapped.value_metrics[0].values[0].label.as_deref(),
            Some("spent")
        );
    }

    #[test]
    fn maps_microsecond_reset_without_a_timezone_as_utc() {
        let body = serde_json::json!({
            "five_hour": {
                "utilization": 0,
                "resets_at": "2099-06-01T12:00:00.123456"
            }
        });
        let mapped = map_usage(StatusCode::OK, &body, &ClaudeOAuth::default()).unwrap();
        assert_eq!(
            mapped.quotas[0].resets_at.unwrap().to_rfc3339(),
            "2099-06-01T12:00:00.123456+00:00"
        );
    }

    #[test]
    fn maps_capped_extra_usage_and_omits_zero_uncapped_or_zero_resets() {
        let body = serde_json::json!({
            "extra_usage": {
                "is_enabled": true,
                "used_credits": 0,
                "monthly_limit": 5000
            },
            "rate_limit_resets": {
                "available": 2,
                "expiries_at": ["2099-06-03T00:00:00Z", "2099-06-01T00:00:00Z"]
            }
        });
        let mapped = map_usage(StatusCode::OK, &body, &ClaudeOAuth::default()).unwrap();
        assert_eq!(mapped.value_metrics.len(), 2);
        assert_eq!(mapped.value_metrics[0].id, "extra");
        assert_eq!(mapped.value_metrics[0].values[0].number, 0.0);
        assert_eq!(mapped.value_metrics[0].values[1].number, 50.0);
        assert_eq!(mapped.value_metrics[1].id, "rateLimitResets");
        assert_eq!(mapped.value_metrics[1].values[0].number, 2.0);
        assert_eq!(mapped.value_metrics[1].expiries_at.len(), 2);

        let zero_body = serde_json::json!({
            "extra_usage": {
                "is_enabled": true,
                "used_credits": 0,
                "monthly_limit": null
            },
            "rate_limit_resets": {
                "available": 0,
                "expiries_at": []
            }
        });
        let zero_mapped = map_usage(StatusCode::OK, &zero_body, &ClaudeOAuth::default()).unwrap();
        assert!(zero_mapped.value_metrics.is_empty());
    }
}
