use crate::analytics::models::{
    AnalyticsExportFormat, AnalyticsExportPayload, TokenAnalyticsResult,
};

pub const CSV_HEADER: &str = "section,account_id,account_name,family,is_unattributed,quota_pool,model,reasoning_effort,bucket_label,uncached_input_tokens,cache_write_tokens,cache_read_tokens,output_tokens,reasoning_tokens,total_tokens,turn_count,cache_hit_rate,avg_context_length,estimated_cost_usd,subscription_monthly_fee_usd,subscription_multiplier";

pub fn format_export(
    result: &TokenAnalyticsResult,
    format: AnalyticsExportFormat,
) -> Result<AnalyticsExportPayload, String> {
    match format {
        AnalyticsExportFormat::Json => {
            let content = serde_json::to_string_pretty(result)
                .map_err(|_| "Analytics export could not be serialized.".to_owned())?;
            Ok(AnalyticsExportPayload {
                filename: "openquota-token-analytics.json".to_owned(),
                mime_type: "application/json".to_owned(),
                content,
            })
        }
        AnalyticsExportFormat::Csv => Ok(AnalyticsExportPayload {
            filename: "openquota-token-analytics.csv".to_owned(),
            mime_type: "text/csv;charset=utf-8".to_owned(),
            content: build_csv(result),
        }),
    }
}

fn build_csv(result: &TokenAnalyticsResult) -> String {
    let mut out = String::with_capacity(2048);
    out.push_str(CSV_HEADER);
    out.push('\n');

    let s = &result.summary;
    push_csv_row(
        &mut out,
        &[
            "summary",
            "",
            "",
            "",
            &s.has_unattributed_usage.to_string(),
            "",
            "",
            "",
            "",
            &s.uncached_input_tokens.to_string(),
            &s.cache_write_tokens.to_string(),
            &s.cache_read_tokens.to_string(),
            &s.output_tokens.to_string(),
            &s.reasoning_tokens.to_string(),
            &s.total_tokens.to_string(),
            &s.turn_count.to_string(),
            &format!("{:.6}", s.cache_hit_rate),
            &format!("{:.2}", s.avg_context_length),
            &format!("{:.6}", s.estimated_cost_usd),
            &opt_f64(s.subscription_monthly_fee_usd, 2),
            &opt_f64(s.subscription_multiplier, 4),
        ],
    );

    for row in &result.by_account {
        push_csv_row(
            &mut out,
            &[
                "account",
                &row.account_id,
                &row.display_name,
                &row.family_id,
                &row.is_unattributed.to_string(),
                "",
                "",
                "",
                "",
                &row.uncached_input_tokens.to_string(),
                &row.cache_write_tokens.to_string(),
                &row.cache_read_tokens.to_string(),
                &row.output_tokens.to_string(),
                &row.reasoning_tokens.to_string(),
                &row.total_tokens.to_string(),
                &row.turn_count.to_string(),
                &format!("{:.6}", row.cache_hit_rate),
                &format!("{:.2}", row.avg_context_length),
                &format!("{:.6}", row.estimated_cost_usd),
                &opt_f64(row.subscription_monthly_fee_usd, 2),
                &opt_f64(row.subscription_multiplier, 4),
            ],
        );
    }

    for row in &result.by_model {
        push_csv_row(
            &mut out,
            &[
                "model",
                "",
                "",
                &row.family_id,
                "false",
                &row.quota_pool,
                &row.model,
                &row.reasoning_effort,
                "",
                &row.uncached_input_tokens.to_string(),
                &row.cache_write_tokens.to_string(),
                &row.cache_read_tokens.to_string(),
                &row.output_tokens.to_string(),
                &row.reasoning_tokens.to_string(),
                &row.total_tokens.to_string(),
                &row.turn_count.to_string(),
                &format!("{:.6}", row.cache_hit_rate),
                &format!("{:.2}", row.avg_context_length),
                &format!("{:.6}", row.estimated_cost_usd),
                "",
                "",
            ],
        );
    }

    for point in &result.daily_series {
        let prompt = point
            .uncached_input_tokens
            .saturating_add(point.cache_write_tokens)
            .saturating_add(point.cache_read_tokens);
        let hit_rate = if prompt > 0 {
            point.cache_read_tokens as f64 / prompt as f64
        } else {
            0.0
        };
        let avg_ctx = if point.turn_count > 0 {
            prompt as f64 / point.turn_count as f64
        } else {
            0.0
        };
        push_csv_row(
            &mut out,
            &[
                "daily",
                "",
                "",
                "",
                "false",
                "",
                "",
                "",
                &point.label,
                &point.uncached_input_tokens.to_string(),
                &point.cache_write_tokens.to_string(),
                &point.cache_read_tokens.to_string(),
                &point.output_tokens.to_string(),
                &point.reasoning_tokens.to_string(),
                &point.total_tokens.to_string(),
                &point.turn_count.to_string(),
                &format!("{:.6}", hit_rate),
                &format!("{:.2}", avg_ctx),
                &format!("{:.6}", point.estimated_cost_usd),
                "",
                "",
            ],
        );
    }

    out
}

fn opt_f64(val: Option<f64>, decimals: usize) -> String {
    match val {
        Some(v) => format!("{v:.decimals$}"),
        None => String::new(),
    }
}

fn push_csv_row(out: &mut String, fields: &[&str]) {
    for (idx, field) in fields.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        escape_rfc4180(out, field);
    }
    out.push('\n');
}

fn escape_rfc4180(out: &mut String, field: &str) {
    if field.contains([',', '"', '\n', '\r']) {
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
    } else {
        out.push_str(field);
    }
}
