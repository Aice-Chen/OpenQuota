use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Days, Local, NaiveDate, Utc};
use rusqlite::{types::ValueRef, Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::{
    models::UsageHistory,
    pricing::{ModelPricing, TokenBreakdown},
    providers::daily_usage::DailyUsageAccumulator,
    storage::{Storage, StorageError},
};

pub(crate) const USAGE_SOURCE_NOTE: &str = "From your Antigravity local database (estimated)";
const LOG_CACHE_SCHEMA_VERSION: u8 = 2;
const MAX_PROTO_DEPTH: usize = 6;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AntigravityGenEvent {
    pub timestamp: DateTime<Utc>,
    #[serde(default)]
    pub timestamp_inferred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_step_timestamp: Option<DateTime<Utc>>,
    pub request_id: Option<String>,
    pub response_id: Option<String>,
    pub model_slug: Option<String>,
    pub display_name: Option<String>,
    pub input: u64,
    pub cache_write: u64,
    pub cache_read: u64,
    pub output: u64,
}

impl AntigravityGenEvent {
    fn total_tokens(&self) -> u64 {
        self.input
            .saturating_add(self.cache_write)
            .saturating_add(self.cache_read)
            .saturating_add(self.output)
    }

    pub fn dedup_key(&self) -> Option<&str> {
        self.request_id
            .as_deref()
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.response_id
                    .as_deref()
                    .filter(|value| !value.is_empty())
            })
    }

    pub(crate) fn total_token_sum(&self) -> u64 {
        self.total_tokens()
    }
}

pub(crate) fn default_conversations_directory() -> PathBuf {
    conversations_directory()
}

pub(crate) fn discover_conversation_files_with_fingerprint(dir: &Path) -> Vec<(PathBuf, u64, i64)> {
    discover_conversation_dbs(dir)
        .into_iter()
        .filter_map(|path| {
            let (size, modified_nanos) = db_fingerprint(&path)?;
            Some((path, size, modified_nanos))
        })
        .collect()
}

pub(crate) fn load_conversation_events(
    storage: &Storage,
    path: &Path,
) -> Result<Option<Vec<AntigravityGenEvent>>, LocalUsageError> {
    load_or_parse_db(storage, path)
}

pub(crate) fn estimate_event_cost(event: &AntigravityGenEvent, pricing: &ModelPricing) -> f64 {
    let tokens = TokenBreakdown {
        input: event.input,
        cache_write_5m: event.cache_write,
        cache_write_1h: 0,
        cache_read: event.cache_read,
        output: event.output,
        is_fast: false,
    };
    resolve_event_cost(event, tokens, pricing)
        .map(|(_, cost)| cost)
        .filter(|cost| cost.is_finite() && *cost >= 0.0)
        .unwrap_or(0.0)
}

pub(crate) fn canonical_event_model(event: &AntigravityGenEvent) -> String {
    event
        .model_slug
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.to_ascii_lowercase())
        .or_else(|| {
            event
                .display_name
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .and_then(|display| {
                    slug_from_display_name(display).or_else(|| Some(display.to_owned()))
                })
        })
        .unwrap_or_else(|| "unknown".to_owned())
}

#[derive(Deserialize)]
struct CachedEvents {
    schema_version: u8,
    events: Vec<AntigravityGenEvent>,
}

#[derive(Serialize)]
struct CachedEventsRef<'a> {
    schema_version: u8,
    events: &'a [AntigravityGenEvent],
}

