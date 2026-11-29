use std::collections::{HashMap, HashSet};

use rusqlite::{params, Transaction};

use crate::{
    providers::{
        antigravity::{self, AntigravityProvider},
        claude::{self, ClaudeProvider},
        codex::{self, CodexProvider},
        provider_family, ProviderRegistry,
    },
    storage::{Storage, StorageError, PRIMARY_CLEARED_IDENTITY},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineSegment {
    pub id: i64,
    pub provider_family: String,
    pub provider_id: String,
    pub identity_key: String,
    pub started_at_ms: i64,
    pub last_verified_at_ms: i64,
    pub ended_at_ms: Option<i64>,
}

pub fn is_shared_log_multi_account_family(family_id: &str, registry: &ProviderRegistry) -> bool {
    matches!(family_id, "antigravity" | "claude" | "codex")
        || registry.supports_multi_account_management(family_id)
}

pub fn reconcile_active_accounts(
    storage: &Storage,
    registry: &ProviderRegistry,
    now_ms: i64,
) -> Result<(), StorageError> {
    reconcile_active_accounts_with_hint(storage, registry, now_ms, None)
}

pub fn reconcile_refreshed_provider(
    storage: &Storage,
    registry: &ProviderRegistry,
    provider_id: &str,
    refreshed_identity: Option<&str>,
    observed_wall_ms: i64,
) -> Result<(), StorageError> {
    let family = provider_family(provider_id);
    if !is_shared_log_multi_account_family(family, registry) {
        return Ok(());
    }
    let active = resolve_family_live_active_account(
        family,
        registry,
        Some((provider_id, refreshed_identity)),
    );
    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        reconcile_family_in_tx(
            &tx,
            family,
            active
                .as_ref()
                .map(|(pid, id_key)| (pid.as_str(), id_key.as_str())),
            observed_wall_ms,
        )?;
        tx.commit()?;
        Ok(())
    })
}

pub fn reconcile_active_accounts_with_hint(
    storage: &Storage,
    registry: &ProviderRegistry,
    now_ms: i64,
    refreshed_hint: Option<(&str, Option<&str>)>,
) -> Result<(), StorageError> {
    let catalog = registry.catalog();
    let mut families = HashSet::<String>::new();
    for def in &catalog.providers {
        let fam = provider_family(&def.id);
        if is_shared_log_multi_account_family(fam, registry) {
            families.insert(fam.to_owned());
        }
    }
    if families.is_empty() {
        return Ok(());
    }

    let mut active_by_family = HashMap::<String, Option<(String, String)>>::new();
    for fam in &families {
        active_by_family.insert(
            fam.clone(),
            resolve_family_live_active_account(fam, registry, refreshed_hint),
        );
    }

    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        for (fam, active) in &active_by_family {
            reconcile_family_in_tx(
                &tx,
                fam,
                active
                    .as_ref()
                    .map(|(pid, id_key)| (pid.as_str(), id_key.as_str())),
                now_ms,
            )?;
        }
        tx.commit()?;
        Ok(())
    })
}

fn resolve_family_live_active_account(
    family: &str,
    registry: &ProviderRegistry,
    refreshed_hint: Option<(&str, Option<&str>)>,
) -> Option<(String, String)> {
    let catalog = registry.catalog();
    let mut family_runtimes = Vec::new();
    for def in &catalog.providers {
        if provider_family(&def.id) == family {
            if let Some(rt) = registry.runtime(&def.id) {
                family_runtimes.push((def.id.clone(), rt));
            }
        }
    }
    if family_runtimes.is_empty() {
        return None;
    }

    let claude_runtimes = family_runtimes
        .iter()
        .filter_map(|(_, rt)| {
            rt.as_any()
                .and_then(|any| any.downcast_ref::<ClaudeProvider>())
        })
        .collect::<Vec<_>>();
    if !claude_runtimes.is_empty() {
        return claude::probe_live_active_for_family(&claude_runtimes)
            .filter(|(pid, id)| is_valid_active_pair(pid, id));
    }

    let codex_runtimes = family_runtimes
        .iter()
        .filter_map(|(_, rt)| {
            rt.as_any()
                .and_then(|any| any.downcast_ref::<CodexProvider>())
        })
        .collect::<Vec<_>>();
    if !codex_runtimes.is_empty() {
        return codex::probe_live_active_for_family(&codex_runtimes)
            .filter(|(pid, id)| is_valid_active_pair(pid, id));
    }

    let antigravity_runtimes = family_runtimes
        .iter()
        .filter_map(|(_, rt)| {
            rt.as_any()
                .and_then(|any| any.downcast_ref::<AntigravityProvider>())
        })
        .collect::<Vec<_>>();
    if !antigravity_runtimes.is_empty() {
        return antigravity::probe_live_active_for_family(&antigravity_runtimes)
            .filter(|(pid, id)| is_valid_active_pair(pid, id));
    }

    let mut best: Option<(String, String, bool)> = None;
    for (def_id, runtime) in &family_runtimes {
        if !runtime.is_active_account() {
            continue;
        }
        let identity = runtime
            .account_identity()
            .or_else(|| runtime.cache_identity().resolved_value().map(str::to_owned))
            .or_else(|| {
                refreshed_hint
                    .filter(|(pid, _)| *pid == def_id)
                    .and_then(|(_, hint_id)| hint_id.map(str::to_owned))
            })
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty() && s != PRIMARY_CLEARED_IDENTITY);
        let Some(identity_key) = identity else {
            continue;
        };
        let is_primary = def_id == family;
        match &best {
            None => best = Some((def_id.clone(), identity_key, is_primary)),
            Some((_, _, prev_primary)) if !*prev_primary && is_primary => {
                best = Some((def_id.clone(), identity_key, is_primary));
            }
            _ => {}
        }
    }
    best.map(|(provider_id, identity_key, _)| (provider_id, identity_key))
}

