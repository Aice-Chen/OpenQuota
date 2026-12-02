use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Days, Local, NaiveDate, TimeZone, Utc};
use rusqlite::{params, OptionalExtension};

use crate::{
    analytics::schema::ClearDayBaseline,
    hashing::sha256_hex,
    pricing::{ModelPricing, TokenBreakdown},
    providers::{
        antigravity,
        claude::{self, cage::CageAccountTarget, ClaudeProvider},
        codex, grok,
        log_usage::{load_or_parse_log, LogFileFingerprint},
        opencode, pi_usage, ProviderRegistry,
    },
    storage::{Storage, StorageError},
};

const DAY_MS: i64 = 86_400_000;
pub const TRACK_ISOLATED: &str = "isolated";
pub const TRACK_SHARED: &str = "shared";
pub const TRACK_UNATTRIBUTED: &str = "unattributed";

pub const GRANULARITY_EXACT: &str = "exact";
pub const GRANULARITY_INFERRED: &str = "inferred";
pub const GRANULARITY_DAY: &str = "day";

const CLEAR_SNAPSHOT_MARKER_PREFIX: &str = "__clear_snapshot__:";

#[derive(Debug, Clone)]
pub struct IsolatedRootSource {
    pub identity_key: String,
    pub fallback_account_id: Option<String>,
    pub roots: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct IsolatedCageSource {
    pub identity_key: String,
    pub fallback_account_id: Option<String>,
    pub target: CageAccountTarget,
}

#[derive(Debug, Clone, Default)]
pub struct CollectorSources {
    pub antigravity_dirs: Vec<PathBuf>,
    pub claude_shared_roots: Vec<PathBuf>,
    pub claude_unattributed_roots: Vec<PathBuf>,
    pub claude_isolated_roots: Vec<IsolatedRootSource>,
    pub claude_cage_targets: Vec<IsolatedCageSource>,
    pub codex_shared_homes: Vec<PathBuf>,
    pub codex_isolated_homes: Vec<IsolatedRootSource>,
    pub grok_log_paths: Vec<PathBuf>,
    pub opencode_db_paths: Vec<PathBuf>,
    pub pi_session_dirs: Vec<PathBuf>,
}

impl CollectorSources {
    pub fn discover(registry: &ProviderRegistry, app_data_dir: &Path) -> Self {
        let mut claude_isolated_roots = Vec::<IsolatedRootSource>::new();
        let mut claude_cage_targets = Vec::<IsolatedCageSource>::new();
        let codex_isolated_homes = Vec::<IsolatedRootSource>::new();

        for def in &registry.catalog().providers {
            let Some(runtime) = registry.runtime(&def.id) else {
                continue;
            };
            if let Some(claude_provider) = runtime
                .as_any()
                .and_then(|any| any.downcast_ref::<ClaudeProvider>())
            {
                if let Some(source) = claude_provider.isolated_analytics_source() {
                    if !source.log_roots.is_empty() {
                        let identity_key = source
                            .identity_key
                            .clone()
                            .unwrap_or_else(|| stable_roots_identity(&source.log_roots));
                        claude_isolated_roots.push(IsolatedRootSource {
                            identity_key,
                            fallback_account_id: Some(source.provider_id.clone()),
                            roots: source.log_roots,
                        });
                    }
                    if let Some(target) = source.cage_target {
                        let identity_key = target.analytics_identity.clone();
                        claude_cage_targets.push(IsolatedCageSource {
                            identity_key,
                            fallback_account_id: Some(source.provider_id),
                            target,
                        });
                    }
                }
            }
        }

        for (identity_key, archive_root) in
            claude::archived_isolated_analytics_sources(app_data_dir)
        {
            claude_isolated_roots.push(IsolatedRootSource {
                identity_key,
                fallback_account_id: None,
                roots: vec![archive_root],
            });
        }

        Self {
            antigravity_dirs: vec![antigravity::local_usage::default_conversations_directory()],
            claude_shared_roots: claude::local_usage::standard_log_roots(),
            claude_unattributed_roots: Vec::new(),
            claude_isolated_roots,
            claude_cage_targets,
            codex_shared_homes: codex::local_usage::default_codex_homes(),
            codex_isolated_homes,
            grok_log_paths: vec![grok::local_usage::default_grok_log_path()],
            opencode_db_paths: opencode::scanner::default_database_files(),
            pi_session_dirs: vec![pi_usage::default_pi_sessions_directory()],
        }
    }
}

pub fn snapshot_registry_slots(registry: &ProviderRegistry) -> Vec<(String, u64, Option<String>)> {
    let mut items = Vec::new();
    for def in &registry.catalog().providers {
        if let Some(rt) = registry.runtime(&def.id) {
            let live_id = rt
                .as_any()
                .and_then(|any| any.downcast_ref::<ClaudeProvider>())
                .and_then(ClaudeProvider::live_analytics_identity)
                .or_else(|| rt.account_identity());
            items.push((def.id.clone(), rt.slot_epoch(), live_id));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    items
}

pub fn snapshot_live_cage_day_baselines(
    sources: &CollectorSources,
    pricing: &ModelPricing,
    now_ms: i64,
) -> Vec<ClearDayBaseline> {
    let clear_day_start_ms = if let Some(utc_dt) = DateTime::from_timestamp_millis(now_ms) {
        let local_date = utc_dt.with_timezone(&Local).date_naive();
        local_day_bounds_ms(local_date)
            .map(|(s, _)| s)
            .unwrap_or_else(|| now_ms.div_euclid(DAY_MS) * DAY_MS)
    } else {
        now_ms.div_euclid(DAY_MS) * DAY_MS
    };

    let normalized = normalize_claude_sources(
        &sources.claude_shared_roots,
        &sources.claude_unattributed_roots,
        &sources.claude_isolated_roots,
        &sources.claude_cage_targets,
    );

    let mut out = vec![ClearDayBaseline {
        event_uid: format!("{CLEAR_SNAPSHOT_MARKER_PREFIX}{clear_day_start_ms}"),
        day_start_ms: clear_day_start_ms,
        ..ClearDayBaseline::default()
    }];

    for src in &normalized.cage_targets {
        let Some((_, rows)) = claude::cage::extract_cage_target_usage(&src.target, pricing) else {
            continue;
        };
        for (idx, row) in rows.into_iter().enumerate() {
            let Some((day_start_ms, _)) = local_day_bounds_ms(row.date) else {
                continue;
            };
            if day_start_ms != clear_day_start_ms {
                continue;
            }
            let uid = cage_day_event_uid(&src.identity_key, row.date, &row.model, &row.source, idx);
            out.push(ClearDayBaseline {
                event_uid: uid,
                day_start_ms,
                uncached_input_tokens: row.input_tokens,
                cache_write_tokens: row.cache_write_tokens,
                cache_read_tokens: row.cache_read_tokens,
                output_tokens: row.output_tokens,
                reasoning_tokens: 0,
                turn_count: 1,
                estimated_cost_usd: row.estimated_cost_usd,
            });
        }
    }
    out
}

fn cage_day_event_uid(
    identity_key: &str,
    date: NaiveDate,
    model: &str,
    source: &str,
    idx: usize,
) -> String {
    format!("claude:cage:{identity_key}:{date}:{model}:{source}:{idx}")
}

fn cage_usage_source_prefix(config_dir: &Path) -> String {
    let canon_usage = canonical_or_self(&config_dir.join("token-usage.json"));
    format!("claude:cage:{}:", canon_usage.to_string_lossy())
}

fn stable_roots_identity(roots: &[PathBuf]) -> String {
    let mut parts = roots
        .iter()
        .map(|r| canonical_or_self(r).to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    parts.sort();
    parts.dedup();
    format!("path:{}", &sha256_hex(parts.join("|").as_bytes())[..16])
}

fn cage_project_parent_candidates(config_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for cand in [
        config_dir.join(".claude"),
        config_dir.join("claude"),
        config_dir.to_path_buf(),
    ] {
        if cand.join("projects").is_dir() {
            out.push(cand);
        }
    }
    out
}

fn normalize_claude_parent_root(root: &Path) -> PathBuf {
    let canon = canonical_or_self(root);
    if canon.file_name().and_then(|n| n.to_str()) == Some("projects") {
        canon.parent().map(Path::to_path_buf).unwrap_or(canon)
    } else {
        canon
    }
}

struct NormalizedClaudeSources {
    shared_roots: Vec<PathBuf>,
    unattributed_roots: Vec<PathBuf>,
    isolated_roots: Vec<IsolatedRootSource>,
    cage_targets: Vec<IsolatedCageSource>,
    suppressed_cage_prefixes: Vec<String>,
}

fn normalize_claude_sources(
    shared_roots: &[PathBuf],
    unattributed_roots: &[PathBuf],
    isolated_roots: &[IsolatedRootSource],
    cage_targets: &[IsolatedCageSource],
) -> NormalizedClaudeSources {
    let mut expanded_isolated = isolated_roots.to_vec();
    let mut cage_dirs_with_jsonl = HashSet::<PathBuf>::new();
    let mut cage_projects_dirs = HashSet::<PathBuf>::new();
    let mut multi_member_cage_projects = HashSet::<PathBuf>::new();

    for cage_src in cage_targets {
        let canon_cfg = canonical_or_self(&cage_src.target.config_dir);
        let member_count = claude::cage::cage_dir_member_count(&cage_src.target.config_dir);
        let candidates = cage_project_parent_candidates(&cage_src.target.config_dir);
        for cand in candidates {
            let parent = normalize_claude_parent_root(&cand);
            let proj_dir = canonical_or_self(&parent.join("projects"));
            cage_projects_dirs.insert(proj_dir.clone());
            if member_count > 1 {
                multi_member_cage_projects.insert(proj_dir);
            }
            if !claude::local_usage::discover_jsonl_files_in_roots(std::slice::from_ref(&cand))
                .is_empty()
            {
                cage_dirs_with_jsonl.insert(canon_cfg.clone());
            }
            expanded_isolated.push(IsolatedRootSource {
                identity_key: cage_src.identity_key.clone(),
                fallback_account_id: cage_src.fallback_account_id.clone(),
                roots: vec![cand],
            });
        }
    }

    let mut owners_by_projects = HashMap::<PathBuf, HashSet<String>>::new();
    let mut parent_by_projects = HashMap::<PathBuf, PathBuf>::new();
    let mut fallback_by_owner_projects = HashMap::<(String, PathBuf), Option<String>>::new();
    let mut project_order = Vec::<PathBuf>::new();

    for src in &expanded_isolated {
        for raw_root in &src.roots {
            let parent = normalize_claude_parent_root(raw_root);
            let projects_dir = canonical_or_self(&parent.join("projects"));
            if !parent_by_projects.contains_key(&projects_dir) {
                project_order.push(projects_dir.clone());
                parent_by_projects.insert(projects_dir.clone(), parent);
            }
            owners_by_projects
                .entry(projects_dir.clone())
                .or_default()
                .insert(src.identity_key.clone());
            fallback_by_owner_projects
                .entry((src.identity_key.clone(), projects_dir))
                .and_modify(|existing| {
                    if existing.is_none() {
                        *existing = src.fallback_account_id.clone();
                    }
                })
                .or_insert_with(|| src.fallback_account_id.clone());
        }
    }

    let mut excluded_from_shared = HashSet::<PathBuf>::new();
    let mut demoted_unattributed_parents = Vec::<PathBuf>::new();
    let mut demoted_shared_parents = Vec::<PathBuf>::new();
    let mut single_owner_isolated = Vec::<IsolatedRootSource>::new();

    for projects_dir in project_order {
        let Some(owners) = owners_by_projects.get(&projects_dir) else {
            continue;
        };
        let Some(parent) = parent_by_projects.get(&projects_dir).cloned() else {
            continue;
        };
        let is_cage_proj = cage_projects_dirs.contains(&projects_dir);
        let is_multi_cage = multi_member_cage_projects.contains(&projects_dir);

        if owners.len() == 1 && !is_multi_cage {
            let identity_key = owners.iter().next().expect("len == 1").clone();
            let fallback_account_id = fallback_by_owner_projects
                .remove(&(identity_key.clone(), projects_dir.clone()))
                .flatten();
            excluded_from_shared.insert(projects_dir);
            single_owner_isolated.push(IsolatedRootSource {
                identity_key,
                fallback_account_id,
                roots: vec![parent],
            });
        } else if is_cage_proj || is_multi_cage {
            excluded_from_shared.insert(projects_dir);
            demoted_unattributed_parents.push(parent);
        } else if owners.len() > 1 {
            demoted_shared_parents.push(parent);
        }
    }

    let mut seen_unattributed_projects = HashSet::<PathBuf>::new();
    let mut final_unattributed = Vec::<PathBuf>::new();
    for raw_root in unattributed_roots
        .iter()
        .chain(demoted_unattributed_parents.iter())
    {
        let parent = normalize_claude_parent_root(raw_root);
        let projects_dir = canonical_or_self(&parent.join("projects"));
        excluded_from_shared.insert(projects_dir.clone());
        if seen_unattributed_projects.insert(projects_dir) {
            final_unattributed.push(parent);
        }
    }

    let mut seen_shared_projects = HashSet::<PathBuf>::new();
    let mut final_shared = Vec::<PathBuf>::new();
    for raw_root in shared_roots.iter().chain(demoted_shared_parents.iter()) {
        let parent = normalize_claude_parent_root(raw_root);
        let projects_dir = canonical_or_self(&parent.join("projects"));
        if excluded_from_shared.contains(&projects_dir) {
            continue;
        }
        if seen_shared_projects.insert(projects_dir) {
            final_shared.push(parent);
        }
    }

    let mut suppressed_cage_prefixes = Vec::<String>::new();
    for canon_cfg in &cage_dirs_with_jsonl {
        suppressed_cage_prefixes.push(cage_usage_source_prefix(canon_cfg));
    }
    suppressed_cage_prefixes.sort();
    suppressed_cage_prefixes.dedup();

    let mut seen_cage = HashSet::<(String, PathBuf)>::new();
    let mut final_cage = Vec::<IsolatedCageSource>::new();
    for cage_src in cage_targets {
        let canon_cfg = canonical_or_self(&cage_src.target.config_dir);
        if cage_dirs_with_jsonl.contains(&canon_cfg) {
            continue;
        }
        if seen_cage.insert((cage_src.identity_key.clone(), canon_cfg)) {
            final_cage.push(cage_src.clone());
        }
    }

    NormalizedClaudeSources {
        shared_roots: final_shared,
        unattributed_roots: final_unattributed,
        isolated_roots: single_owner_isolated,
        cage_targets: final_cage,
        suppressed_cage_prefixes,
    }
}

fn normalize_codex_sources(
    shared_homes: &[PathBuf],
    isolated_homes: &[IsolatedRootSource],
) -> (Vec<PathBuf>, Vec<IsolatedRootSource>) {
    let mut owners_by_home = HashMap::<PathBuf, HashSet<String>>::new();
    let mut fallback_by_owner_home = HashMap::<(String, PathBuf), Option<String>>::new();
    let mut home_order = Vec::<PathBuf>::new();

    for src in isolated_homes {
        for raw_home in &src.roots {
            let canon = canonical_or_self(raw_home);
            if !owners_by_home.contains_key(&canon) {
                home_order.push(canon.clone());
            }
            owners_by_home
                .entry(canon.clone())
                .or_default()
                .insert(src.identity_key.clone());
            fallback_by_owner_home
                .entry((src.identity_key.clone(), canon))
                .or_insert_with(|| src.fallback_account_id.clone());
        }
    }

    let mut excluded_shared = HashSet::<PathBuf>::new();
    let mut demoted_shared = Vec::<PathBuf>::new();
    let mut final_isolated = Vec::<IsolatedRootSource>::new();

    for canon_home in home_order {
        let Some(owners) = owners_by_home.get(&canon_home) else {
            continue;
        };
        if owners.len() == 1 {
            let identity_key = owners.iter().next().expect("len == 1").clone();
            let fallback_account_id = fallback_by_owner_home
                .remove(&(identity_key.clone(), canon_home.clone()))
                .flatten();
            excluded_shared.insert(canon_home.clone());
            final_isolated.push(IsolatedRootSource {
                identity_key,
                fallback_account_id,
                roots: vec![canon_home],
            });
        } else if owners.len() > 1 {
            demoted_shared.push(canon_home);
        }
    }

    let mut seen_shared = HashSet::<PathBuf>::new();
    let mut final_shared = Vec::<PathBuf>::new();
    for raw_home in shared_homes.iter().chain(demoted_shared.iter()) {
        let canon = canonical_or_self(raw_home);
        if excluded_shared.contains(&canon) {
            continue;
        }
        if seen_shared.insert(canon.clone()) {
            final_shared.push(canon);
        }
    }

    (final_shared, final_isolated)
}

#[derive(Debug, Clone)]
pub struct NewUsageEvent {
    pub event_uid: String,
    pub timestamp_ms: i64,
    pub family_id: String,
    pub source_track: String,
    pub isolated_account_id: Option<String>,
    pub isolated_identity_key: Option<String>,
    pub time_granularity: String,
    pub span_start_ms: Option<i64>,
    pub source_key: String,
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

impl NewUsageEvent {
    fn total_tokens(&self) -> u64 {
        self.uncached_input_tokens
            .saturating_add(self.cache_write_tokens)
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.output_tokens)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IngestedWatermark {
    physical_path: Option<String>,
    size: i64,
    modified_nanos: i64,
    event_count: usize,
}

struct PendingFileBatch {
    watermark_key: String,
    logical_source_key: String,
    physical_path: String,
    size: i64,
    modified_nanos: i64,
    raw_event_count: usize,
    guard_smaller_alt_copy: bool,
    purge_other_watermarks_for_path: bool,
    events: Vec<NewUsageEvent>,
}

pub fn collect_into_storage_with_resolver<F>(
    storage: &Storage,
    pricing: &ModelPricing,
    registry: &ProviderRegistry,
    retention_days: u32,
    now: DateTime<Utc>,
    mut resolve_sources: F,
) -> Result<(), StorageError>
where
    F: FnMut() -> CollectorSources,
{
    let now_ms = now.timestamp_millis();
    let cutoff_ms = (retention_days > 0)
        .then(|| now_ms.saturating_sub(i64::from(retention_days).saturating_mul(DAY_MS)));
    let cleared_before_ms = super::schema::load_cleared_before_ms(storage)?;
    let clear_day_baselines = super::schema::load_clear_day_baselines(storage)?;
    let ingested = load_ingested_watermarks(storage)?;

    let mut attempt = 0;
    let (batches, obsolete_prefixes) = loop {
        let slots_before = snapshot_registry_slots(registry);
        let sources = resolve_sources();
        let plan = scan_all_sources(
            storage,
            pricing,
            registry,
            &sources,
            &ingested,
            &clear_day_baselines,
            cutoff_ms,
            cleared_before_ms,
        )?;
        let slots_after = snapshot_registry_slots(registry);
        if slots_before == slots_after || attempt >= 1 {
            break plan;
        }
        attempt += 1;
    };

    if batches.is_empty() && obsolete_prefixes.is_empty() {
        return Ok(());
    }

    commit_batches(storage, &batches, &obsolete_prefixes, now_ms)
}

#[allow(clippy::too_many_arguments)]
fn scan_all_sources(
    storage: &Storage,
    pricing: &ModelPricing,
    registry: &ProviderRegistry,
    sources: &CollectorSources,
    ingested: &HashMap<String, IngestedWatermark>,
    clear_day_baselines: &HashMap<String, ClearDayBaseline>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
) -> Result<(Vec<PendingFileBatch>, Vec<String>), StorageError> {
    let normalized_claude = normalize_claude_sources(
        &sources.claude_shared_roots,
        &sources.claude_unattributed_roots,
        &sources.claude_isolated_roots,
        &sources.claude_cage_targets,
    );
    let (codex_shared_homes, codex_isolated_homes) =
        normalize_codex_sources(&sources.codex_shared_homes, &sources.codex_isolated_homes);

    let mut obsolete_prefixes = Vec::<String>::new();
    for prefix in &normalized_claude.suppressed_cage_prefixes {
        if ingested.keys().any(|k| k.starts_with(prefix)) {
            obsolete_prefixes.push(prefix.clone());
        }
    }

    let mut batches = Vec::<PendingFileBatch>::new();

    collect_antigravity(
        storage,
        pricing,
        &sources.antigravity_dirs,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;

    collect_claude_roots(
        storage,
        pricing,
        TRACK_SHARED,
        None,
        &normalized_claude.shared_roots,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;
    collect_claude_roots(
        storage,
        pricing,
        TRACK_UNATTRIBUTED,
        None,
        &normalized_claude.unattributed_roots,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;
    for src in &normalized_claude.isolated_roots {
        collect_claude_roots(
            storage,
            pricing,
            TRACK_ISOLATED,
            Some((
                src.identity_key.as_str(),
                src.fallback_account_id.as_deref(),
            )),
            &src.roots,
            ingested,
            cutoff_ms,
            cleared_before_ms,
            &mut batches,
        )?;
    }
    for src in &normalized_claude.cage_targets {
        collect_claude_cage(
            pricing,
            &src.identity_key,
            src.fallback_account_id.as_deref(),
            &src.target,
            ingested,
            clear_day_baselines,
            cutoff_ms,
            cleared_before_ms,
            &mut batches,
        );
    }

    collect_codex_homes(
        storage,
        pricing,
        TRACK_SHARED,
        None,
        &codex_shared_homes,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;
    for src in &codex_isolated_homes {
        collect_codex_homes(
            storage,
            pricing,
            TRACK_ISOLATED,
            Some((
                src.identity_key.as_str(),
                src.fallback_account_id.as_deref(),
            )),
            &src.roots,
            ingested,
            cutoff_ms,
            cleared_before_ms,
            &mut batches,
        )?;
    }

    collect_grok(
        storage,
        pricing,
        &sources.grok_log_paths,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;

    collect_opencode(
        pricing,
        &sources.opencode_db_paths,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    );

    collect_pi(
        storage,
        pricing,
        registry,
        &sources.pi_session_dirs,
        ingested,
        cutoff_ms,
        cleared_before_ms,
        &mut batches,
    )?;

    Ok((batches, obsolete_prefixes))
}

fn load_ingested_watermarks(
    storage: &Storage,
) -> Result<HashMap<String, IngestedWatermark>, StorageError> {
    storage.with_connection(|connection| {
        let mut stmt = connection.prepare(
            "SELECT source_key, physical_path, size, modified_nanos, event_count
             FROM analytics_ingested_files",
        )?;
        let rows = stmt
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    IngestedWatermark {
                        physical_path: row.get::<_, Option<String>>(1)?,
                        size: row.get::<_, i64>(2)?,
                        modified_nanos: row.get::<_, i64>(3)?,
                        event_count: usize::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
                    },
                ))
            })?
            .collect::<Result<HashMap<_, _>, _>>()?;
        Ok(rows)
    })
}

fn commit_batches(
    storage: &Storage,
    batches: &[PendingFileBatch],
    obsolete_prefixes: &[String],
    now_ms: i64,
) -> Result<(), StorageError> {
    storage.with_connection_mut(|connection| {
        let tx = connection.transaction()?;
        {
            for prefix in obsolete_prefixes {
                let pattern = format!("{prefix}%");
                tx.execute(
                    "DELETE FROM analytics_usage_events WHERE source_key LIKE ?1",
                    params![pattern],
                )?;
                tx.execute(
                    "DELETE FROM analytics_ingested_files WHERE source_key LIKE ?1",
                    params![pattern],
                )?;
            }

            let mut select_existing_wm = tx.prepare(
                "SELECT physical_path, event_count FROM analytics_ingested_files WHERE source_key = ?1",
            )?;
            let mut delete_other_path_wm = tx.prepare(
                "DELETE FROM analytics_ingested_files
                 WHERE physical_path = ?1 AND source_key != ?2",
            )?;
            let mut delete_source =
                tx.prepare("DELETE FROM analytics_usage_events WHERE source_key = ?1")?;
            let mut insert_event = tx.prepare(
                "INSERT INTO analytics_usage_events (
                   event_uid, timestamp_ms, family_id, source_track, isolated_account_id,
                   isolated_identity_key, time_granularity, span_start_ms,
                   source_key, quota_pool, model, reasoning_effort,
                   uncached_input_tokens, cache_write_tokens, cache_read_tokens,
                   output_tokens, reasoning_tokens, turn_count, estimated_cost_usd
                 ) VALUES (
                   ?1, ?2, ?3, ?4, ?5,
                   ?6, ?7, ?8,
                   ?9, ?10, ?11, ?12,
                   ?13, ?14, ?15,
                   ?16, ?17, ?18, ?19
                 )
                 ON CONFLICT(event_uid) DO UPDATE SET
                   timestamp_ms = excluded.timestamp_ms,
                   source_track = excluded.source_track,
                   isolated_account_id = excluded.isolated_account_id,
                   isolated_identity_key = excluded.isolated_identity_key,
                   time_granularity = excluded.time_granularity,
                   span_start_ms = excluded.span_start_ms,
                   source_key = excluded.source_key,
                   quota_pool = excluded.quota_pool,
                   model = excluded.model,
                   reasoning_effort = excluded.reasoning_effort,
                   uncached_input_tokens = excluded.uncached_input_tokens,
                   cache_write_tokens = excluded.cache_write_tokens,
                   cache_read_tokens = excluded.cache_read_tokens,
                   output_tokens = excluded.output_tokens,
                   reasoning_tokens = excluded.reasoning_tokens,
                   turn_count = excluded.turn_count,
                   estimated_cost_usd = excluded.estimated_cost_usd
                 WHERE excluded.time_granularity = 'day'
                    OR (excluded.uncached_input_tokens + excluded.cache_write_tokens + excluded.cache_read_tokens + excluded.output_tokens)
                       >= (analytics_usage_events.uncached_input_tokens + analytics_usage_events.cache_write_tokens + analytics_usage_events.cache_read_tokens + analytics_usage_events.output_tokens)",
            )?;
            let mut upsert_file = tx.prepare(
                "INSERT INTO analytics_ingested_files (
                   source_key, physical_path, size, modified_nanos, event_count, ingested_at_ms
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(source_key) DO UPDATE SET
                   physical_path = excluded.physical_path,
                   size = excluded.size,
                   modified_nanos = excluded.modified_nanos,
                   event_count = excluded.event_count,
                   ingested_at_ms = excluded.ingested_at_ms",
            )?;

            for batch in batches {
                if batch.guard_smaller_alt_copy {
                    let prev: Option<(Option<String>, i64)> = select_existing_wm
                        .query_row(params![batch.watermark_key], |row| {
                            Ok((row.get(0)?, row.get(1)?))
                        })
                        .optional()?;
                    if let Some((Some(prev_path), prev_count)) = prev {
                        let prev_usize = usize::try_from(prev_count).unwrap_or(0);
                        if prev_path != batch.physical_path && prev_usize > batch.raw_event_count {
                            continue;
                        }
                    }
                }
                if batch.purge_other_watermarks_for_path {
                    delete_other_path_wm
                        .execute(params![batch.physical_path, batch.watermark_key])?;
                }
                delete_source.execute(params![batch.logical_source_key])?;
                for event in &batch.events {
                    if event.total_tokens() == 0 && event.reasoning_tokens == 0 {
                        continue;
                    }
                    insert_event.execute(params![
                        event.event_uid,
                        event.timestamp_ms,
                        event.family_id,
                        event.source_track,
                        event.isolated_account_id,
                        event.isolated_identity_key,
                        event.time_granularity,
                        event.span_start_ms,
                        event.source_key,
                        event.quota_pool,
                        event.model,
                        event.reasoning_effort,
                        event.uncached_input_tokens as i64,
                        event.cache_write_tokens as i64,
                        event.cache_read_tokens as i64,
                        event.output_tokens as i64,
                        event.reasoning_tokens as i64,
                        event.turn_count as i64,
                        event.estimated_cost_usd,
                    ])?;
                }
                upsert_file.execute(params![
                    batch.watermark_key,
                    batch.physical_path,
                    batch.size,
                    batch.modified_nanos,
                    batch.raw_event_count as i64,
                    now_ms,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    })
}

fn watermark_matches(
    ingested: &HashMap<String, IngestedWatermark>,
    key: &str,
    size: i64,
    modified_nanos: i64,
) -> bool {
    ingested
        .get(key)
        .is_some_and(|wm| wm.size == size && wm.modified_nanos == modified_nanos)
}

fn collect_antigravity(
    storage: &Storage,
    pricing: &ModelPricing,
    dirs: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) -> Result<(), StorageError> {
    for dir in dirs {
        for (path, size_u64, modified_nanos) in
            antigravity::local_usage::discover_conversation_files_with_fingerprint(dir)
        {
            let canon_path = canonical_or_self(&path);
            let phys_str = canon_path.to_string_lossy().into_owned();
            let source_key = format!("shared:antigravity:{phys_str}");
            let size = size_u64 as i64;
            if watermark_matches(ingested, &source_key, size, modified_nanos) {
                continue;
            }
            let parsed = match antigravity::local_usage::load_conversation_events(storage, &path) {
                Ok(Some(events)) => events,
                Ok(None) | Err(_) => continue,
            };
            let raw_event_count = parsed.len();

            let mut keyed = HashMap::<String, antigravity::local_usage::AntigravityGenEvent>::new();
            let mut unkeyed = Vec::<antigravity::local_usage::AntigravityGenEvent>::new();
            for event in parsed {
                let ts_ms = event.timestamp.timestamp_millis();
                if cutoff_ms.is_some_and(|c| ts_ms < c) {
                    continue;
                }
                if let Some(clear_ms) = cleared_before_ms {
                    let effective_start = if event.timestamp_inferred {
                        event
                            .earliest_step_timestamp
                            .map(|dt| dt.timestamp_millis())
                            .unwrap_or(ts_ms)
                    } else {
                        ts_ms
                    };
                    if ts_ms <= clear_ms || effective_start <= clear_ms {
                        continue;
                    }
                }
                if let Some(key) = event.dedup_key() {
                    match keyed.entry(key.to_owned()) {
                        std::collections::hash_map::Entry::Vacant(slot) => {
                            slot.insert(event);
                        }
                        std::collections::hash_map::Entry::Occupied(mut slot) => {
                            if event.total_token_sum() > slot.get().total_token_sum() {
                                slot.insert(event);
                            }
                        }
                    }
                } else {
                    unkeyed.push(event);
                }
            }

            let mut mapped = Vec::with_capacity(keyed.len() + unkeyed.len());
            for (key, event) in keyed {
                mapped.push(map_antigravity_event(
                    &event,
                    format!("antigravity:key:{key}"),
                    &source_key,
                    pricing,
                ));
            }
            for (idx, event) in unkeyed.into_iter().enumerate() {
                let uid = format!(
                    "antigravity:file:{}:{idx}:{}",
                    source_key,
                    event.timestamp.timestamp_millis()
                );
                mapped.push(map_antigravity_event(&event, uid, &source_key, pricing));
            }

            batches.push(PendingFileBatch {
                watermark_key: source_key.clone(),
                logical_source_key: source_key,
                physical_path: phys_str,
                size,
                modified_nanos,
                raw_event_count,
                guard_smaller_alt_copy: false,
                purge_other_watermarks_for_path: false,
                events: mapped,
            });
        }
    }
    Ok(())
}

fn map_antigravity_event(
    event: &antigravity::local_usage::AntigravityGenEvent,
    event_uid: String,
    source_key: &str,
    pricing: &ModelPricing,
) -> NewUsageEvent {
    let model = antigravity::local_usage::canonical_event_model(event);
    let slug_raw = event.model_slug.as_deref().unwrap_or_default();
    let display_raw = event.display_name.as_deref().unwrap_or_default();
    let reasoning_effort = antigravity_reasoning_effort(slug_raw, display_raw);
    let quota_pool = antigravity_quota_pool(slug_raw, display_raw, &model);
    let estimated_cost_usd = antigravity::local_usage::estimate_event_cost(event, pricing);
    let (time_granularity, span_start_ms) = if event.timestamp_inferred {
        (
            GRANULARITY_INFERRED.to_owned(),
            event
                .earliest_step_timestamp
                .map(|dt| dt.timestamp_millis()),
        )
    } else {
        (GRANULARITY_EXACT.to_owned(), None)
    };
    NewUsageEvent {
        event_uid,
        timestamp_ms: event.timestamp.timestamp_millis(),
        family_id: "antigravity".to_owned(),
        source_track: TRACK_SHARED.to_owned(),
        isolated_account_id: None,
        isolated_identity_key: None,
        time_granularity,
        span_start_ms,
        source_key: source_key.to_owned(),
        quota_pool: quota_pool.to_owned(),
        model,
        reasoning_effort: reasoning_effort.to_owned(),
        uncached_input_tokens: event.input,
        cache_write_tokens: event.cache_write,
        cache_read_tokens: event.cache_read,
        output_tokens: event.output,
        reasoning_tokens: 0,
        turn_count: 1,
        estimated_cost_usd,
    }
}

pub fn antigravity_reasoning_effort(model_slug: &str, display_name: &str) -> &'static str {
    let combined = format!("{model_slug} {display_name}").to_ascii_lowercase();
    if combined.contains("xhigh")
        || combined.contains("extra-high")
        || combined.contains("extra high")
    {
        "xhigh"
    } else if combined.contains("high") {
        "high"
    } else if combined.contains("medium") {
        "medium"
    } else if combined.contains("low") {
        "low"
    } else if combined.contains("thinking") {
        "thinking"
    } else {
        "standard"
    }
}

pub fn antigravity_quota_pool(
    model_slug: &str,
    display_name: &str,
    canonical_model: &str,
) -> &'static str {
    let combined = format!("{model_slug} {display_name} {canonical_model}").to_ascii_lowercase();
    if combined.contains("claude")
        || combined.contains("gpt-oss")
        || combined.contains("gpt_oss")
        || combined.contains("openai")
    {
        "claude_gpt"
    } else if combined.contains("gemini") && combined.contains("flash") {
        "gemini_flash"
    } else if combined.contains("gemini")
        || combined.contains("neon")
        || combined.contains("carbon")
        || combined.contains("hydrogen")
        || combined.contains("argon")
    {
        "gemini_pro"
    } else {
        "antigravity_other"
    }
}

fn managed_claude_projects_rel_path(canon_path: &Path) -> Option<String> {
    let comps = canon_path
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    for idx in 0..comps.len() {
        let is_managed_saved_cli = comps[idx].eq_ignore_ascii_case("claude")
            && comps
                .get(idx + 1)
                .is_some_and(|c| c.eq_ignore_ascii_case("accounts"))
            && comps
                .get(idx + 2)
                .is_some_and(|c| c.to_ascii_lowercase().starts_with("cli_"))
            && comps
                .get(idx + 3)
                .is_some_and(|c| c.eq_ignore_ascii_case("projects"));
        if is_managed_saved_cli && idx + 4 < comps.len() {
            return Some(comps[idx + 4..].join("/"));
        }
        let is_analytics_archive = comps[idx].eq_ignore_ascii_case("claude")
            && comps
                .get(idx + 1)
                .is_some_and(|c| c.eq_ignore_ascii_case("analytics-archive"))
            && comps
                .get(idx + 3)
                .is_some_and(|c| c.eq_ignore_ascii_case("projects"));
        if is_analytics_archive && idx + 4 < comps.len() {
            return Some(comps[idx + 4..].join("/"));
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn collect_claude_roots(
    storage: &Storage,
    pricing: &ModelPricing,
    source_track: &str,
    isolated_identity: Option<(&str, Option<&str>)>,
    roots: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) -> Result<(), StorageError> {
    if roots.is_empty() {
        return Ok(());
    }
    let (track_owner_tag, cache_owner_id) = match isolated_identity {
        Some((id_key, _)) => (
            format!("{source_track}:{id_key}"),
            format!("analytics:claude:{id_key}"),
        ),
        None => (
            source_track.to_owned(),
            format!("analytics:claude:{source_track}"),
        ),
    };
    let isolated_identity_key = isolated_identity.map(|(id_key, _)| id_key.to_owned());
    let isolated_account_id = isolated_identity.and_then(|(_, fb)| fb.map(str::to_owned));

    for path in claude::local_usage::discover_jsonl_files_in_roots(roots) {
        let Some((size, modified_nanos)) = file_fingerprint(&path) else {
            continue;
        };
        let canon_path = canonical_or_self(&path);
        let phys_str = canon_path.to_string_lossy().into_owned();
        let watermark_key = format!("claude:{track_owner_tag}:path:{phys_str}");
        if watermark_matches(ingested, &watermark_key, size, modified_nanos) {
            continue;
        }

        let managed_rel = isolated_identity.and_then(|(id_key, _)| {
            managed_claude_projects_rel_path(&canon_path).map(|r| (id_key, r))
        });
        let (logical_source_key, uid_prefix, purge_other_watermarks_for_path) =
            if let Some((id_key, rel)) = managed_rel {
                (
                    format!("claude:managed:{id_key}:{rel}"),
                    format!("isolated:claude:{id_key}"),
                    false,
                )
            } else {
                // Canonical physical file source_key so transitions between isolated,
                // unattributed, and shared atomically replace any prior rows from the same file!
                (
                    format!("claude:path:{phys_str}"),
                    format!("claude:path:{phys_str}"),
                    true,
                )
            };

        let parsed = match load_or_parse_log(
            storage,
            &cache_owner_id,
            &path,
            claude::local_usage::CLAUDE_LOG_CACHE_SCHEMA_VERSION,
            claude::local_usage::parse_jsonl,
        ) {
            Ok(Some(events)) => claude::local_usage::deduplicate_events(events),
            Ok(None) | Err(_) => continue,
        };
        let raw_event_count = parsed.len();

        let mut mapped = Vec::with_capacity(parsed.len());
        for (idx, event) in parsed.into_iter().enumerate() {
            let ts_ms = event.timestamp.timestamp_millis();
            if cutoff_ms.is_some_and(|c| ts_ms < c)
                || cleared_before_ms.is_some_and(|clear_ms| ts_ms <= clear_ms)
            {
                continue;
            }
            let cache_write = event.cache_write_5m.saturating_add(event.cache_write_1h);
            let total = event
                .input
                .saturating_add(cache_write)
                .saturating_add(event.cache_read)
                .saturating_add(event.output);
            if total == 0 {
                continue;
            }
            let model_opt = event
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let tokens = TokenBreakdown {
                input: event.input,
                cache_write_5m: event.cache_write_5m,
                cache_write_1h: event.cache_write_1h,
                cache_read: event.cache_read,
                output: event.output,
                is_fast: event.is_fast,
            };
            let cost = event
                .cost_usd
                .filter(|c| c.is_finite() && *c >= 0.0)
                .or_else(|| {
                    model_opt
                        .and_then(|m| pricing.estimated_cost_dollars(m, tokens, true))
                        .filter(|c| c.is_finite() && *c >= 0.0)
                })
                .unwrap_or(0.0);
            let event_uid = match (&event.message_id, &event.request_id) {
                (Some(mid), Some(rid)) => format!("{uid_prefix}:msg:{mid}:req:{rid}"),
                (Some(mid), None) => format!("{uid_prefix}:msg:{mid}"),
                (None, _) => format!("{logical_source_key}:{idx}:{ts_ms}"),
            };
            mapped.push(NewUsageEvent {
                event_uid,
                timestamp_ms: ts_ms,
                family_id: "claude".to_owned(),
                source_track: source_track.to_owned(),
                isolated_account_id: isolated_account_id.clone(),
                isolated_identity_key: isolated_identity_key.clone(),
                time_granularity: GRANULARITY_EXACT.to_owned(),
                span_start_ms: None,
                source_key: logical_source_key.clone(),
                quota_pool: "session_weekly".to_owned(),
                model: model_opt.unwrap_or("unknown").to_owned(),
                reasoning_effort: if event.is_fast { "fast" } else { "standard" }.to_owned(),
                uncached_input_tokens: event.input,
                cache_write_tokens: cache_write,
                cache_read_tokens: event.cache_read,
                output_tokens: event.output,
                reasoning_tokens: 0,
                turn_count: 1,
                estimated_cost_usd: cost,
            });
        }

        batches.push(PendingFileBatch {
            watermark_key,
            logical_source_key,
            physical_path: phys_str,
            size,
            modified_nanos,
            raw_event_count,
            guard_smaller_alt_copy: false,
            purge_other_watermarks_for_path,
            events: mapped,
        });
    }
    Ok(())
}

pub fn local_day_bounds_ms(date: NaiveDate) -> Option<(i64, i64)> {
    let start_naive = date.and_hms_opt(0, 0, 0)?;
    let start_ms = Local
        .from_local_datetime(&start_naive)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
        .unwrap_or_else(|| {
            DateTime::<Utc>::from_naive_utc_and_offset(start_naive, Utc).timestamp_millis()
        });
    let next_date = date.checked_add_days(Days::new(1))?;
    let next_naive = next_date.and_hms_opt(0, 0, 0)?;
    let next_start_ms = Local
        .from_local_datetime(&next_naive)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
        .unwrap_or_else(|| {
            DateTime::<Utc>::from_naive_utc_and_offset(next_naive, Utc).timestamp_millis()
        });
    Some((start_ms, next_start_ms.saturating_sub(1)))
}

#[allow(clippy::too_many_arguments)]
fn collect_claude_cage(
    pricing: &ModelPricing,
    identity_key: &str,
    fallback_account_id: Option<&str>,
    target: &CageAccountTarget,
    ingested: &HashMap<String, IngestedWatermark>,
    clear_day_baselines: &HashMap<String, ClearDayBaseline>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) {
    let usage_path = target.config_dir.join("token-usage.json");
    let Some((size, modified_nanos)) = file_fingerprint(&usage_path) else {
        return;
    };
    let canon_usage = canonical_or_self(&usage_path);
    let phys_str = canon_usage.to_string_lossy().into_owned();
    let source_key = format!("claude:cage:{phys_str}:{identity_key}");
    if watermark_matches(ingested, &source_key, size, modified_nanos) {
        return;
    }
    let Some((_, rows)) = claude::cage::extract_cage_target_usage(target, pricing) else {
        return;
    };
    let raw_event_count = rows.len();

    let file_modified_ms = modified_nanos / 1_000_000;
    let mut mapped = Vec::with_capacity(rows.len());
    for (idx, row) in rows.into_iter().enumerate() {
        let Some((day_start_ms, day_end_ms)) = local_day_bounds_ms(row.date) else {
            continue;
        };
        if cutoff_ms.is_some_and(|c| day_end_ms < c) {
            continue;
        }
        let uid = cage_day_event_uid(identity_key, row.date, &row.model, &row.source, idx);
        let mut input_tokens = row.input_tokens;
        let mut cache_write_tokens = row.cache_write_tokens;
        let mut cache_read_tokens = row.cache_read_tokens;
        let mut output_tokens = row.output_tokens;
        let mut estimated_cost_usd = row.estimated_cost_usd;
        let mut span_start_ms = day_start_ms;

        if let Some(clear_ms) = cleared_before_ms {
            if day_end_ms <= clear_ms {
                continue;
            }
            if day_start_ms <= clear_ms {
                if let Some(base) = clear_day_baselines
                    .get(&uid)
                    .filter(|b| b.day_start_ms == day_start_ms)
                {
                    input_tokens = input_tokens.saturating_sub(base.uncached_input_tokens);
                    cache_write_tokens = cache_write_tokens.saturating_sub(base.cache_write_tokens);
                    cache_read_tokens = cache_read_tokens.saturating_sub(base.cache_read_tokens);
                    output_tokens = output_tokens.saturating_sub(base.output_tokens);
                    estimated_cost_usd = (estimated_cost_usd - base.estimated_cost_usd).max(0.0);
                    let net_sum = input_tokens
                        .saturating_add(cache_write_tokens)
                        .saturating_add(cache_read_tokens)
                        .saturating_add(output_tokens);
                    if net_sum == 0 {
                        continue;
                    }
                    span_start_ms = clear_ms.saturating_add(1);
                } else {
                    let marker_key = format!("{CLEAR_SNAPSHOT_MARKER_PREFIX}{day_start_ms}");
                    let had_clear_snapshot = clear_day_baselines.contains_key(&marker_key);
                    if !had_clear_snapshot || file_modified_ms <= clear_ms {
                        continue;
                    }
                    span_start_ms = clear_ms.saturating_add(1);
                }
            }
        }

        let sum = input_tokens
            .saturating_add(cache_write_tokens)
            .saturating_add(cache_read_tokens)
            .saturating_add(output_tokens);
        if sum == 0 {
            continue;
        }

        mapped.push(NewUsageEvent {
            event_uid: uid,
            timestamp_ms: day_start_ms,
            family_id: "claude".to_owned(),
            source_track: TRACK_ISOLATED.to_owned(),
            isolated_account_id: fallback_account_id.map(str::to_owned),
            isolated_identity_key: Some(identity_key.to_owned()),
            time_granularity: GRANULARITY_DAY.to_owned(),
            span_start_ms: Some(span_start_ms),
            source_key: source_key.clone(),
            quota_pool: "session_weekly".to_owned(),
            model: row.model,
            reasoning_effort: "standard".to_owned(),
            uncached_input_tokens: input_tokens,
            cache_write_tokens,
            cache_read_tokens,
            output_tokens,
            reasoning_tokens: 0,
            turn_count: 1,
            estimated_cost_usd,
        });
    }

    batches.push(PendingFileBatch {
        watermark_key: source_key.clone(),
        logical_source_key: source_key,
        physical_path: phys_str,
        size,
        modified_nanos,
        raw_event_count,
        guard_smaller_alt_copy: false,
        purge_other_watermarks_for_path: false,
        events: mapped,
    });
}

struct CodexGroupCandidate {
    entry: codex::local_usage::CodexSessionEntry,
    phys_str: String,
    size: i64,
    modified_nanos: i64,
}

#[allow(clippy::too_many_arguments)]
fn collect_codex_homes(
    storage: &Storage,
    pricing: &ModelPricing,
    source_track: &str,
    isolated_identity: Option<(&str, Option<&str>)>,
    homes: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) -> Result<(), StorageError> {
    if homes.is_empty() {
        return Ok(());
    }
    let scope_prefix = match isolated_identity {
        Some((id_key, _)) => format!("isolated:codex:{id_key}"),
        None => "shared:codex".to_owned(),
    };
    let isolated_identity_key = isolated_identity.map(|(id_key, _)| id_key.to_owned());
    let isolated_account_id = isolated_identity.and_then(|(_, fb)| fb.map(str::to_owned));

    // Group ALL discovered files by (canonical_home, stable_session_key) BEFORE watermark skip!
    let mut groups = HashMap::<String, Vec<CodexGroupCandidate>>::new();
    let mut group_order = Vec::<String>::new();

    for entry in codex::local_usage::discover_codex_session_entries(homes) {
        let Some((size, modified_nanos)) = file_fingerprint(&entry.path) else {
            continue;
        };
        let canon_path = canonical_or_self(&entry.path);
        let phys_str = canon_path.to_string_lossy().into_owned();
        let stable_session_key =
            codex::local_usage::resolve_codex_session_key(&canon_path, size, modified_nanos);
        let logical_source_key = format!(
            "{scope_prefix}:session:{}:{stable_session_key}",
            entry.canonical_home.to_string_lossy()
        );
        if !groups.contains_key(&logical_source_key) {
            group_order.push(logical_source_key.clone());
        }
        groups
            .entry(logical_source_key)
            .or_default()
            .push(CodexGroupCandidate {
                entry,
                phys_str,
                size,
                modified_nanos,
            });
    }

    for logical_source_key in group_order {
        let Some(candidates) = groups.remove(&logical_source_key) else {
            continue;
        };
        if candidates.len() == 1 {
            let only = &candidates[0];
            if let Some(wm) = ingested.get(&logical_source_key) {
                if wm.physical_path.as_deref() == Some(only.phys_str.as_str())
                    && wm.size == only.size
                    && wm.modified_nanos == only.modified_nanos
                {
                    continue;
                }
            }
        }

        let mut best: Option<(usize, usize, i64, bool, PendingFileBatch)> = None;
        for cand in candidates {
            let parsed = match load_or_parse_log(
                storage,
                "codex",
                &cand.entry.path,
                codex::local_usage::CODEX_LOG_CACHE_SCHEMA_VERSION,
                codex::local_usage::parse_jsonl,
            ) {
                Ok(Some(events)) => events,
                Ok(None) | Err(_) => continue,
            };

            let mut deduped_raw = Vec::with_capacity(parsed.len());
            let mut seen_raw = HashSet::new();
            for event in parsed {
                let ts_ms = event.timestamp.timestamp_millis();
                let dedup_tuple = (
                    ts_ms,
                    event.model.clone(),
                    event.input,
                    event.cached,
                    event.output,
                    event.reasoning,
                    event.total,
                );
                if seen_raw.insert(dedup_tuple) {
                    deduped_raw.push(event);
                }
            }
            let raw_event_count = deduped_raw.len();

            let mut mapped = Vec::with_capacity(raw_event_count);
            for (idx, event) in deduped_raw.into_iter().enumerate() {
                let ts_ms = event.timestamp.timestamp_millis();
                if cutoff_ms.is_some_and(|c| ts_ms < c)
                    || cleared_before_ms.is_some_and(|clear_ms| ts_ms <= clear_ms)
                {
                    continue;
                }
                let cache_read = event.cached.min(event.input);
                let uncached_input = event.input.saturating_sub(cache_read);
                let model_trimmed = event.model.trim();
                let model_name = if model_trimmed.is_empty() {
                    "gpt-5".to_owned()
                } else {
                    model_trimmed.to_owned()
                };
                let effort = codex_reasoning_effort(&event);
                let quota_pool = codex_quota_pool(&model_name);
                let cost = codex::local_usage::estimate_event_cost(&event, pricing);
                let uid = format!("{logical_source_key}:{idx}:{ts_ms}");
                mapped.push(NewUsageEvent {
                    event_uid: uid,
                    timestamp_ms: ts_ms,
                    family_id: "codex".to_owned(),
                    source_track: source_track.to_owned(),
                    isolated_account_id: isolated_account_id.clone(),
                    isolated_identity_key: isolated_identity_key.clone(),
                    time_granularity: GRANULARITY_EXACT.to_owned(),
                    span_start_ms: None,
                    source_key: logical_source_key.clone(),
                    quota_pool: quota_pool.to_owned(),
                    model: model_name,
                    reasoning_effort: effort.to_owned(),
                    uncached_input_tokens: uncached_input,
                    cache_write_tokens: 0,
                    cache_read_tokens: cache_read,
                    output_tokens: event.output,
                    reasoning_tokens: event.reasoning,
                    turn_count: 1,
                    estimated_cost_usd: cost,
                });
            }

            let is_active = !cand.entry.is_archived;
            let rank = (raw_event_count, mapped.len(), cand.size, is_active);
            let take = match &best {
                None => true,
                Some((b_raw, b_map, b_size, b_active, _)) => {
                    rank > (*b_raw, *b_map, *b_size, *b_active)
                }
            };
            if take {
                best = Some((
                    raw_event_count,
                    mapped.len(),
                    cand.size,
                    is_active,
                    PendingFileBatch {
                        watermark_key: logical_source_key.clone(),
                        logical_source_key: logical_source_key.clone(),
                        physical_path: cand.phys_str,
                        size: cand.size,
                        modified_nanos: cand.modified_nanos,
                        raw_event_count,
                        guard_smaller_alt_copy: true,
                        purge_other_watermarks_for_path: false,
                        events: mapped,
                    },
                ));
            }
        }

        if let Some((_, _, _, _, winner)) = best {
            let already_current = ingested.get(&logical_source_key).is_some_and(|wm| {
                wm.physical_path.as_deref() == Some(winner.physical_path.as_str())
                    && wm.size == winner.size
                    && wm.modified_nanos == winner.modified_nanos
                    && wm.event_count == winner.raw_event_count
            });
            if !already_current {
                batches.push(winner);
            }
        }
    }
    Ok(())
}

pub fn codex_reasoning_effort(event: &codex::local_usage::TokenEvent) -> &str {
    if let Some(effort) = event.reasoning_effort.as_deref() {
        return effort;
    }
    let lower = event.model.to_ascii_lowercase();
    if lower.contains("-xhigh") || lower.contains("-extra-high") {
        "xhigh"
    } else if lower.contains("-high") {
        "high"
    } else if lower.contains("-medium") {
        "medium"
    } else if lower.contains("-low") {
        "low"
    } else if event.is_fast {
        "fast"
    } else {
        "standard"
    }
}

pub fn codex_quota_pool(model: &str) -> &'static str {
    if model.to_ascii_lowercase().contains("spark") {
        "spark"
    } else {
        "codex_main"
    }
}

fn collect_grok(
    storage: &Storage,
    pricing: &ModelPricing,
    log_paths: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) -> Result<(), StorageError> {
    for path in log_paths {
        let Some((size, modified_nanos)) = file_fingerprint(path) else {
            continue;
        };
        let canon_path = canonical_or_self(path);
        let phys_str = canon_path.to_string_lossy().into_owned();
        let source_key = format!("isolated:grok:{phys_str}");
        if watermark_matches(ingested, &source_key, size, modified_nanos) {
            continue;
        }
        let parsed = match load_or_parse_log(
            storage,
            "grok",
            path,
            grok::local_usage::GROK_LOG_CACHE_SCHEMA_VERSION,
            grok::local_usage::parse_grok_jsonl,
        ) {
            Ok(Some(events)) => events,
            Ok(None) | Err(_) => continue,
        };
        let raw_event_count = parsed.len();

        let mut mapped = Vec::with_capacity(parsed.len());
        for (idx, event) in parsed.into_iter().enumerate() {
            let ts_ms = event.timestamp.timestamp_millis();
            if cutoff_ms.is_some_and(|c| ts_ms < c)
                || cleared_before_ms.is_some_and(|clear_ms| ts_ms <= clear_ms)
            {
                continue;
            }
            let Some(model) = event
                .model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            let cache_read = event.cached_prompt.min(event.prompt);
            let uncached_input = event.prompt.saturating_sub(cache_read);
            let output = event.completion.saturating_add(event.reasoning);
            if uncached_input == 0 && cache_read == 0 && output == 0 {
                continue;
            }
            let tokens = TokenBreakdown {
                input: uncached_input,
                cache_read,
                output,
                ..TokenBreakdown::default()
            };
            let cost = pricing
                .estimated_cost_dollars(model, tokens, true)
                .filter(|c| c.is_finite() && *c >= 0.0)
                .unwrap_or(0.0);
            mapped.push(NewUsageEvent {
                event_uid: format!("{source_key}:{idx}:{ts_ms}"),
                timestamp_ms: ts_ms,
                family_id: "grok".to_owned(),
                source_track: TRACK_ISOLATED.to_owned(),
                isolated_account_id: Some("grok".to_owned()),
                isolated_identity_key: Some("grok".to_owned()),
                time_granularity: GRANULARITY_EXACT.to_owned(),
                span_start_ms: None,
                source_key: source_key.clone(),
                quota_pool: "weekly".to_owned(),
                model: model.to_owned(),
                reasoning_effort: if model.to_ascii_lowercase().contains("fast") {
                    "fast"
                } else {
                    "standard"
                }
                .to_owned(),
                uncached_input_tokens: uncached_input,
                cache_write_tokens: 0,
                cache_read_tokens: cache_read,
                output_tokens: output,
                reasoning_tokens: event.reasoning,
                turn_count: 1,
                estimated_cost_usd: cost,
            });
        }

        batches.push(PendingFileBatch {
            watermark_key: source_key.clone(),
            logical_source_key: source_key,
            physical_path: phys_str,
            size,
            modified_nanos,
            raw_event_count,
            guard_smaller_alt_copy: false,
            purge_other_watermarks_for_path: false,
            events: mapped,
        });
    }
    Ok(())
}

fn collect_opencode(
    pricing: &ModelPricing,
    db_paths: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) {
    let query_cutoff = match (cutoff_ms, cleared_before_ms) {
        (Some(a), Some(b)) => a.max(b.saturating_add(1)),
        (Some(a), None) => a,
        (None, Some(b)) => b.saturating_add(1),
        (None, None) => 0,
    };
    for path in db_paths {
        let Some((size, modified_nanos)) = sqlite_db_fingerprint(path) else {
            continue;
        };
        let canon_path = canonical_or_self(path);
        let phys_str = canon_path.to_string_lossy().into_owned();
        let source_key = format!("isolated:opencode:{phys_str}");
        if watermark_matches(ingested, &source_key, size, modified_nanos) {
            continue;
        }
        let Some(records) =
            opencode::scanner::read_database_records_for_analytics(path, query_cutoff, pricing)
        else {
            continue;
        };
        let raw_event_count = records.len();

        let mut mapped = Vec::with_capacity(records.len());
        for record in records {
            let ts_ms = record.timestamp.timestamp_millis();
            if cutoff_ms.is_some_and(|c| ts_ms < c)
                || cleared_before_ms.is_some_and(|clear_ms| ts_ms <= clear_ms)
            {
                continue;
            }
            let cache_write = record
                .breakdown
                .cache_write_5m
                .saturating_add(record.breakdown.cache_write_1h);
            let uncached_input = record.breakdown.input;
            let cache_read = record.breakdown.cache_read;
            let output = record.breakdown.output;
            let computed_sum = uncached_input
                .saturating_add(cache_write)
                .saturating_add(cache_read)
                .saturating_add(output);
            let final_input = if computed_sum == 0 && record.tokens > 0 {
                record.tokens
            } else {
                uncached_input
            };
            if final_input == 0 && cache_write == 0 && cache_read == 0 && output == 0 {
                continue;
            }
            let cost = record
                .cost
                .filter(|c| c.is_finite() && *c >= 0.0)
                .unwrap_or(0.0);
            let uid = format!("opencode:msg:{}:{}", record.key.0, record.key.1);
            mapped.push(NewUsageEvent {
                event_uid: uid,
                timestamp_ms: ts_ms,
                family_id: "opencode".to_owned(),
                source_track: TRACK_ISOLATED.to_owned(),
                isolated_account_id: Some("opencode".to_owned()),
                isolated_identity_key: Some("opencode".to_owned()),
                time_granularity: GRANULARITY_EXACT.to_owned(),
                span_start_ms: None,
                source_key: source_key.clone(),
                quota_pool: "opencode".to_owned(),
                model: record.model,
                reasoning_effort: "standard".to_owned(),
                uncached_input_tokens: final_input,
                cache_write_tokens: cache_write,
                cache_read_tokens: cache_read,
                output_tokens: output,
                reasoning_tokens: record.reasoning,
                turn_count: 1,
                estimated_cost_usd: cost,
            });
        }

        batches.push(PendingFileBatch {
            watermark_key: source_key.clone(),
            logical_source_key: source_key,
            physical_path: phys_str,
            size,
            modified_nanos,
            raw_event_count,
            guard_smaller_alt_copy: false,
            purge_other_watermarks_for_path: false,
            events: mapped,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_pi(
    storage: &Storage,
    pricing: &ModelPricing,
    registry: &ProviderRegistry,
    dirs: &[PathBuf],
    ingested: &HashMap<String, IngestedWatermark>,
    cutoff_ms: Option<i64>,
    cleared_before_ms: Option<i64>,
    batches: &mut Vec<PendingFileBatch>,
) -> Result<(), StorageError> {
    for dir in dirs {
        for path in pi_usage::discover_pi_files(dir) {
            let Some((size, modified_nanos)) = file_fingerprint(&path) else {
                continue;
            };
            let canon_path = canonical_or_self(&path);
            let phys_str = canon_path.to_string_lossy().into_owned();
            let source_key = format!("shared:pi:{phys_str}");
            if watermark_matches(ingested, &source_key, size, modified_nanos) {
                continue;
            }
            let parsed = match load_or_parse_log(
                storage,
                "pi",
                &path,
                pi_usage::PI_LOG_CACHE_SCHEMA_VERSION,
                pi_usage::parse_pi_jsonl,
            ) {
                Ok(Some(events)) => pi_usage::deduplicate_pi_events(events),
                Ok(None) | Err(_) => continue,
            };
            let raw_event_count = parsed.len();

            let mut mapped = Vec::with_capacity(parsed.len());
            for (idx, event) in parsed.into_iter().enumerate() {
                let ts_ms = event.timestamp.timestamp_millis();
                if cutoff_ms.is_some_and(|c| ts_ms < c)
                    || cleared_before_ms.is_some_and(|clear_ms| ts_ms <= clear_ms)
                {
                    continue;
                }
                let family_id = event.card_id.clone();
                let is_multi_account =
                    super::timeline::is_shared_log_multi_account_family(&family_id, registry);
                let (source_track, isolated_account_id, isolated_identity_key) = if is_multi_account
                {
                    (TRACK_SHARED.to_owned(), None, None)
                } else {
                    (
                        TRACK_ISOLATED.to_owned(),
                        Some(family_id.clone()),
                        Some(family_id.clone()),
                    )
                };
                let cache_write = event
                    .tokens
                    .cache_write_5m
                    .saturating_add(event.tokens.cache_write_1h);
                let uncached_input = event.tokens.input;
                let cache_read = event.tokens.cache_read;
                let output = event.tokens.output;
                let sum = uncached_input
                    .saturating_add(cache_write)
                    .saturating_add(cache_read)
                    .saturating_add(output);
                let final_input = if sum == 0 && event.reported_total_tokens > 0 {
                    event.reported_total_tokens
                } else {
                    uncached_input
                };
                if final_input == 0 && cache_write == 0 && cache_read == 0 && output == 0 {
                    continue;
                }
                let model = if event.model.trim().is_empty() {
                    "unknown".to_owned()
                } else {
                    event.model.trim().to_owned()
                };
                let cost = event
                    .carried_cost
                    .filter(|c| c.is_finite() && *c > 0.0)
                    .or_else(|| {
                        (model != "unknown")
                            .then(|| {
                                pricing.estimated_cost_dollars(
                                    &model,
                                    event.tokens.pricing_tokens(),
                                    true,
                                )
                            })
                            .flatten()
                            .filter(|c| c.is_finite() && *c >= 0.0)
                    })
                    .unwrap_or(0.0);
                let quota_pool = match family_id.as_str() {
                    "claude" => "session_weekly",
                    "codex" => codex_quota_pool(&model),
                    "antigravity" => antigravity_quota_pool(&model, "", &model),
                    _ => "default",
                };
                let uid = match &event.id {
                    Some(id) if !id.is_empty() => format!("pi:id:{family_id}:{id}"),
                    _ => format!("{source_key}:{idx}:{ts_ms}"),
                };
                mapped.push(NewUsageEvent {
                    event_uid: uid,
                    timestamp_ms: ts_ms,
                    family_id,
                    source_track,
                    isolated_account_id,
                    isolated_identity_key,
                    time_granularity: GRANULARITY_EXACT.to_owned(),
                    span_start_ms: None,
                    source_key: source_key.clone(),
                    quota_pool: quota_pool.to_owned(),
                    model,
                    reasoning_effort: "standard".to_owned(),
                    uncached_input_tokens: final_input,
                    cache_write_tokens: cache_write,
                    cache_read_tokens: cache_read,
                    output_tokens: output,
                    reasoning_tokens: 0,
                    turn_count: 1,
                    estimated_cost_usd: cost,
                });
            }

            batches.push(PendingFileBatch {
                watermark_key: source_key.clone(),
                logical_source_key: source_key,
                physical_path: phys_str,
                size,
                modified_nanos,
                raw_event_count,
                guard_smaller_alt_copy: false,
                purge_other_watermarks_for_path: false,
                events: mapped,
            });
        }
    }
    Ok(())
}

fn canonical_or_self(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn file_fingerprint(path: &Path) -> Option<(i64, i64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let fp = LogFileFingerprint::from_metadata(&meta)?;
    Some((fp.size as i64, fp.modified_nanos))
}

fn sqlite_db_fingerprint(path: &Path) -> Option<(i64, i64)> {
    let db_meta = fs::metadata(path).ok()?;
    if !db_meta.is_file() {
        return None;
    }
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
            return Some((
                db_size.saturating_add(wal_size) as i64,
                db_mtime.max(wal_mtime),
            ));
        }
    }
    Some((db_size as i64, db_mtime))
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