#[derive(Debug, thiserror::Error)]
pub enum LocalUsageError {
    #[error("local usage cache could not be read or updated")]
    Storage(#[from] StorageError),
    #[error("local usage events could not be serialized")]
    Encode(#[from] serde_json::Error),
}

pub fn scan_local_usage(
    storage: &Storage,
    now: DateTime<Utc>,
    pricing: &ModelPricing,
) -> Result<UsageHistory, LocalUsageError> {
    let dir = conversations_directory();
    scan_local_usage_in_dir(storage, &dir, now, pricing)
}

pub fn scan_local_usage_in_dir(
    storage: &Storage,
    conversations_dir: &Path,
    now: DateTime<Utc>,
    pricing: &ModelPricing,
) -> Result<UsageHistory, LocalUsageError> {
    let since_date = now
        .with_timezone(&Local)
        .date_naive()
        .checked_sub_days(Days::new(30))
        .unwrap_or(NaiveDate::MIN);

    let db_paths = discover_conversation_dbs(conversations_dir);
    let mut seen_paths = HashSet::with_capacity(db_paths.len());
    let mut keyed = HashMap::<String, AntigravityGenEvent>::new();
    let mut unkeyed = Vec::<AntigravityGenEvent>::new();

    for path in db_paths {
        seen_paths.insert(path.clone());
        let Some(events) = load_or_parse_db(storage, &path)? else {
            continue;
        };
        for event in events {
            if event.timestamp > now {
                continue;
            }
            if event.timestamp.with_timezone(&Local).date_naive() < since_date {
                continue;
            }
            if let Some(key) = event.dedup_key() {
                match keyed.entry(key.to_owned()) {
                    std::collections::hash_map::Entry::Vacant(slot) => {
                        slot.insert(event);
                    }
                    std::collections::hash_map::Entry::Occupied(mut slot) => {
                        if event.total_tokens() > slot.get().total_tokens() {
                            slot.insert(event);
                        }
                    }
                }
            } else {
                unkeyed.push(event);
            }
        }
    }
    storage.prune_log_events("antigravity", &seen_paths)?;

    let mut accumulator = DailyUsageAccumulator::default();
    for event in keyed.into_values().chain(unkeyed) {
        accumulate_event(&event, pricing, &mut accumulator);
    }
    Ok(accumulator.build(now, USAGE_SOURCE_NOTE))
}

fn accumulate_event(
    event: &AntigravityGenEvent,
    pricing: &ModelPricing,
    accumulator: &mut DailyUsageAccumulator,
) {
    let total_tokens = event.total_tokens();
    if total_tokens == 0 {
        return;
    }
    let date = event.timestamp.with_timezone(&Local).date_naive();
    let tokens = TokenBreakdown {
        input: event.input,
        cache_write_5m: event.cache_write,
        cache_write_1h: 0,
        cache_read: event.cache_read,
        output: event.output,
        is_fast: false,
    };

    if let Some((matched_model, cost)) = resolve_event_cost(event, tokens, pricing) {
        let family = pricing.display_family(&matched_model);
        let variant = event
            .display_name
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                event
                    .model_slug
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or(&family);
        accumulator.add_variant(date, total_tokens, cost, &family, variant);
    } else {
        let unknown_label = event
            .model_slug
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .or_else(|| {
                event
                    .display_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or("unknown");
        accumulator.add_unknown_model(date, unknown_label);
    }
}

fn resolve_event_cost(
    event: &AntigravityGenEvent,
    tokens: TokenBreakdown,
    pricing: &ModelPricing,
) -> Option<(String, f64)> {
    let mut candidates = Vec::new();
    if let Some(slug) = event
        .model_slug
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        push_model_candidates(slug, &mut candidates);
    }
    if let Some(display_name) = event
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if let Some(derived) = slug_from_display_name(display_name) {
            push_model_candidates(&derived, &mut candidates);
        }
    }

    for candidate in candidates {
        if let Some(cost) = pricing.estimated_cost_dollars(&candidate, tokens, true) {
            return Some((candidate, cost));
        }
    }
    None
}

fn push_model_candidates(raw: &str, out: &mut Vec<String>) {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return;
    }
    push_unique(out, lower.clone());

    let mut current = lower;
    loop {
        let next = strip_variant_suffix(&current);
        match next {
            Some(stripped) if !stripped.is_empty() && stripped != current => {
                let owned = stripped.to_owned();
                push_unique(out, owned.clone());
                current = owned;
            }
            _ => break,
        }
    }
}

fn strip_variant_suffix(slug: &str) -> Option<&str> {
    for suffix in [
        "-tiered-xhigh",
        "-tiered-high",
        "-tiered-medium",
        "-tiered-low",
        "-tiered-max",
        "-tiered",
        "-thinking",
        "-xhigh",
        "-extra-high",
        "-high",
        "-medium",
        "-low",
        "-max",
    ] {
        if let Some(stripped) = slug.strip_suffix(suffix) {
            if !stripped.is_empty() {
                return Some(stripped);
            }
        }
    }
    None
}

fn slug_from_display_name(display_name: &str) -> Option<String> {
    // Strip trailing parenthetical qualifiers such as " (XHigh)" or " (Medium)".
    let base = display_name
        .split_once('(')
        .map(|(head, _)| head)
        .unwrap_or(display_name)
        .trim();
    if base.is_empty() {
        return None;
    }
    let mut slug = String::with_capacity(base.len());
    let mut last_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
    }
    let trimmed = slug.trim_end_matches('-');
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn push_unique(list: &mut Vec<String>, candidate: String) {
    if !list.iter().any(|existing| existing == &candidate) {
        list.push(candidate);
    }
}

fn conversations_directory() -> PathBuf {
    if let Some(configured) = crate::provider_environment::value("ANTIGRAVITY_CONVERSATIONS_DIR") {
        let trimmed = configured.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    home_directory()
        .join(".gemini")
        .join("antigravity")
        .join("conversations")
}

fn home_directory() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

fn discover_conversation_dbs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file() && path.extension().and_then(|ext| ext.to_str()) == Some("db")
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

fn db_fingerprint(path: &Path) -> Option<(u64, i64)> {
    let db_meta = fs::metadata(path).ok()?;
    let db_size = db_meta.len();
    let db_mtime = system_time_nanos(db_meta.modified().ok()?);

    let mut wal_os = OsString::from(path.as_os_str());
    wal_os.push("-wal");
    let wal_path = PathBuf::from(wal_os);
    if let Ok(wal_meta) = fs::metadata(&wal_path) {
        if wal_meta.is_file() {
            let wal_size = wal_meta.len();
            let wal_mtime = wal_meta
                .modified()
                .ok()
                .map(system_time_nanos)
                .unwrap_or(db_mtime);
            // Combine DB + active WAL fingerprints so live conversations invalidate cache on every turn.
            let combined_size = db_size.saturating_add(wal_size);
            let combined_mtime = db_mtime.max(wal_mtime);
            return Some((combined_size, combined_mtime));
        }
    }
    Some((db_size, db_mtime))
}

fn system_time_nanos(value: SystemTime) -> i64 {
    match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => (duration.as_secs() as i64)
            .saturating_mul(1_000_000_000)
            .saturating_add(i64::from(duration.subsec_nanos())),
        Err(error) => {
            let duration = error.duration();
            (duration.as_secs() as i64)
                .saturating_mul(1_000_000_000)
                .saturating_add(i64::from(duration.subsec_nanos()))
                .saturating_neg()
        }
    }
}

fn load_or_parse_db(
    storage: &Storage,
    path: &Path,
) -> Result<Option<Vec<AntigravityGenEvent>>, LocalUsageError> {
    let Some((size, modified_nanos)) = db_fingerprint(path) else {
        storage.remove_log_events("antigravity", path)?;
        return Ok(None);
    };

    if let Some(events) = storage
        .load_log_events("antigravity", path, size, modified_nanos)?
        .as_deref()
        .and_then(|json| serde_json::from_str::<CachedEvents>(json).ok())
        .filter(|cached| cached.schema_version == LOG_CACHE_SCHEMA_VERSION)
        .map(|cached| cached.events)
    {
        crate::logging::local_usage_file_recovered("antigravity", path);
        return Ok(Some(events));
    }

    let Ok(events) = read_conversation_db(path) else {
        crate::logging::local_usage_file_failed("antigravity", path);
        storage.remove_log_events("antigravity", path)?;
        return Ok(None);
    };
    crate::logging::local_usage_file_recovered("antigravity", path);
    let json = serde_json::to_string(&CachedEventsRef {
        schema_version: LOG_CACHE_SCHEMA_VERSION,
        events: &events,
    })?;
    storage.save_log_events("antigravity", path, size, modified_nanos, &json)?;
    Ok(Some(events))
}

fn read_conversation_db(path: &Path) -> Result<Vec<AntigravityGenEvent>, ()> {
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| ())?;
    connection
        .busy_timeout(Duration::from_millis(150))
        .map_err(|_| ())?;