fn is_valid_active_pair(provider_id: &str, identity_key: &str) -> bool {
    !provider_id.trim().is_empty()
        && !identity_key.trim().is_empty()
        && identity_key != PRIMARY_CLEARED_IDENTITY
}

#[cfg(test)]
pub fn reconcile_family_direct(
    storage: &Storage,
    family_id: &str,
    active_account: Option<(&str, &str)>,
    now_ms: i64,
) -> Result<(), StorageError> {
    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        reconcile_family_in_tx(&tx, family_id, active_account, now_ms)?;
        tx.commit()?;
        Ok(())
    })
}

fn reconcile_family_in_tx(
    tx: &Transaction<'_>,
    family_id: &str,
    active_account: Option<(&str, &str)>,
    now_ms: i64,
) -> Result<(), rusqlite::Error> {
    let open_rows = {
        let mut stmt = tx.prepare(
            "SELECT id, provider_id, identity_key, started_at_ms, last_verified_at_ms
             FROM active_account_timeline
             WHERE provider_family = ?1 AND ended_at_ms IS NULL
             ORDER BY started_at_ms DESC, id DESC",
        )?;
        let rows = stmt
            .query_map([family_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };

    for extra in open_rows.iter().skip(1) {
        tx.execute(
            "UPDATE active_account_timeline SET ended_at_ms = ?2 WHERE id = ?1",
            params![extra.0, extra.4],
        )?;
    }

    let active_clean = active_account.filter(|(pid, id_key)| is_valid_active_pair(pid, id_key));

    match (open_rows.first(), active_clean) {
        (Some((open_id, _, open_identity, _, open_verified)), Some((active_pid, active_id))) => {
            if open_identity == active_id {
                let next_verified = (*open_verified).max(now_ms);
                tx.execute(
                    "UPDATE active_account_timeline
                     SET provider_id = ?2, last_verified_at_ms = ?3
                     WHERE id = ?1",
                    params![open_id, active_pid, next_verified],
                )?;
            } else {
                tx.execute(
                    "UPDATE active_account_timeline
                     SET ended_at_ms = last_verified_at_ms
                     WHERE id = ?1",
                    params![open_id],
                )?;
                let start_ms = now_ms.max(*open_verified);
                tx.execute(
                    "INSERT INTO active_account_timeline(
                       provider_family, provider_id, identity_key,
                       started_at_ms, last_verified_at_ms, ended_at_ms
                     ) VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                    params![family_id, active_pid, active_id, start_ms],
                )?;
            }
        }
        (Some((open_id, _, _, _, _)), None) => {
            tx.execute(
                "UPDATE active_account_timeline
                 SET ended_at_ms = last_verified_at_ms
                 WHERE id = ?1",
                params![open_id],
            )?;
        }
        (None, Some((active_pid, active_id))) => {
            tx.execute(
                "INSERT INTO active_account_timeline(
                   provider_family, provider_id, identity_key,
                   started_at_ms, last_verified_at_ms, ended_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?4, NULL)",
                params![family_id, active_pid, active_id, now_ms],
            )?;
        }
        (None, None) => {}
    }

    Ok(())
}

pub fn close_provider_timeline_segments(
    storage: &Storage,
    provider_id: &str,
) -> Result<(), StorageError> {
    storage.with_connection(|connection| {
        connection.execute(
            "UPDATE active_account_timeline
             SET ended_at_ms = last_verified_at_ms
             WHERE provider_id = ?1 AND ended_at_ms IS NULL",
            params![provider_id],
        )?;
        Ok(())
    })
}

