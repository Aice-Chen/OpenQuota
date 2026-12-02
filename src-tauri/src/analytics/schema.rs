use std::collections::HashMap;

use rusqlite::{params, Connection, OptionalExtension};

use crate::{
    analytics::{collector::local_day_bounds_ms, models::AnalyticsStorageStats},
    storage::{Storage, StorageError},
};

const DAY_MS: i64 = 86_400_000;
const DISPOSABLE_REBUILD_MIN_VERSION: i64 = 3;
pub const ANALYTICS_SCHEMA_VERSION: i64 = 4;
const META_SCHEMA_VERSION: &str = "analytics_schema_version";
const META_CLEARED_BEFORE_MS: &str = "cleared_before_ms";

#[derive(Debug, Clone, Default)]
pub struct ClearDayBaseline {
    pub event_uid: String,
    pub day_start_ms: i64,
    pub uncached_input_tokens: u64,
    pub cache_write_tokens: u64,
    pub cache_read_tokens: u64,
    pub output_tokens: u64,
    pub reasoning_tokens: u64,
    pub turn_count: u64,
    pub estimated_cost_usd: f64,
}

pub fn initialize(connection: &Connection) -> Result<(), rusqlite::Error> {
    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS analytics_meta (
           key TEXT PRIMARY KEY,
           int_value INTEGER
         );",
    )?;

    let stored_version: Option<i64> = connection
        .query_row(
            "SELECT int_value FROM analytics_meta WHERE key = ?1",
            params![META_SCHEMA_VERSION],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten();

    let needs_disposable_rebuild = stored_version.unwrap_or(0) < DISPOSABLE_REBUILD_MIN_VERSION
        || (table_exists(connection, "analytics_ingested_files")?
            && (!has_column(connection, "analytics_ingested_files", "physical_path")?
                || !has_column(connection, "analytics_ingested_files", "event_count")?));

    if needs_disposable_rebuild {
        connection.execute_batch(
            "DROP TABLE IF EXISTS analytics_usage_events;
             DROP TABLE IF EXISTS analytics_ingested_files;",
        )?;
    }

    connection.execute_batch(
        "CREATE TABLE IF NOT EXISTS active_account_timeline (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           provider_family TEXT NOT NULL,
           provider_id TEXT NOT NULL,
           identity_key TEXT NOT NULL,
           started_at_ms INTEGER NOT NULL,
           last_verified_at_ms INTEGER NOT NULL,
           ended_at_ms INTEGER
         );
         CREATE INDEX IF NOT EXISTS idx_active_account_timeline_family_start
           ON active_account_timeline(provider_family, started_at_ms);

         CREATE TABLE IF NOT EXISTS analytics_ingested_files (
           source_key TEXT PRIMARY KEY,
           physical_path TEXT,
           size INTEGER NOT NULL,
           modified_nanos INTEGER NOT NULL,
           event_count INTEGER NOT NULL DEFAULT 0,
           ingested_at_ms INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_analytics_ingested_files_physical_path
           ON analytics_ingested_files(physical_path);

         CREATE TABLE IF NOT EXISTS analytics_usage_events (
           event_uid TEXT PRIMARY KEY,
           timestamp_ms INTEGER NOT NULL,
           family_id TEXT NOT NULL,
           source_track TEXT NOT NULL,
           isolated_account_id TEXT,
           isolated_identity_key TEXT,
           time_granularity TEXT NOT NULL DEFAULT 'exact',
           span_start_ms INTEGER,
           source_key TEXT NOT NULL,
           quota_pool TEXT NOT NULL,
           model TEXT NOT NULL,
           reasoning_effort TEXT NOT NULL,
           uncached_input_tokens INTEGER NOT NULL,
           cache_write_tokens INTEGER NOT NULL,
           cache_read_tokens INTEGER NOT NULL,
           output_tokens INTEGER NOT NULL,
           reasoning_tokens INTEGER NOT NULL,
           turn_count INTEGER NOT NULL,
           estimated_cost_usd REAL NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_analytics_usage_events_timestamp
           ON analytics_usage_events(timestamp_ms);
         CREATE INDEX IF NOT EXISTS idx_analytics_usage_events_family_timestamp
           ON analytics_usage_events(family_id, timestamp_ms);
         CREATE INDEX IF NOT EXISTS idx_analytics_usage_events_source_key
           ON analytics_usage_events(source_key);

         CREATE TABLE IF NOT EXISTS analytics_clear_day_baselines (
           event_uid TEXT PRIMARY KEY,
           day_start_ms INTEGER NOT NULL,
           uncached_input_tokens INTEGER NOT NULL,
           cache_write_tokens INTEGER NOT NULL,
           cache_read_tokens INTEGER NOT NULL,
           output_tokens INTEGER NOT NULL,
           reasoning_tokens INTEGER NOT NULL,
           turn_count INTEGER NOT NULL,
           estimated_cost_usd REAL NOT NULL
         );

         CREATE TABLE IF NOT EXISTS quota_observations (
           id INTEGER PRIMARY KEY AUTOINCREMENT,
           observed_at_ms INTEGER NOT NULL,
           provider_id TEXT NOT NULL,
           identity_key TEXT,
           family_id TEXT NOT NULL,
           quota_id TEXT NOT NULL,
           quota_label TEXT NOT NULL,
           plan TEXT,
           used_percent REAL NOT NULL,
           resets_at TEXT,
           period_seconds INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS idx_quota_observations_provider_quota_time
           ON quota_observations(provider_id, quota_id, observed_at_ms);",
    )?;

    if !needs_disposable_rebuild && stored_version.unwrap_or(0) < ANALYTICS_SCHEMA_VERSION {
        connection.execute_batch("SAVEPOINT analytics_schema_upgrade;")?;
        let migrate_result = (|| -> Result<(), rusqlite::Error> {
            if stored_version.unwrap_or(0) < 4 {
                migrate_v3_to_v4_antigravity_pools(connection)?;
            }
            upsert_schema_version(connection)?;
            Ok(())
        })();
        match migrate_result {
            Ok(()) => connection.execute_batch("RELEASE SAVEPOINT analytics_schema_upgrade;")?,
            Err(err) => {
                let _ = connection.execute_batch(
                    "ROLLBACK TO SAVEPOINT analytics_schema_upgrade;
                     RELEASE SAVEPOINT analytics_schema_upgrade;",
                );
                return Err(err);
            }
        }
    } else {
        upsert_schema_version(connection)?;
    }

    Ok(())
}

fn upsert_schema_version(connection: &Connection) -> Result<(), rusqlite::Error> {
    connection.execute(
        "INSERT INTO analytics_meta(key, int_value)
         VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET int_value = excluded.int_value",
        params![META_SCHEMA_VERSION, ANALYTICS_SCHEMA_VERSION],
    )?;
    Ok(())
}

fn migrate_v3_to_v4_antigravity_pools(connection: &Connection) -> Result<(), rusqlite::Error> {
    let distinct_models = {
        let mut statement = connection.prepare(
            "SELECT DISTINCT model
             FROM analytics_usage_events
             WHERE family_id = 'antigravity'
               AND quota_pool = 'antigravity_other'",
        )?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        rows.collect::<Result<Vec<_>, _>>()?
    };

    let mut update_pool = connection.prepare(
        "UPDATE analytics_usage_events
         SET quota_pool = ?1
         WHERE family_id = 'antigravity'
           AND quota_pool = 'antigravity_other'
           AND model = ?2",
    )?;
    for model in distinct_models {
        let reclassified = crate::analytics::collector::antigravity_quota_pool("", "", &model);
        if reclassified != "antigravity_other" {
            update_pool.execute(params![reclassified, model])?;
        }
    }

    connection.execute(
        "DELETE FROM analytics_ingested_files
         WHERE source_key LIKE 'shared:antigravity:%'
           AND EXISTS (
             SELECT 1 FROM analytics_usage_events e
             WHERE e.source_key = analytics_ingested_files.source_key
               AND e.family_id = 'antigravity'
               AND e.quota_pool = 'antigravity_other'
           )",
        [],
    )?;

    Ok(())
}

fn table_exists(connection: &Connection, table: &str) -> Result<bool, rusqlite::Error> {
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [table],
        |row| row.get::<_, bool>(0),
    )
}

fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool, rusqlite::Error> {
    let mut statement = connection.prepare(&format!("PRAGMA table_info({table})"))?;
    let columns = statement
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(columns.iter().any(|name| name == column))
}

pub fn load_cleared_before_ms(storage: &Storage) -> Result<Option<i64>, StorageError> {
    storage.with_connection(|connection| {
        connection
            .query_row(
                "SELECT int_value FROM analytics_meta WHERE key = ?1",
                params![META_CLEARED_BEFORE_MS],
                |row| row.get::<_, Option<i64>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(StorageError::from)
    })
}

pub fn load_clear_day_baselines(
    storage: &Storage,
) -> Result<HashMap<String, ClearDayBaseline>, StorageError> {
    storage.with_connection(|connection| {
        let mut stmt = connection.prepare(
            "SELECT event_uid, day_start_ms,
                    uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                    output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
             FROM analytics_clear_day_baselines",
        )?;
        let rows = stmt
            .query_map([], |row| {
                let uid: String = row.get(0)?;
                Ok((
                    uid.clone(),
                    ClearDayBaseline {
                        event_uid: uid,
                        day_start_ms: row.get(1)?,
                        uncached_input_tokens: u64::try_from(row.get::<_, i64>(2)?).unwrap_or(0),
                        cache_write_tokens: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
                        cache_read_tokens: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                        output_tokens: u64::try_from(row.get::<_, i64>(5)?).unwrap_or(0),
                        reasoning_tokens: u64::try_from(row.get::<_, i64>(6)?).unwrap_or(0),
                        turn_count: u64::try_from(row.get::<_, i64>(7)?).unwrap_or(0),
                        estimated_cost_usd: row.get(8)?,
                    },
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok(rows)
    })
}

pub fn prune_retention(
    storage: &Storage,
    retention_days: u32,
    now_ms: i64,
) -> Result<(), StorageError> {
    if retention_days == 0 {
        return Ok(());
    }
    let cutoff_ms = now_ms.saturating_sub(i64::from(retention_days).saturating_mul(DAY_MS));
    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        tx.execute(
            "DELETE FROM analytics_usage_events WHERE timestamp_ms < ?1",
            params![cutoff_ms],
        )?;
        tx.execute(
            "DELETE FROM quota_observations WHERE observed_at_ms < ?1",
            params![cutoff_ms],
        )?;
        tx.execute(
            "DELETE FROM active_account_timeline
             WHERE ended_at_ms IS NOT NULL AND ended_at_ms < ?1",
            params![cutoff_ms],
        )?;
        tx.execute(
            "DELETE FROM analytics_clear_day_baselines WHERE day_start_ms < ?1",
            params![cutoff_ms],
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub fn clear_ingested_file_watermarks(storage: &Storage) -> Result<(), StorageError> {
    storage.with_connection(|connection| {
        connection.execute("DELETE FROM analytics_ingested_files", [])?;
        Ok(())
    })
}

pub fn storage_stats(
    storage: &Storage,
    retention_days: u32,
) -> Result<AnalyticsStorageStats, StorageError> {
    storage.with_connection(|connection| {
        let earliest_bucket_start_ms: Option<i64> = connection.query_row(
            "SELECT MIN(ts) FROM (
               SELECT MIN(timestamp_ms) AS ts FROM analytics_usage_events
               UNION ALL
               SELECT MIN(observed_at_ms) AS ts FROM quota_observations
             ) WHERE ts IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        let latest_bucket_start_ms: Option<i64> = connection.query_row(
            "SELECT MAX(ts) FROM (
               SELECT MAX(timestamp_ms) AS ts FROM analytics_usage_events
               UNION ALL
               SELECT MAX(observed_at_ms) AS ts FROM quota_observations
             ) WHERE ts IS NOT NULL",
            [],
            |row| row.get(0),
        )?;
        let total_rollup_rows: i64 =
            connection.query_row("SELECT COUNT(*) FROM analytics_usage_events", [], |row| {
                row.get(0)
            })?;
        let total_quota_observations: i64 =
            connection.query_row("SELECT COUNT(*) FROM quota_observations", [], |row| {
                row.get(0)
            })?;
        let active_timeline_segments: i64 =
            connection.query_row("SELECT COUNT(*) FROM active_account_timeline", [], |row| {
                row.get(0)
            })?;

        Ok(AnalyticsStorageStats {
            retention_days,
            earliest_bucket_start_ms,
            latest_bucket_start_ms,
            total_rollup_rows: u64::try_from(total_rollup_rows).unwrap_or(0),
            total_quota_observations: u64::try_from(total_quota_observations).unwrap_or(0),
            active_timeline_segments: u64::try_from(active_timeline_segments).unwrap_or(0),
        })
    })
}

fn local_day_start_for_ms(now_ms: i64) -> i64 {
    if let Some(utc_dt) = chrono::DateTime::from_timestamp_millis(now_ms) {
        let local_date = utc_dt.with_timezone(&chrono::Local).date_naive();
        if let Some((start_ms, _)) = local_day_bounds_ms(local_date) {
            return start_ms;
        }
    }
    now_ms.div_euclid(DAY_MS) * DAY_MS
}

pub fn clear_historical_data(
    storage: &Storage,
    retention_days: u32,
    now_ms: i64,
    live_day_snapshots: &[ClearDayBaseline],
) -> Result<AnalyticsStorageStats, StorageError> {
    let clear_day_start_ms = local_day_start_for_ms(now_ms);
    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        tx.execute(
            "DELETE FROM analytics_clear_day_baselines WHERE day_start_ms < ?1",
            params![clear_day_start_ms],
        )?;
        tx.execute(
            "INSERT INTO analytics_clear_day_baselines (
               event_uid, day_start_ms,
               uncached_input_tokens, cache_write_tokens, cache_read_tokens,
               output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
             )
             SELECT event_uid, timestamp_ms,
                    uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                    output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
             FROM analytics_usage_events
             WHERE time_granularity = 'day' AND timestamp_ms = ?1
             ON CONFLICT(event_uid) DO UPDATE SET
               day_start_ms = excluded.day_start_ms,
               uncached_input_tokens = analytics_clear_day_baselines.uncached_input_tokens + excluded.uncached_input_tokens,
               cache_write_tokens = analytics_clear_day_baselines.cache_write_tokens + excluded.cache_write_tokens,
               cache_read_tokens = analytics_clear_day_baselines.cache_read_tokens + excluded.cache_read_tokens,
               output_tokens = analytics_clear_day_baselines.output_tokens + excluded.output_tokens,
               reasoning_tokens = analytics_clear_day_baselines.reasoning_tokens + excluded.reasoning_tokens,
               turn_count = analytics_clear_day_baselines.turn_count + excluded.turn_count,
               estimated_cost_usd = analytics_clear_day_baselines.estimated_cost_usd + excluded.estimated_cost_usd",
            params![clear_day_start_ms],
        )?;
        for snap in live_day_snapshots {
            if snap.day_start_ms != clear_day_start_ms {
                continue;
            }
            tx.execute(
                "INSERT INTO analytics_clear_day_baselines (
                   event_uid, day_start_ms,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                 ON CONFLICT(event_uid) DO UPDATE SET
                   day_start_ms = excluded.day_start_ms,
                   uncached_input_tokens = MAX(analytics_clear_day_baselines.uncached_input_tokens, excluded.uncached_input_tokens),
                   cache_write_tokens = MAX(analytics_clear_day_baselines.cache_write_tokens, excluded.cache_write_tokens),
                   cache_read_tokens = MAX(analytics_clear_day_baselines.cache_read_tokens, excluded.cache_read_tokens),
                   output_tokens = MAX(analytics_clear_day_baselines.output_tokens, excluded.output_tokens),
                   reasoning_tokens = MAX(analytics_clear_day_baselines.reasoning_tokens, excluded.reasoning_tokens),
                   turn_count = MAX(analytics_clear_day_baselines.turn_count, excluded.turn_count),
                   estimated_cost_usd = MAX(analytics_clear_day_baselines.estimated_cost_usd, excluded.estimated_cost_usd)",
                params![
                    snap.event_uid,
                    snap.day_start_ms,
                    snap.uncached_input_tokens as i64,
                    snap.cache_write_tokens as i64,
                    snap.cache_read_tokens as i64,
                    snap.output_tokens as i64,
                    snap.reasoning_tokens as i64,
                    snap.turn_count as i64,
                    snap.estimated_cost_usd,
                ],
            )?;
        }

        tx.execute("DELETE FROM analytics_usage_events", [])?;
        tx.execute("DELETE FROM analytics_ingested_files", [])?;
        tx.execute("DELETE FROM quota_observations", [])?;
        tx.execute(
            "DELETE FROM active_account_timeline WHERE ended_at_ms IS NOT NULL",
            [],
        )?;
        tx.execute(
            "UPDATE active_account_timeline
             SET started_at_ms = MAX(started_at_ms, ?1),
                 last_verified_at_ms = MAX(last_verified_at_ms, ?1)
             WHERE ended_at_ms IS NULL",
            params![now_ms],
        )?;
        tx.execute(
            "INSERT INTO analytics_meta(key, int_value)
             VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET
               int_value = CASE
                 WHEN analytics_meta.int_value IS NULL THEN excluded.int_value
                 ELSE MAX(analytics_meta.int_value, excluded.int_value)
               END",
            params![META_CLEARED_BEFORE_MS, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    })?;
    storage_stats(storage, retention_days)
}