    if !table_exists(&connection, "gen_metadata")? {
        return Ok(Vec::new());
    }

    let (step_timestamps, response_timestamps) = if table_exists(&connection, "steps")? {
        load_step_timestamps(&connection)?
    } else {
        (HashMap::new(), HashMap::new())
    };
    let earliest_timestamp = step_timestamps.values().min().copied();
    let fallback_timestamp = step_timestamps.values().max().copied();

    let mut statement = connection
        .prepare("SELECT data FROM gen_metadata")
        .map_err(|_| ())?;
    let mut rows = statement.query([]).map_err(|_| ())?;
    let mut events = Vec::new();

    while let Some(row) = rows.next().map_err(|_| ())? {
        let Ok(ValueRef::Blob(bytes)) = row.get_ref(0) else {
            continue;
        };
        let Some(parsed) = decode_gen_metadata(bytes) else {
            continue;
        };
        if parsed.input == 0
            && parsed.cache_write == 0
            && parsed.cache_read == 0
            && parsed.output == 0
        {
            continue;
        };
        let direct_timestamp = parsed
            .last_step_index
            .and_then(|step_idx| step_timestamps.get(&step_idx).copied())
            .or_else(|| {
                parsed
                    .response_id
                    .as_deref()
                    .and_then(|resp_id| response_timestamps.get(resp_id).copied())
            });
        let (timestamp, timestamp_inferred, earliest_step_timestamp) = match direct_timestamp {
            Some(ts) => (ts, false, None),
            None => {
                let Some(ts) = fallback_timestamp else {
                    continue;
                };
                (ts, true, earliest_timestamp)
            }
        };
        events.push(AntigravityGenEvent {
            timestamp,
            timestamp_inferred,
            earliest_step_timestamp,
            request_id: parsed.request_id,
            response_id: parsed.response_id,
            model_slug: parsed.model_slug,
            display_name: parsed.display_name,
            input: parsed.input,
            cache_write: parsed.cache_write,
            cache_read: parsed.cache_read,
            output: parsed.output,
        });
    }
    Ok(events)
}