pub fn promote_account_history(
    storage: &Storage,
    registry: Option<&ProviderRegistry>,
    from_provider_id: &str,
    to_provider_id: &str,
) -> Result<(), StorageError> {
    if from_provider_id == to_provider_id {
        return Ok(());
    }
    let family = provider_family(to_provider_id).to_owned();
    let runtime_source_id = registry
        .and_then(|reg| reg.runtime(from_provider_id))
        .and_then(|rt| rt.account_identity())
        .filter(|id| !id.is_empty() && id != PRIMARY_CLEARED_IDENTITY);
    let runtime_target_id = registry
        .and_then(|reg| reg.runtime(to_provider_id))
        .and_then(|rt| rt.account_identity())
        .filter(|id| !id.is_empty() && id != PRIMARY_CLEARED_IDENTITY);

    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;

        let mut source_identities = HashSet::<String>::new();
        if let Some(id) = runtime_source_id {
            source_identities.insert(id);
        }
        {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT identity_key FROM active_account_timeline WHERE provider_id = ?1
                 UNION
                 SELECT DISTINCT identity_key FROM quota_observations
                 WHERE provider_id = ?1 AND identity_key IS NOT NULL
                 UNION
                 SELECT DISTINCT isolated_identity_key FROM analytics_usage_events
                 WHERE isolated_account_id = ?1 AND isolated_identity_key IS NOT NULL
                 UNION
                 SELECT DISTINCT identity_key FROM provider_account_records
                 WHERE provider_id = ?1",
            )?;
            let rows = stmt
                .query_map([from_provider_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for id_key in rows {
                if !id_key.is_empty() && id_key != PRIMARY_CLEARED_IDENTITY {
                    source_identities.insert(id_key);
                }
            }
        }
        if source_identities.is_empty() {
            if let Some(id) = runtime_target_id {
                source_identities.insert(id);
            } else {
                let mut stmt = tx.prepare(
                    "SELECT identity_key FROM provider_account_records
                     WHERE provider_id = ?1 AND identity_key != ?2",
                )?;
                let rows = stmt
                    .query_map(params![to_provider_id, PRIMARY_CLEARED_IDENTITY], |row| {
                        row.get::<_, String>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for id_key in rows {
                    if !id_key.is_empty() {
                        source_identities.insert(id_key);
                    }
                }
            }
        }

        let displaced_identities = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT identity_key FROM active_account_timeline WHERE provider_id = ?1
                 UNION
                 SELECT DISTINCT identity_key FROM quota_observations
                 WHERE provider_id = ?1 AND identity_key IS NOT NULL
                 UNION
                 SELECT DISTINCT isolated_identity_key FROM analytics_usage_events
                 WHERE isolated_account_id = ?1 AND isolated_identity_key IS NOT NULL",
            )?;
            let rows = stmt
                .query_map([to_provider_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            rows.into_iter()
                .filter(|id_key| {
                    !id_key.is_empty()
                        && id_key != PRIMARY_CLEARED_IDENTITY
                        && !source_identities.contains(id_key)
                })
                .collect::<Vec<_>>()
        };

        for old_identity in &displaced_identities {
            let archived_id =
                archived_slot_id(&family, old_identity, from_provider_id, to_provider_id);
            tx.execute(
                "UPDATE active_account_timeline
                 SET ended_at_ms = COALESCE(ended_at_ms, last_verified_at_ms),
                     provider_id = ?3
                 WHERE provider_id = ?1 AND identity_key = ?2",
                params![to_provider_id, old_identity, archived_id],
            )?;
            tx.execute(
                "UPDATE quota_observations
                 SET provider_id = ?3
                 WHERE provider_id = ?1 AND identity_key = ?2",
                params![to_provider_id, old_identity, archived_id],
            )?;
            tx.execute(
                "UPDATE analytics_usage_events
                 SET isolated_account_id = ?3
                 WHERE isolated_account_id = ?1 AND isolated_identity_key = ?2",
                params![to_provider_id, old_identity, archived_id],
            )?;
        }

        let fallback_archived = displaced_identities
            .first()
            .map(|id| archived_slot_id(&family, id, from_provider_id, to_provider_id))
            .unwrap_or_else(|| {
                archived_slot_id(
                    &family,
                    &format!("displaced:{to_provider_id}"),
                    from_provider_id,
                    to_provider_id,
                )
            });
        tx.execute(
            "UPDATE analytics_usage_events
             SET isolated_account_id = ?2
             WHERE isolated_account_id = ?1 AND isolated_identity_key IS NULL",
            params![to_provider_id, fallback_archived],
        )?;
        tx.execute(
            "UPDATE quota_observations
             SET provider_id = ?2
             WHERE provider_id = ?1 AND identity_key IS NULL",
            params![to_provider_id, fallback_archived],
        )?;

        tx.execute(
            "UPDATE active_account_timeline SET provider_id = ?2 WHERE provider_id = ?1",
            params![from_provider_id, to_provider_id],
        )?;
        tx.execute(
            "UPDATE analytics_usage_events SET isolated_account_id = ?2 WHERE isolated_account_id = ?1",
            params![from_provider_id, to_provider_id],
        )?;
        tx.execute(
            "UPDATE quota_observations SET provider_id = ?2 WHERE provider_id = ?1",
            params![from_provider_id, to_provider_id],
        )?;

        tx.commit()?;
        Ok(())
    })
}

pub fn archived_slot_id(
    family: &str,
    identity: &str,
    from_provider_id: &str,
    to_provider_id: &str,
) -> String {
    let hex_prefix: String = identity
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    let base_suffix = if hex_prefix.len() == 8 {
        hex_prefix
    } else {
        crate::hashing::sha256_hex(identity.as_bytes())[..8].to_owned()
    };
    let candidate = format!("{family}@{base_suffix}");
    if candidate != from_provider_id && candidate != to_provider_id {
        return candidate;
    }
    let alt = crate::hashing::sha256_hex(format!("archived:{identity}").as_bytes())[..8].to_owned();
    format!("{family}@{alt}")
}

pub fn load_timeline_by_family(
    storage: &Storage,
) -> Result<HashMap<String, Vec<TimelineSegment>>, StorageError> {
    storage.with_connection(|connection| {
        let mut stmt = connection.prepare(
            "SELECT id, provider_family, provider_id, identity_key,
                    started_at_ms, last_verified_at_ms, ended_at_ms
             FROM active_account_timeline
             ORDER BY provider_family ASC, started_at_ms ASC, id ASC",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok(TimelineSegment {
                    id: row.get(0)?,
                    provider_family: row.get(1)?,
                    provider_id: row.get(2)?,
                    identity_key: row.get(3)?,
                    started_at_ms: row.get(4)?,
                    last_verified_at_ms: row.get(5)?,
                    ended_at_ms: row.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        let mut map = HashMap::<String, Vec<TimelineSegment>>::new();
        for segment in rows {
            map.entry(segment.provider_family.clone())
                .or_default()
                .push(segment);
        }
        Ok(map)
    })
}

pub fn resolve_shared_timestamp(segments: &[TimelineSegment], timestamp_ms: i64) -> Option<&str> {
    let upper = segments.partition_point(|seg| seg.started_at_ms <= timestamp_ms);
    for seg in segments[..upper].iter().rev() {
        let effective_end = seg.ended_at_ms.unwrap_or(seg.last_verified_at_ms);
        if timestamp_ms <= effective_end {
            return Some(seg.provider_id.as_str());
        }
    }
    None
}

pub fn resolve_shared_span(
    segments: &[TimelineSegment],
    start_ms: i64,
    end_ms: i64,
) -> Option<&str> {
    let lo = start_ms.min(end_ms);
    let hi = start_ms.max(end_ms);
    let mut matching = Vec::<TimelineSegment>::new();
    let mut owner: Option<(&str, &str)> = None;

    for seg in segments {
        let seg_end = seg.ended_at_ms.unwrap_or(seg.last_verified_at_ms);
        if seg_end < lo || seg.started_at_ms > hi {
            continue;
        }
        match owner {
            None => owner = Some((seg.provider_id.as_str(), seg.identity_key.as_str())),
            Some((pid, id_key))
                if pid == seg.provider_id.as_str() && id_key == seg.identity_key.as_str() => {}
            Some(_) => return None,
        }
        matching.push(seg.clone());
    }

    let (provider_id, _) = owner?;
    if has_timeline_gap_in_window(&matching, lo, hi) {
        return None;
    }
    Some(provider_id)
}

pub fn has_timeline_gap_in_window(
    segments: &[TimelineSegment],
    window_start_ms: i64,
    window_end_ms: i64,
) -> bool {
    if window_end_ms < window_start_ms {
        return true;
    }
    let mut clipped = Vec::<(i64, i64)>::new();
    for seg in segments {
        let seg_end = seg.ended_at_ms.unwrap_or(seg.last_verified_at_ms);
        if seg_end < window_start_ms || seg.started_at_ms > window_end_ms {
            continue;
        }
        let start = seg.started_at_ms.max(window_start_ms);
        let end = seg_end.min(window_end_ms);
        if start <= end {
            clipped.push((start, end));
        }
    }
    if clipped.is_empty() {
        return true;
    }
    clipped.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut merged = Vec::<(i64, i64)>::with_capacity(clipped.len());
    for (start, end) in clipped {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    !(merged.len() == 1 && merged[0].0 <= window_start_ms && merged[0].1 >= window_end_ms)
}