fn table_exists(connection: &Connection, table: &str) -> Result<bool, ()> {
    connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|_| ())
}

#[allow(clippy::type_complexity)]
fn load_step_timestamps(
    connection: &Connection,
) -> Result<(HashMap<i64, DateTime<Utc>>, HashMap<String, DateTime<Utc>>), ()> {
    let mut statement = connection
        .prepare("SELECT idx, metadata FROM steps WHERE metadata IS NOT NULL")
        .map_err(|_| ())?;
    let mut rows = statement.query([]).map_err(|_| ())?;
    let mut by_step = HashMap::new();
    let mut by_response = HashMap::new();

    while let Some(row) = rows.next().map_err(|_| ())? {
        let Ok(idx) = row.get::<_, i64>(0) else {
            continue;
        };
        let Ok(ValueRef::Blob(bytes)) = row.get_ref(1) else {
            continue;
        };
        let (timestamp, response_id) = decode_step_metadata(bytes);
        if let Some(timestamp) = timestamp {
            by_step.insert(idx, timestamp);
            if let Some(response_id) = response_id {
                by_response.insert(response_id, timestamp);
            }
        }
    }
    Ok((by_step, by_response))
}

struct ParsedGenMetadata {
    request_id: Option<String>,
    response_id: Option<String>,
    last_step_index: Option<i64>,
    model_slug: Option<String>,
    display_name: Option<String>,
    input: u64,
    cache_write: u64,
    cache_read: u64,
    output: u64,
}

fn decode_step_metadata(bytes: &[u8]) -> (Option<DateTime<Utc>>, Option<String>) {
    let mut timestamp = None;
    let mut response_id = None;
    let _ = visit_proto_fields(bytes, 0, |field_number, value| {
        match (field_number, value) {
            (1, WireValue::Bytes(ts_bytes)) if timestamp.is_none() => {
                timestamp = decode_proto_timestamp(ts_bytes);
            }
            (35, WireValue::Bytes(text_bytes)) if response_id.is_none() => {
                if let Ok(text) = std::str::from_utf8(text_bytes) {
                    let trimmed = text.trim();
                    if !trimmed.is_empty() {
                        response_id = Some(trimmed.to_owned());
                    }
                }
            }
            _ => {}
        }
        true
    });
    (timestamp, response_id)
}

fn decode_proto_timestamp(bytes: &[u8]) -> Option<DateTime<Utc>> {
    let mut seconds: Option<i64> = None;
    let mut nanos: u32 = 0;
    visit_proto_fields(bytes, 1, |field_number, value| {
        match (field_number, value) {
            (1, WireValue::Varint(raw)) => seconds = Some(raw as i64),
            (2, WireValue::Varint(raw)) if raw < 1_000_000_000 => nanos = raw as u32,
            _ => {}
        }
        true
    })
    .ok()?;
    let secs = seconds?;
    if secs <= 0 {
        return None;
    }
    DateTime::from_timestamp(secs, nanos)
}

fn decode_gen_metadata(bytes: &[u8]) -> Option<ParsedGenMetadata> {
    let mut inner_bytes: Option<&[u8]> = None;
    visit_proto_fields(bytes, 0, |field_number, value| {
        if field_number == 1 {
            if let WireValue::Bytes(payload) = value {
                inner_bytes = Some(payload);
                return false;
            }
        }
        true
    })
    .ok()?;
    let inner = inner_bytes?;

    let mut result = ParsedGenMetadata {
        request_id: None,
        response_id: None,
        last_step_index: None,
        model_slug: None,
        display_name: None,
        input: 0,
        cache_write: 0,
        cache_read: 0,
        output: 0,
    };

    visit_proto_fields(inner, 1, |field_number, value| {
        match (field_number, value) {
            (4, WireValue::Bytes(usage_bytes)) => {
                let _ = visit_proto_fields(usage_bytes, 2, |u_field, u_val| {
                    match (u_field, u_val) {
                        (2, WireValue::Varint(v)) => result.input = v,
                        (3, WireValue::Varint(v)) => result.output = v,
                        (4, WireValue::Varint(v)) => result.cache_write = v,
                        (5, WireValue::Varint(v)) => result.cache_read = v,
                        (7, WireValue::Bytes(text)) => {
                            if let Ok(s) = std::str::from_utf8(text) {
                                let trimmed = s.trim();
                                if !trimmed.is_empty() {
                                    result.response_id = Some(trimmed.to_owned());
                                }
                            }
                        }
                        _ => {}
                    }
                    true
                });
            }
            (19, WireValue::Bytes(text)) => {
                if let Ok(s) = std::str::from_utf8(text) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        result.model_slug = Some(trimmed.to_owned());
                    }
                }
            }
            (20, WireValue::Bytes(entry_bytes)) => {
                let mut key: Option<&str> = None;
                let mut val: Option<&str> = None;
                let _ = visit_proto_fields(entry_bytes, 2, |e_field, e_val| {
                    match (e_field, e_val) {
                        (1, WireValue::Bytes(k)) => key = std::str::from_utf8(k).ok(),
                        (2, WireValue::Bytes(v)) => val = std::str::from_utf8(v).ok(),
                        _ => {}
                    }
                    true
                });
                match (key, val) {
                    (Some("last_step_index"), Some(raw)) => {
                        if let Ok(parsed) = raw.trim().parse::<i64>() {
                            result.last_step_index = Some(parsed);
                        }
                    }
                    (Some("request_id"), Some(raw)) => {
                        let trimmed = raw.trim();
                        if !trimmed.is_empty() {
                            result.request_id = Some(trimmed.to_owned());
                        }
                    }
                    _ => {}
                }
            }
            (21, WireValue::Bytes(text)) => {
                if let Ok(s) = std::str::from_utf8(text) {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        result.display_name = Some(trimmed.to_owned());
                    }
                }
            }
            _ => {}
        }
        true
    })
    .ok()?;

    Some(result)
}

enum WireValue<'a> {
    Varint(u64),
    Fixed64(#[allow(dead_code)] [u8; 8]),
    Bytes(&'a [u8]),
    Fixed32(#[allow(dead_code)] [u8; 4]),
}

fn visit_proto_fields<'a, F>(bytes: &'a [u8], depth: usize, mut visitor: F) -> Result<(), ()>
where
    F: FnMut(u32, WireValue<'a>) -> bool,
{
    if depth > MAX_PROTO_DEPTH {
        return Err(());
    }
    let mut cursor = 0;
    while cursor < bytes.len() {
        let tag = read_varint(bytes, &mut cursor)?;
        let field_number = u32::try_from(tag >> 3).map_err(|_| ())?;
        if field_number == 0 {
            return Err(());
        }
        let wire_type = (tag & 0x07) as u8;
        let value = match wire_type {
            0 => WireValue::Varint(read_varint(bytes, &mut cursor)?),
            1 => {
                let end = cursor.checked_add(8).ok_or(())?;
                let slice: [u8; 8] = bytes
                    .get(cursor..end)
                    .ok_or(())?
                    .try_into()
                    .map_err(|_| ())?;
                cursor = end;
                WireValue::Fixed64(slice)
            }
            2 => {
                let len = usize::try_from(read_varint(bytes, &mut cursor)?).map_err(|_| ())?;
                let end = cursor.checked_add(len).ok_or(())?;
                let slice = bytes.get(cursor..end).ok_or(())?;
                cursor = end;
                WireValue::Bytes(slice)
            }
            5 => {
                let end = cursor.checked_add(4).ok_or(())?;
                let slice: [u8; 4] = bytes
                    .get(cursor..end)
                    .ok_or(())?
                    .try_into()
                    .map_err(|_| ())?;
                cursor = end;
                WireValue::Fixed32(slice)
            }
            _ => return Err(()),
        };
        if !visitor(field_number, value) {
            break;
        }
    }
    Ok(())
}

fn read_varint(bytes: &[u8], cursor: &mut usize) -> Result<u64, ()> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    while *cursor < bytes.len() {
        let byte = bytes[*cursor];
        *cursor += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift >= 64 {
            return Err(());
        }
    }
    Err(())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use chrono::{TimeZone, Utc};
    use rusqlite::Connection;
    use tempfile::tempdir;

    use super::{scan_local_usage_in_dir, slug_from_display_name, strip_variant_suffix};
    use crate::{
        pricing::{ModelPricing, ModelRates, PricingCatalog, PricingSupplement},
        storage::Storage,
    };

    fn write_varint(out: &mut Vec<u8>, mut value: u64) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    fn field_varint(out: &mut Vec<u8>, field: u32, value: u64) {
        write_varint(out, u64::from(field) << 3);
        write_varint(out, value);
    }

    fn field_bytes(out: &mut Vec<u8>, field: u32, payload: &[u8]) {
        write_varint(out, (u64::from(field) << 3) | 2);
        write_varint(out, payload.len() as u64);
        out.extend_from_slice(payload);
    }

    fn encode_step_metadata(unix_seconds: i64, response_id: &str) -> Vec<u8> {
        let mut ts = Vec::new();
        field_varint(&mut ts, 1, unix_seconds as u64);
        let mut meta = Vec::new();
        field_bytes(&mut meta, 1, &ts);
        field_bytes(&mut meta, 35, response_id.as_bytes());
        meta
    }

    #[allow(clippy::too_many_arguments)]
    fn encode_gen_metadata(
        model_slug: Option<&str>,
        display_name: Option<&str>,
        request_id: &str,
        response_id: &str,
        last_step_index: i64,
        input: u64,
        cache_read: u64,
        output: u64,
    ) -> Vec<u8> {
        let mut usage = Vec::new();
        field_varint(&mut usage, 2, input);
        field_varint(&mut usage, 3, output);
        if cache_read > 0 {
            field_varint(&mut usage, 5, cache_read);
        }
        field_bytes(&mut usage, 7, response_id.as_bytes());

        let mut kv_step = Vec::new();
        field_bytes(&mut kv_step, 1, b"last_step_index");
        field_bytes(&mut kv_step, 2, last_step_index.to_string().as_bytes());

        let mut kv_req = Vec::new();
        field_bytes(&mut kv_req, 1, b"request_id");
        field_bytes(&mut kv_req, 2, request_id.as_bytes());

        let mut inner = Vec::new();
        field_bytes(&mut inner, 4, &usage);
        if let Some(slug) = model_slug {
            field_bytes(&mut inner, 19, slug.as_bytes());
        }
        field_bytes(&mut inner, 20, &kv_step);
        field_bytes(&mut inner, 20, &kv_req);
        if let Some(name) = display_name {
            field_bytes(&mut inner, 21, name.as_bytes());
        }

        let mut outer = Vec::new();
        field_bytes(&mut outer, 1, &inner);
        outer
    }

    fn test_pricing() -> ModelPricing {
        let mut openrouter_entries = HashMap::new();
        openrouter_entries.insert(
            "gemini-4-neon".to_owned(),
            ModelRates {
                input_per_million: 2.0,
                cache_write_per_million: 2.0,
                cache_read_per_million: 0.2,
                output_per_million: 10.0,
                ..ModelRates::new(2.0, 10.0)
            },
        );
        openrouter_entries.insert("gemini-4-hydrogen".to_owned(), ModelRates::new(1.0, 5.0));
        openrouter_entries.insert("gemini-4-carbon".to_owned(), ModelRates::new(0.5, 2.0));
        ModelPricing::with_openrouter(
            PricingSupplement::default(),
            PricingCatalog::default(),
            PricingCatalog {
                entries: openrouter_entries,
                retrieved_at: None,
            },
            PricingCatalog::default(),
        )
    }

    #[test]
    fn scans_protobuf_db_deduplicates_across_forks_and_normalizes_tiered_models() {
        let dir = tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("openquota.db")).unwrap();
        let conv_dir = dir.path().join("conversations");
        std::fs::create_dir_all(&conv_dir).unwrap();

        let now = Utc.with_ymd_and_hms(2026, 11, 26, 12, 0, 0).unwrap();
        let today_ts = Utc
            .with_ymd_and_hms(2026, 11, 26, 10, 0, 0)
            .unwrap()
            .timestamp();
        let yesterday_ts = Utc
            .with_ymd_and_hms(2026, 11, 25, 10, 0, 0)
            .unwrap()
            .timestamp();

        let create_db = |name: &str, rows: &[(i64, i64, Vec<u8>, Vec<u8>)]| {
            let conn = Connection::open(conv_dir.join(name)).unwrap();
            conn.execute(
                "CREATE TABLE steps (idx INTEGER PRIMARY KEY, metadata BLOB)",
                [],
            )
            .unwrap();
            conn.execute(
                "CREATE TABLE gen_metadata (idx INTEGER PRIMARY KEY, data BLOB)",
                [],
            )
            .unwrap();
            for (gidx, sidx, step_meta, gen_data) in rows {
                conn.execute(
                    "INSERT OR REPLACE INTO steps (idx, metadata) VALUES (?1, ?2)",
                    rusqlite::params![sidx, step_meta],
                )
                .unwrap();
                conn.execute(
                    "INSERT INTO gen_metadata (idx, data) VALUES (?1, ?2)",
                    rusqlite::params![gidx, gen_data],
                )
                .unwrap();
            }
        };

        let shared_gen = encode_gen_metadata(
            Some("gemini-4-neon"),
            Some("Gemini 4 Neon (XHigh)"),
            "req-shared-1",
            "resp-1",
            0,
            1_000_000,
            500_000,
            100_000,
        );
        let tiered_gen = encode_gen_metadata(
            Some("gemini-4-hydrogen-tiered-high"),
            Some("Gemini 4 Hydrogen (High)"),
            "req-tiered-2",
            "resp-2",
            1,
            200_000,
            0,
            50_000,
        );
        let display_only_gen = encode_gen_metadata(
            None,
            Some("Gemini 4 Carbon (High)"),
            "req-carbon-3",
            "resp-3",
            2,
            400_000,
            0,
            100_000,
        );

        // Main conversation DB
        create_db(
            "main.db",
            &[
                (
                    0,
                    0,
                    encode_step_metadata(today_ts, "resp-1"),
                    shared_gen.clone(),
                ),
                (1, 1, encode_step_metadata(today_ts, "resp-2"), tiered_gen),
                (
                    2,
                    2,
                    encode_step_metadata(yesterday_ts, "resp-3"),
                    display_only_gen,
                ),
            ],
        );
        // Forked subagent DB containing an exact duplicate of req-shared-1
        create_db(
            "fork.db",
            &[(0, 0, encode_step_metadata(today_ts, "resp-1"), shared_gen)],
        );

        let pricing = test_pricing();
        let history = scan_local_usage_in_dir(&storage, &conv_dir, now, &pricing).unwrap();

        // Today: shared_gen (1.6M tokens, $2.0 + $0.1 + $1.0 = $3.10) + tiered_gen (250k tokens, $0.20 + $0.25 = $0.45) = 1.85M tokens, $3.55
        let today = history.today.as_ref().expect("today usage must exist");
        assert_eq!(today.tokens, 1_850_000);
        assert!((today.estimated_cost_usd.unwrap() - 3.55).abs() < 1e-6);
        assert!(today.estimate_complete);

        // Yesterday: carbon (500k tokens, $0.20 + $0.20 = $0.40)
        let yesterday = history
            .yesterday
            .as_ref()
            .expect("yesterday usage must exist");
        assert_eq!(yesterday.tokens, 500_000);
        assert!((yesterday.estimated_cost_usd.unwrap() - 0.40).abs() < 1e-6);

        // Last 30 days: 2.35M tokens, $3.95 (no double counting from fork.db!)
        let last30 = history.last_30_days.as_ref().unwrap();
        assert_eq!(last30.tokens, 2_350_000);
        assert!((last30.estimated_cost_usd.unwrap() - 3.95).abs() < 1e-6);

        // Second scan hits cache and produces identical totals
        let cached = scan_local_usage_in_dir(&storage, &conv_dir, now, &pricing).unwrap();
        assert_eq!(cached.last_30_days.unwrap().tokens, 2_350_000);
    }

    #[test]
    fn normalizes_model_slugs_and_display_names() {
        assert_eq!(
            strip_variant_suffix("gemini-4-hydrogen-tiered-high"),
            Some("gemini-4-hydrogen")
        );
        assert_eq!(
            slug_from_display_name("Gemini 4 Carbon (High)").as_deref(),
            Some("gemini-4-carbon")
        );
        assert_eq!(
            slug_from_display_name("Claude Opus 4.6 (Thinking)").as_deref(),
            Some("claude-opus-4.6")
        );
    }
}
