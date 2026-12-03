mod accounts;
pub mod auth;
pub mod cage;
mod client;
pub(crate) mod local_usage;
mod mapper;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
};

use chrono::{Duration, Utc};
use reqwest::StatusCode;
use thiserror::Error;

use crate::{
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderLink, ProviderNotice,
        ProviderNoticeTone, ProviderSnapshot, UsagePeriodSelection,
    },
    pricing::{ModelPricing, PricingStore},
    storage::Storage,
};

pub(crate) fn definition() -> ProviderDefinition {
    definition_for("claude", "Claude", true)
}

fn definition_for(id: &str, display_name: &str, fallback_enabled: bool) -> ProviderDefinition {
    let mut definition = ProviderDefinition {
        id: "claude".into(),
        display_name: display_name.into(),
        short_name: "Cl".into(),
        fallback_enabled,
        dynamic_quotas: true,
        local_usage_source_note: Some("From your Claude usage history (estimated)".into()),
        links: vec![
            ProviderLink::new("Status", "https://status.anthropic.com/"),
            ProviderLink::new("Dashboard", "https://claude.ai/settings/usage"),
        ],
        metrics: vec![
            MetricDefinition::quota(
                "claude.session",
                "Claude · 5h",
                "session",
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                "S",
            ),
            MetricDefinition::quota(
                "claude.weekly",
                "Claude · Week",
                "weekly",
                false,
                true,
                MetricSection::AlwaysVisible,
                true,
                "W",
            ),
            MetricDefinition::quota_or_value(
                "claude.extra",
                "Extra Usage",
                "extra",
                true,
                MetricSection::OnDemand,
                false,
                "E",
            ),
            MetricDefinition::value(
                "claude.rateLimitResets",
                "Rate Limit Resets",
                "rateLimitResets",
                true,
                MetricSection::OnDemand,
                false,
                "R",
                Some("resets"),
            ),
            MetricDefinition::trend("claude.trend"),
            MetricDefinition::usage(
                "claude.today",
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                "claude.yesterday",
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                "claude.last30",
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
        ],
    };
    if id != "claude" {
        definition.id = id.into();
        for metric in &mut definition.metrics {
            if let Some(suffix) = metric.id.strip_prefix("claude.") {
                metric.id = format!("{id}.{suffix}");
            }
            metric.default_pinned = false;
        }
    }
    definition
}

use self::{
    auth::{
        load_candidates, oauth_config, ClaudeCredential, ClaudeCredentialGeneration,
        ClaudeCredentialScope,
    },
    client::ClaudeClient,
    local_usage::scan_local_usage,
    mapper::map_usage,
};
use crate::providers::log_usage::scan_or_cached_usage;

#[derive(Debug, Error)]
pub enum ClaudeError {
    #[error("Not logged in. Run `claude` to authenticate.")]
    NotLoggedIn,
    #[error(
        "Claude Desktop login found, but its macOS-only encrypted session cannot be reused safely. Run `claude` in a terminal and sign in once."
    )]
    DesktopAppOnly,
    #[error("Your Claude session expired. Run `claude` to sign in again.")]
    SessionExpired,
    #[error("Your Claude token expired. Run `claude` to sign in again.")]
    TokenExpired,
    #[error("Claude OAuth settings contain an invalid URL.")]
    InvalidOAuthUrl,
    #[error("Refreshed Claude credentials could not be saved.")]
    AuthWrite,
    #[error("Claude login changed during refresh. Refresh again.")]
    CredentialsChanged,
    #[error("The Claude account changed while OpenQuota was running. Restart OpenQuota to reconnect it safely.")]
    AccountChanged,
    #[error("Claude usage request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("Claude returned an invalid usage response.")]
    InvalidResponse,
    #[error("Could not connect to Claude. Check your internet connection.")]
    ConnectionFailed,
    #[error("Local Claude usage logs could not be processed.")]
    LocalUsage,
    #[error("Claude account settings could not be loaded.")]
    AccountStore(#[from] crate::storage::StorageError),
}

const MANAGED_FAMILY: &str = "claude-managed";
const IGNORED_FAMILY: &str = "claude-ignored";

struct ClaudeSlotState {
    credential_scope: ClaudeCredentialScope,
    cage_target: Option<cage::CageAccountTarget>,
    removable_dir: Option<PathBuf>,
    removable_record: bool,
    account_identity: Option<String>,
    log_roots: Vec<PathBuf>,
    include_standard_logs: bool,
    include_pi: bool,
}

pub struct ClaudeProvider {
    definition: ProviderDefinition,
    slot_lock: Mutex<()>,
    slot: RwLock<ClaudeSlotState>,
    primary_cleared: AtomicBool,
    slot_epoch: AtomicU64,
    cage_backed: AtomicBool,
    active_flag: AtomicBool,
    cached_label: Mutex<Option<String>>,
    cached_email: Mutex<Option<String>>,
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    client: ClaudeClient,
    cached_credential_fingerprint: Mutex<Option<[u8; 32]>>,
    last_good: Mutex<Option<ProviderSnapshot>>,
    rate_limited_until: Mutex<Option<chrono::DateTime<Utc>>>,
}

struct ClaudeRuntimeConfig {
    definition: ProviderDefinition,
    credential_scope: ClaudeCredentialScope,
    cage_target: Option<cage::CageAccountTarget>,
    removable_dir: Option<PathBuf>,
    removable_record: bool,
    primary_cleared: bool,
    active_account: bool,
    account_label: Option<String>,
    account_identity: Option<String>,
    log_roots: Vec<PathBuf>,
    include_standard_logs: bool,
    include_pi: bool,
}

fn collect_known_cage_dirs(storage: &Storage) -> Vec<(PathBuf, bool, bool)> {
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();
    for (dir, is_active) in cage::discover_cage_config_dirs() {
        if seen.insert(cage::normalized_cage_dir_key(&dir)) {
            dirs.push((dir, is_active, false));
        }
    }
    let managed_records = storage
        .load_provider_account_records(MANAGED_FAMILY)
        .unwrap_or_default();
    for (_, _, payload_str) in &managed_records {
        if let Ok(payload) = serde_json::from_str::<serde_json::Value>(payload_str) {
            if payload.get("kind").and_then(serde_json::Value::as_str) == Some("cage") {
                if let Some(dir_str) = payload.get("configDir").and_then(serde_json::Value::as_str)
                {
                    if let Some(resolved) = cage::resolve_cage_config_dir(Path::new(dir_str)) {
                        if seen.insert(cage::normalized_cage_dir_key(&resolved)) {
                            dirs.push((resolved, false, true));
                        }
                    }
                }
            }
        }
    }
    dirs
}

fn looks_like_filesystem_path(input: &str) -> bool {
    let trimmed = input.trim();
    let bytes = trimmed.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/'))
        || trimmed.starts_with("\\\\")
        || trimmed.starts_with('/')
        || trimmed.starts_with("~/")
        || trimmed.starts_with("~\\")
        || trimmed.starts_with("./")
        || trimmed.starts_with(".\\")
}

fn write_saved_cli_identity_marker(auth_dir: &Path, identity: &str) -> Result<(), String> {
    let marker = serde_json::json!({ "accountIdentity": identity });
    fs::write(auth_dir.join(".openquota-account.json"), marker.to_string())
        .map_err(|_| "Account credentials could not be saved.".to_owned())
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn copy_saved_cli_directory(src_dir: &Path, dst_dir: &Path) -> Result<(), String> {
    let cred_bytes = fs::read(src_dir.join(".credentials.json"))
        .map_err(|_| "Account credentials could not be read.".to_owned())?;
    let marker_bytes = fs::read(src_dir.join(".openquota-account.json")).ok();
    fs::create_dir_all(dst_dir)
        .map_err(|_| "Account credentials could not be saved.".to_owned())?;
    fs::write(dst_dir.join(".credentials.json"), &cred_bytes)
        .map_err(|_| "Account credentials could not be saved.".to_owned())?;
    if let Some(marker) = marker_bytes {
        fs::write(dst_dir.join(".openquota-account.json"), &marker)
            .map_err(|_| "Account credentials could not be saved.".to_owned())?;
    }
    let src_projects = src_dir.join("projects");
    if src_projects.is_dir() {
        copy_dir_recursive(&src_projects, &dst_dir.join("projects"))
            .map_err(|_| "Account usage history could not be saved.".to_owned())?;
    }
    Ok(())
}

fn write_and_flush_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn archive_saved_cli_projects(
    app_data_dir: &Path,
    cli_dir: &Path,
    identity_hint: Option<&str>,
) -> Result<(), String> {
    static ARCHIVE_SEQ: AtomicU64 = AtomicU64::new(1);

    let projects_dir = cli_dir.join("projects");
    if !projects_dir.exists() {
        return Ok(());
    }
    let resolved_identity = identity_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            accounts::identity_for_scope(&ClaudeCredentialScope::ConfigDir {
                path: cli_dir.to_path_buf(),
                keychain_literal: cli_dir.to_string_lossy().into_owned(),
            })
        });
    let Some(identity) = resolved_identity else {
        return Err("Account usage history could not be archived.".to_owned());
    };

    let err_msg = || "Account usage history could not be archived.".to_owned();
    let id_hash = crate::hashing::sha256_hex(identity.as_bytes());
    let short_hash = &id_hash[..16.min(id_hash.len())];
    let archive_base = app_data_dir.join("claude").join("analytics-archive");
    fs::create_dir_all(&archive_base).map_err(|_| err_msg())?;

    let final_dir = archive_base.join(short_hash);
    let seq = ARCHIVE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let staging_dir = archive_base.join(format!(".staging_{short_hash}_{pid}_{seq}"));
    let _ = fs::remove_dir_all(&staging_dir);

    let staging_projects = staging_dir.join("projects");
    if fs::create_dir_all(&staging_projects).is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err_msg());
    }
    if final_dir.join("projects").is_dir()
        && copy_dir_recursive(&final_dir.join("projects"), &staging_projects).is_err()
    {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err_msg());
    }
    if !projects_dir.is_dir() || copy_dir_recursive(&projects_dir, &staging_projects).is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err_msg());
    }

    let marker_json = serde_json::json!({ "accountIdentity": identity }).to_string();
    if write_and_flush_file(
        &staging_dir.join(".openquota-identity"),
        identity.as_bytes(),
    )
    .is_err()
        || write_and_flush_file(
            &staging_dir.join(".openquota-account.json"),
            marker_json.as_bytes(),
        )
        .is_err()
    {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err_msg());
    }

    if final_dir.exists() {
        let swap_dir = archive_base.join(format!(".swap_{short_hash}_{pid}_{seq}"));
        let _ = fs::remove_dir_all(&swap_dir);
        if fs::rename(&final_dir, &swap_dir).is_err() {
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err_msg());
        }
        if fs::rename(&staging_dir, &final_dir).is_err() {
            let _ = fs::rename(&swap_dir, &final_dir);
            let _ = fs::remove_dir_all(&staging_dir);
            return Err(err_msg());
        }
        let _ = fs::remove_dir_all(&swap_dir);
    } else if fs::rename(&staging_dir, &final_dir).is_err() {
        let _ = fs::remove_dir_all(&staging_dir);
        return Err(err_msg());
    }

    Ok(())
}

pub(crate) fn archived_isolated_analytics_sources(app_data_dir: &Path) -> Vec<(String, PathBuf)> {
    let archive_base = app_data_dir.join("claude").join("analytics-archive");
    let Ok(entries) = fs::read_dir(&archive_base) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() || ft.is_symlink() {
            continue;
        }
        let dir = entry.path();
        if !dir.join("projects").is_dir() {
            continue;
        }
        let identity = fs::read_to_string(dir.join(".openquota-identity"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                fs::read(dir.join(".openquota-account.json"))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .and_then(|val| {
                        val.get("accountIdentity")
                            .and_then(serde_json::Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                    })
            });
        if let Some(identity) = identity {
            out.push((identity, dir));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

pub(crate) fn probe_live_active_for_family(
    runtimes: &[&ClaudeProvider],
) -> Option<(String, String)> {
    if auth::has_local_credentials(&ClaudeCredentialScope::Standard) {
        let live_id = accounts::identity_for_scope(&ClaudeCredentialScope::Standard)?;
        let mut best: Option<(bool, String, String)> = None;
        for rt in runtimes {
            if rt.primary_cleared.load(Ordering::SeqCst) {
                continue;
            }
            let rt_identity = rt.current_account_identity();
            let matches = if let Some(expected) = rt_identity.as_deref() {
                expected == live_id
            } else {
                rt.provider_id() == "claude"
                    && !rt.is_cage_backed_runtime()
                    && matches!(
                        rt.current_credential_scope(),
                        ClaudeCredentialScope::Standard
                    )
            };
            if matches {
                let is_primary = rt.provider_id() == "claude";
                let should_take = match &best {
                    None => true,
                    Some((prev_primary, _, _)) => is_primary && !*prev_primary,
                };
                if should_take {
                    best = Some((is_primary, rt.provider_id().to_owned(), live_id.clone()));
                }
            }
        }
        return best.map(|(_, pid, id)| (pid, id));
    }

    let first_rt = runtimes.first()?;
    let all_cage_dirs = collect_known_cage_dirs(&first_rt.storage);
    if all_cage_dirs.is_empty() {
        return None;
    }
    let active_cage = cage::targets_from_dirs_detailed(&all_cage_dirs)
        .into_iter()
        .find(|target| target.is_active_profile)?;
    let mut best: Option<(bool, String, String)> = None;
    for rt in runtimes {
        if rt.primary_cleared.load(Ordering::SeqCst) {
            continue;
        }
        if rt.current_account_identity().as_deref() == Some(active_cage.identity.as_str()) {
            let is_primary = rt.provider_id() == "claude";
            let should_take = match &best {
                None => true,
                Some((prev_primary, _, _)) => is_primary && !*prev_primary,
            };
            if should_take {
                best = Some((
                    is_primary,
                    rt.provider_id().to_owned(),
                    active_cage.identity.clone(),
                ));
            }
        }
    }
    best.map(|(_, pid, id)| (pid, id))
}

pub(crate) fn runtimes(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    app_data_dir: &Path,
) -> Result<Vec<Arc<dyn crate::providers::UsageProvider>>, ClaudeError> {
    let mut discovery = accounts::discover(&storage)?;
    let ignored_identities = storage
        .load_provider_account_records(IGNORED_FAMILY)
        .unwrap_or_default()
        .into_iter()
        .map(|(id, _, _)| id)
        .collect::<HashSet<_>>();
    if discovery
        .default_account
        .as_ref()
        .is_some_and(|acc| ignored_identities.contains(&acc.identity))
    {
        discovery.default_account = None;
    }
    discovery
        .accounts
        .retain(|acc| !ignored_identities.contains(&acc.identity));

    let all_cage_dirs = collect_known_cage_dirs(&storage);
    let cage_targets = cage::targets_from_dirs_detailed(&all_cage_dirs);
    let mut managed_records = storage
        .load_provider_account_records(MANAGED_FAMILY)
        .unwrap_or_default();

    let primary_managed = managed_records
        .iter()
        .find(|(_, pid, _)| pid == "claude")
        .cloned();
    let explicit_primary_claimed = primary_managed
        .as_ref()
        .is_some_and(|(id, _, payload_str)| {
            if id == crate::storage::PRIMARY_CLEARED_IDENTITY {
                return true;
            }
            let kind = serde_json::from_str::<serde_json::Value>(payload_str)
                .ok()
                .and_then(|v| {
                    v.get("kind")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                });
            match kind.as_deref() {
                Some("saved_cli") => saved_cli_dir(app_data_dir, "claude")
                    .join(".credentials.json")
                    .is_file(),
                Some("cage" | "cage_member") => cage_targets.iter().any(|t| &t.identity == id),
                _ => false,
            }
        });

    if explicit_primary_claimed {
        let mut occupied_for_demote = HashSet::from(["claude".to_owned()]);
        for (_, pid, _) in &managed_records {
            occupied_for_demote.insert(pid.clone());
        }
        for acc in &mut discovery.accounts {
            if acc.id == "claude" {
                acc.id = crate::providers::allocate_family_account_id(
                    "claude",
                    &managed_records,
                    &occupied_for_demote,
                    &acc.identity,
                );
            }
            occupied_for_demote.insert(acc.id.clone());
        }
        if let Some(mut default_acc) = discovery.default_account.take() {
            default_acc.id = crate::providers::allocate_family_account_id(
                "claude",
                &managed_records,
                &occupied_for_demote,
                &default_acc.identity,
            );
            discovery.accounts.insert(0, default_acc);
        }
    }

    let client = ClaudeClient::new()?;
    let mut configs = runtime_configs(discovery);

    let mut occupied_ids = configs
        .iter()
        .map(|c| c.definition.id.clone())
        .collect::<HashSet<_>>();
    let mut occupied_identities = configs
        .iter()
        .filter_map(|c| c.account_identity.clone())
        .collect::<HashSet<_>>();

    if let Some((managed_id, _, payload_str)) = primary_managed {
        if let Some(primary_slot) = configs
            .iter_mut()
            .find(|c| c.definition.id == "claude" && c.account_identity.is_none())
        {
            if managed_id == crate::storage::PRIMARY_CLEARED_IDENTITY {
                primary_slot.primary_cleared = true;
                primary_slot.active_account = false;
            } else {
                let payload_val = serde_json::from_str::<serde_json::Value>(&payload_str).ok();
                let kind = payload_val
                    .as_ref()
                    .and_then(|v| v.get("kind").and_then(serde_json::Value::as_str));
                let primary_cli_dir = saved_cli_dir(app_data_dir, "claude");
                if kind == Some("saved_cli") && primary_cli_dir.join(".credentials.json").is_file()
                {
                    occupied_identities.insert(managed_id.clone());
                    let label = payload_val.and_then(|v| {
                        v.get("customName")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned)
                    });
                    primary_slot.credential_scope = ClaudeCredentialScope::ConfigDir {
                        path: primary_cli_dir.clone(),
                        keychain_literal: primary_cli_dir.to_string_lossy().into_owned(),
                    };
                    primary_slot.removable_dir = Some(primary_cli_dir);
                    primary_slot.removable_record = true;
                    primary_slot.active_account = false;
                    primary_slot.account_label = label;
                    primary_slot.account_identity = Some(managed_id);
                    primary_slot.include_standard_logs = true;
                    primary_slot.include_pi = true;
                } else if matches!(kind, Some("cage" | "cage_member")) {
                    if let Some(matched_cage) = cage_targets
                        .iter()
                        .find(|t| t.identity == managed_id)
                        .cloned()
                    {
                        occupied_identities.insert(matched_cage.identity.clone());
                        primary_slot.account_label = Some(matched_cage.label.clone());
                        primary_slot.active_account = matched_cage.is_active_profile;
                        primary_slot.account_identity = Some(matched_cage.identity.clone());
                        primary_slot.cage_target = Some(matched_cage);
                        primary_slot.removable_record = true;
                        primary_slot.include_standard_logs = false;
                        primary_slot.include_pi = false;
                    }
                }
            }
        }
    }

    let standard_cli_present = auth::has_local_credentials(&ClaudeCredentialScope::Standard)
        && configs
            .iter()
            .any(|c| c.definition.id == "claude" && c.account_identity.is_some());
    let mut cage_iter = cage_targets.into_iter().peekable();

    if !standard_cli_present {
        if let Some(primary_slot) = configs.iter_mut().find(|c| {
            c.definition.id == "claude" && c.account_identity.is_none() && !c.primary_cleared
        }) {
            if let Some(first_cage) = cage_iter.next() {
                occupied_identities.insert(first_cage.identity.clone());
                if let Some(pos) = managed_records
                    .iter()
                    .position(|(id_key, _, _)| id_key == &first_cage.identity)
                {
                    let (id_key, prev_pid, payload) = managed_records[pos].clone();
                    if prev_pid != "claude" {
                        let _ = storage.delete_provider_account_record(MANAGED_FAMILY, "claude");
                        let _ = storage.save_provider_account_record(
                            MANAGED_FAMILY,
                            &id_key,
                            "claude",
                            &payload,
                        );
                        managed_records[pos].1 = "claude".to_owned();
                    }
                }
                primary_slot.account_label = Some(first_cage.label.clone());
                primary_slot.active_account = first_cage.is_active_profile;
                primary_slot.account_identity = Some(first_cage.identity.clone());
                primary_slot.cage_target = Some(first_cage);
                primary_slot.include_standard_logs = false;
                primary_slot.include_pi = false;
            }
        }
    }

    let primary_is_cleared = configs
        .iter()
        .any(|c| c.definition.id == "claude" && c.primary_cleared);

    for target in cage_iter {
        if primary_is_cleared {
            break;
        }
        if occupied_identities.contains(&target.identity) {
            continue;
        }
        let managed_entry = managed_records
            .iter()
            .find(|(id_key, _, _)| id_key == &target.identity)
            .cloned();
        let provider_id = if let Some((_, pid, _)) = managed_entry
            .as_ref()
            .filter(|(_, pid, _)| !occupied_ids.contains(pid))
        {
            pid.clone()
        } else {
            let allocated = crate::providers::allocate_family_account_id(
                "claude",
                &managed_records,
                &occupied_ids,
                &target.identity,
            );
            let member_payload = serde_json::json!({
                "kind": "cage_member",
                "configDir": target.config_dir.to_string_lossy(),
                "accountId": target.account_id,
            })
            .to_string();
            let _ = storage.save_provider_account_record(
                MANAGED_FAMILY,
                &target.identity,
                &allocated,
                &member_payload,
            );
            managed_records.push((target.identity.clone(), allocated.clone(), member_payload));
            allocated
        };
        let is_official_dir = cage::discover_cage_config_dirs().iter().any(|(d, _)| {
            cage::normalized_cage_dir_key(d) == cage::normalized_cage_dir_key(&target.config_dir)
        });
        let is_removable = !is_official_dir
            || managed_entry
                .as_ref()
                .and_then(|(_, _, p)| serde_json::from_str::<serde_json::Value>(p).ok())
                .and_then(|v| {
                    v.get("kind")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .as_deref()
                == Some("cage");
        occupied_ids.insert(provider_id.clone());
        occupied_identities.insert(target.identity.clone());
        configs.push(ClaudeRuntimeConfig {
            definition: definition_for(&provider_id, "Claude", false),
            credential_scope: ClaudeCredentialScope::Standard,
            account_label: Some(target.label.clone()),
            active_account: target.is_active_profile,
            account_identity: Some(target.identity.clone()),
            cage_target: Some(target),
            removable_dir: None,
            removable_record: is_removable,
            primary_cleared: false,
            log_roots: Vec::new(),
            include_standard_logs: false,
            include_pi: false,
        });
    }

    for (identity, provider_id, payload_str) in managed_records {
        if identity == crate::storage::PRIMARY_CLEARED_IDENTITY
            || occupied_ids.contains(&provider_id)
            || occupied_identities.contains(&identity)
        {
            continue;
        }
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(&payload_str) else {
            continue;
        };
        if payload.get("kind").and_then(serde_json::Value::as_str) != Some("saved_cli") {
            continue;
        }
        let auth_dir = saved_cli_dir(app_data_dir, &provider_id);
        if !auth_dir.join(".credentials.json").is_file() {
            continue;
        }
        occupied_ids.insert(provider_id.clone());
        occupied_identities.insert(identity.clone());
        let label = payload
            .get("customName")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        configs.push(ClaudeRuntimeConfig {
            definition: definition_for(&provider_id, "Claude", false),
            credential_scope: ClaudeCredentialScope::ConfigDir {
                path: auth_dir.clone(),
                keychain_literal: auth_dir.to_string_lossy().into_owned(),
            },
            cage_target: None,
            removable_dir: Some(auth_dir),
            removable_record: true,
            primary_cleared: false,
            active_account: false,
            account_label: label,
            account_identity: Some(identity),
            log_roots: Vec::new(),
            include_standard_logs: false,
            include_pi: false,
        });
    }

    Ok(configs
        .into_iter()
        .map(|config| {
            Arc::new(ClaudeProvider::new_scoped(
                config,
                storage.clone(),
                pricing.clone(),
                client.clone(),
            )) as Arc<dyn crate::providers::UsageProvider>
        })
        .collect())
}

fn runtime_configs(discovery: accounts::ClaudeAccountDiscovery) -> Vec<ClaudeRuntimeConfig> {
    let mut configs = Vec::new();
    // A bare-ID account that moved to a config dir is still the `claude` card, so it replaces the
    // empty default-login placeholder instead of colliding with a second runtime of the same ID.
    let has_bare_scoped_account = discovery
        .accounts
        .iter()
        .any(|account| account.id == "claude");
    if let Some(account) = discovery.default_account {
        configs.push(ClaudeRuntimeConfig {
            definition: definition_for(&account.id, &account.display_name, true),
            credential_scope: ClaudeCredentialScope::Standard,
            cage_target: None,
            removable_dir: None,
            removable_record: false,
            primary_cleared: false,
            active_account: true,
            account_label: account.label,
            account_identity: Some(account.identity),
            log_roots: account.log_roots,
            include_standard_logs: true,
            include_pi: true,
        });
    } else if !has_bare_scoped_account {
        configs.push(ClaudeRuntimeConfig {
            definition: definition(),
            credential_scope: ClaudeCredentialScope::Standard,
            cage_target: None,
            removable_dir: None,
            removable_record: false,
            primary_cleared: false,
            active_account: true,
            account_label: None,
            account_identity: None,
            log_roots: Vec::new(),
            include_standard_logs: true,
            include_pi: true,
        });
    }
    for account in discovery.accounts {
        configs.push(ClaudeRuntimeConfig {
            definition: definition_for(&account.id, &account.display_name, false),
            credential_scope: account.credential_scope,
            cage_target: None,
            removable_dir: None,
            removable_record: false,
            primary_cleared: false,
            active_account: false,
            account_label: account.label,
            account_identity: Some(account.identity),
            log_roots: account.log_roots,
            include_standard_logs: false,
            include_pi: false,
        });
    }
    configs
}

fn apply_cage_isolation(definition: &mut ProviderDefinition) {
    // Strict host isolation: Cage accounts run inside an isolated VM/proxy environment
    // and must never expose host-browser quick links to claude.ai or anthropic.com.
    definition.links.clear();
    definition.local_usage_source_note = Some(cage::CAGE_USAGE_SOURCE_NOTE.into());
}

#[derive(Debug, Clone)]
pub(crate) struct ClaudeIsolatedSource {
    pub(crate) provider_id: String,
    pub(crate) identity_key: Option<String>,
    pub(crate) log_roots: Vec<PathBuf>,
    pub(crate) cage_target: Option<cage::CageAccountTarget>,
}

impl ClaudeProvider {
    pub(crate) fn is_cage_backed_runtime(&self) -> bool {
        self.current_cage_target().is_some() || self.cage_backed.load(Ordering::Relaxed)
    }

    pub(crate) fn live_analytics_identity(&self) -> Option<String> {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return None;
        }
        let slot = self.slot.read().ok()?;
        if let Some(target) = &slot.cage_target {
            return Some(cage::resolve_live_cage_target(target).analytics_identity);
        }
        slot.account_identity.clone().or_else(|| {
            matches!(
                slot.credential_scope,
                ClaudeCredentialScope::ConfigDir { .. }
            )
            .then(|| accounts::identity_for_scope(&slot.credential_scope))
            .flatten()
        })
    }

    pub(crate) fn isolated_analytics_source(&self) -> Option<ClaudeIsolatedSource> {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return None;
        }
        let slot = self.slot.read().ok()?;
        let mut log_roots = slot.log_roots.clone();
        if let ClaudeCredentialScope::ConfigDir { path, .. } = &slot.credential_scope {
            log_roots.push(path.clone());
        }
        log_roots.sort();
        log_roots.dedup();
        let live_cage = slot
            .cage_target
            .as_ref()
            .map(cage::resolve_live_cage_target);
        if log_roots.is_empty() && live_cage.is_none() {
            return None;
        }
        let identity_key = if let Some(ref target) = live_cage {
            Some(target.analytics_identity.clone())
        } else {
            slot.account_identity.clone().or_else(|| {
                matches!(
                    slot.credential_scope,
                    ClaudeCredentialScope::ConfigDir { .. }
                )
                .then(|| accounts::identity_for_scope(&slot.credential_scope))
                .flatten()
            })
        };
        Some(ClaudeIsolatedSource {
            provider_id: self.provider_id().to_owned(),
            identity_key,
            log_roots,
            cage_target: live_cage,
        })
    }

    #[cfg(test)]
    pub fn new(storage: Arc<Storage>, pricing: Arc<PricingStore>) -> Result<Self, ClaudeError> {
        Ok(Self::new_scoped(
            ClaudeRuntimeConfig {
                definition: definition(),
                credential_scope: ClaudeCredentialScope::Standard,
                cage_target: None,
                removable_dir: None,
                removable_record: false,
                primary_cleared: false,
                active_account: true,
                account_label: None,
                account_identity: None,
                log_roots: Vec::new(),
                include_standard_logs: true,
                include_pi: true,
            },
            storage,
            pricing,
            ClaudeClient::new()?,
        ))
    }

    fn new_scoped(
        mut config: ClaudeRuntimeConfig,
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        client: ClaudeClient,
    ) -> Self {
        let is_cage = config.cage_target.is_some();
        if is_cage {
            apply_cage_isolation(&mut config.definition);
        }
        let initial_email = if config.primary_cleared {
            None
        } else if let Some(target) = &config.cage_target {
            target.email.clone()
        } else {
            accounts::email_for_scope(&config.credential_scope)
        };
        Self {
            definition: config.definition,
            slot_lock: Mutex::new(()),
            slot: RwLock::new(ClaudeSlotState {
                credential_scope: config.credential_scope,
                cage_target: config.cage_target,
                removable_dir: config.removable_dir,
                removable_record: config.removable_record,
                account_identity: config.account_identity,
                log_roots: config.log_roots,
                include_standard_logs: config.include_standard_logs,
                include_pi: config.include_pi,
            }),
            primary_cleared: AtomicBool::new(config.primary_cleared),
            slot_epoch: AtomicU64::new(1),
            cage_backed: AtomicBool::new(is_cage),
            active_flag: AtomicBool::new(config.active_account),
            cached_label: Mutex::new(config.account_label),
            cached_email: Mutex::new(initial_email),
            storage,
            pricing,
            client,
            cached_credential_fingerprint: Mutex::new(None),
            last_good: Mutex::new(None),
            rate_limited_until: Mutex::new(None),
        }
    }

    fn provider_id(&self) -> &str {
        &self.definition.id
    }

    fn current_account_identity(&self) -> Option<String> {
        self.slot
            .read()
            .ok()
            .and_then(|slot| slot.account_identity.clone())
    }

    fn current_cage_target(&self) -> Option<cage::CageAccountTarget> {
        self.slot
            .read()
            .ok()
            .and_then(|slot| slot.cage_target.clone())
    }

    fn current_credential_scope(&self) -> ClaudeCredentialScope {
        self.slot
            .read()
            .ok()
            .map(|slot| slot.credential_scope.clone())
            .unwrap_or(ClaudeCredentialScope::Standard)
    }

    fn ensure_epoch(&self, expected_epoch: u64) -> Result<(), ClaudeError> {
        (self.slot_epoch.load(Ordering::SeqCst) == expected_epoch)
            .then_some(())
            .ok_or(ClaudeError::AccountChanged)
    }

    fn refresh_inner(&self) -> Result<ProviderSnapshot, ClaudeError> {
        let start_epoch = self.slot_epoch.load(Ordering::SeqCst);
        if self.primary_cleared.load(Ordering::SeqCst) {
            return Err(ClaudeError::NotLoggedIn);
        }
        if let Some(target) = self.current_cage_target() {
            let known_dirs = collect_known_cage_dirs(&self.storage)
                .into_iter()
                .map(|(dir, _, _)| dir)
                .collect::<Vec<_>>();
            let pricing = self.pricing.current();
            let (snapshot, dynamic_label, dynamic_email, active) =
                cage::refresh_cage_target_in_context(
                    self.provider_id(),
                    &target,
                    &known_dirs,
                    &pricing,
                    Utc::now(),
                )
                .map_err(|_| ClaudeError::NotLoggedIn)?;
            self.ensure_epoch(start_epoch)?;
            self.active_flag.store(active, Ordering::Relaxed);
            if let Ok(mut guard) = self.cached_label.lock() {
                *guard = Some(dynamic_label);
            }
            if let Ok(mut guard) = self.cached_email.lock() {
                *guard = dynamic_email;
            }
            return Ok(snapshot);
        }
        let config = oauth_config()?;
        let snapshot = self.refresh_inner_with_config(&config)?;
        self.ensure_epoch(start_epoch)?;
        if !self.is_cage_backed_runtime() {
            let scope = self.current_credential_scope();
            if let Some(email) = accounts::email_for_scope(&scope) {
                if let Ok(mut guard) = self.cached_email.lock() {
                    *guard = Some(email);
                }
            }
        }
        Ok(snapshot)
    }

    fn refresh_inner_with_config(
        &self,
        config: &auth::ClaudeOAuthConfig,
    ) -> Result<ProviderSnapshot, ClaudeError> {
        let mut credential_reloads_remaining = 1;
        loop {
            match self.refresh_inner_once(config) {
                Err(ClaudeError::CredentialsChanged) if credential_reloads_remaining > 0 => {
                    credential_reloads_remaining -= 1;
                    crate::app_info!(
                        "auth:claude",
                        "credential source changed during refresh; reloading current login"
                    );
                }
                Ok(snapshot) => {
                    self.ensure_account_identity_current()?;
                    return Ok(snapshot);
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn refresh_inner_once(
        &self,
        config: &auth::ClaudeOAuthConfig,
    ) -> Result<ProviderSnapshot, ClaudeError> {
        self.ensure_account_identity_current()?;
        let credential_scope = self.current_credential_scope();
        let candidates = load_candidates(&credential_scope);
        if candidates.is_empty() {
            if matches!(credential_scope, ClaudeCredentialScope::Standard)
                && self.provider_id() == "claude"
            {
                let all_cage_dirs = collect_known_cage_dirs(&self.storage);
                let known_dirs = all_cage_dirs
                    .iter()
                    .map(|(dir, _, _)| dir.clone())
                    .collect::<Vec<_>>();
                if let Some(target) = cage::targets_from_dirs_detailed(&all_cage_dirs)
                    .into_iter()
                    .next()
                {
                    self.cage_backed.store(true, Ordering::Relaxed);
                    let pricing = self.pricing.current();
                    if let Ok((snapshot, dynamic_label, dynamic_email, active)) =
                        cage::refresh_cage_target_in_context(
                            self.provider_id(),
                            &target,
                            &known_dirs,
                            &pricing,
                            Utc::now(),
                        )
                    {
                        self.active_flag.store(active, Ordering::Relaxed);
                        if let Ok(mut guard) = self.cached_label.lock() {
                            *guard = Some(dynamic_label);
                        }
                        if let Ok(mut guard) = self.cached_email.lock() {
                            *guard = dynamic_email;
                        }
                        return Ok(snapshot);
                    }
                    return Err(ClaudeError::NotLoggedIn);
                }
            }
            crate::app_info!("auth:claude", "no reusable CLI credentials found");
            return Err(
                if matches!(credential_scope, ClaudeCredentialScope::Standard)
                    && auth::has_desktop_app_data()
                {
                    ClaudeError::DesktopAppOnly
                } else {
                    ClaudeError::NotLoggedIn
                },
            );
        }
        crate::app_debug!(
            "auth:claude",
            "credential candidates loaded ({})",
            candidates.len()
        );
        let now = Utc::now();
        let pricing = self.pricing.current();
        let mut credential_generation = ClaudeCredentialGeneration::from_candidates(&candidates);
        let mut last_auth_error = None;
        for mut credential in candidates {
            match self.refresh_candidate(
                &mut credential,
                config,
                now,
                &pricing,
                &mut credential_generation,
            ) {
                Ok(snapshot) => return Ok(snapshot),
                Err(error @ (ClaudeError::SessionExpired | ClaudeError::TokenExpired)) => {
                    last_auth_error = Some(error);
                }
                Err(error) => return Err(error),
            }
        }
        Err(last_auth_error.unwrap_or(ClaudeError::NotLoggedIn))
    }

    fn ensure_account_identity_current(&self) -> Result<(), ClaudeError> {
        let Some(expected) = self.current_account_identity() else {
            return Ok(());
        };
        let scope = self.current_credential_scope();
        (accounts::identity_for_scope(&scope).as_deref() == Some(expected.as_str()))
            .then_some(())
            .ok_or(ClaudeError::AccountChanged)
    }

    fn refresh_candidate(
        &self,
        credential: &mut ClaudeCredential,
        config: &auth::ClaudeOAuthConfig,
        now: chrono::DateTime<Utc>,
        pricing: &ModelPricing,
        credential_generation: &mut ClaudeCredentialGeneration,
    ) -> Result<ProviderSnapshot, ClaudeError> {
        let mut warnings = Vec::new();
        let cache_id = crate::providers::UsageProvider::cache_identity(self);
        let (log_roots, include_standard_logs, include_pi) = self
            .slot
            .read()
            .ok()
            .map(|slot| {
                (
                    slot.log_roots.clone(),
                    slot.include_standard_logs,
                    slot.include_pi,
                )
            })
            .unwrap_or_else(|| (Vec::new(), true, true));
        let usage = scan_or_cached_usage(
            &self.storage,
            self.provider_id(),
            cache_id.as_borrowed(),
            "Claude",
            || {
                scan_local_usage(
                    &self.storage,
                    now,
                    pricing,
                    self.provider_id(),
                    &log_roots,
                    include_standard_logs,
                    include_pi,
                )
            },
            &mut warnings,
        );

        if credential.inference_only {
            return Ok(ProviderSnapshot {
                provider_id: self.provider_id().into(),
                plan: plan_name(credential),
                quotas: Vec::new(),
                value_metrics: Vec::new(),
                status_metrics: Vec::new(),
                notices: Vec::new(),
                usage,
                warnings,
                refreshed_at: now,
            });
        }
        if !credential.has_profile_scope() {
            warnings.push(
                "Re-login for live usage. Run `claude` and sign in again to restore subscription limits."
                    .into(),
            );
            return Ok(ProviderSnapshot {
                provider_id: self.provider_id().into(),
                plan: plan_name(credential),
                quotas: Vec::new(),
                value_metrics: Vec::new(),
                status_metrics: Vec::new(),
                notices: Vec::new(),
                usage,
                warnings,
                refreshed_at: now,
            });
        }
        let credential_scope = self.current_credential_scope();
        self.activate_live_usage_cache(credential.fingerprint());
        if credential.needs_refresh(now.timestamp_millis()) {
            let previous_fingerprint = credential.fingerprint();
            refresh_credential(
                &self.client,
                credential,
                config,
                now,
                &mut warnings,
                credential_generation,
                &credential_scope,
            )?;
            self.replace_live_usage_fingerprint(previous_fingerprint, credential.fingerprint());
        }

        let cooldown_until = self
            .rate_limited_until
            .lock()
            .ok()
            .and_then(|value| *value)
            .filter(|until| now < *until);
        if let Some(until) = cooldown_until {
            let retry = until.signed_duration_since(now).num_seconds().max(0) as u64;
            if let Some(mut snapshot) = self.last_good.lock().ok().and_then(|value| value.clone()) {
                snapshot.usage = usage;
                snapshot.warnings.push(
                    "Claude live usage is rate limited; showing the last successful limits.".into(),
                );
                snapshot.notices = vec![rate_limit_notice(retry, true)];
                snapshot.refreshed_at = now;
                return Ok(snapshot);
            }
            warnings.push(format!(
                "Claude live usage is rate limited; retrying in about {}.",
                retry_minutes(retry)
            ));
            return Ok(ProviderSnapshot {
                provider_id: self.provider_id().into(),
                plan: plan_name(credential),
                quotas: Vec::new(),
                value_metrics: Vec::new(),
                status_metrics: Vec::new(),
                notices: vec![rate_limit_notice(retry, false)],
                usage,
                warnings,
                refreshed_at: now,
            });
        }

        let token = credential.access_token().ok_or(ClaudeError::NotLoggedIn)?;
        let (mut status, mut body, mut retry_after) = self.client.fetch_usage(token, config)?;
        if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
            let previous_fingerprint = credential.fingerprint();
            refresh_credential(
                &self.client,
                credential,
                config,
                now,
                &mut warnings,
                credential_generation,
                &credential_scope,
            )?;
            self.replace_live_usage_fingerprint(previous_fingerprint, credential.fingerprint());
            let token = credential.access_token().ok_or(ClaudeError::TokenExpired)?;
            (status, body, retry_after) = self.client.fetch_usage(token, config)?;
        }
        if auth::credential_generation(&credential_scope) != *credential_generation {
            return Err(ClaudeError::CredentialsChanged);
        }
        if status == StatusCode::TOO_MANY_REQUESTS {
            let retry = retry_after.unwrap_or(5 * 60);
            if let Ok(mut until) = self.rate_limited_until.lock() {
                *until = Some(now + Duration::seconds(retry as i64));
            }
            if let Some(mut snapshot) = self.last_good.lock().ok().and_then(|value| value.clone()) {
                snapshot.usage = usage;
                snapshot.warnings.push(format!(
                    "Claude live usage is rate limited; retrying in about {}.",
                    retry_minutes(retry)
                ));
                snapshot.notices = vec![rate_limit_notice(retry, true)];
                snapshot.refreshed_at = now;
                return Ok(snapshot);
            }
            warnings.push(format!(
                "Claude live usage is rate limited; retrying in about {}.",
                retry_minutes(retry)
            ));
            return Ok(ProviderSnapshot {
                provider_id: self.provider_id().into(),
                plan: plan_name(credential),
                quotas: Vec::new(),
                value_metrics: Vec::new(),
                status_metrics: Vec::new(),
                notices: vec![rate_limit_notice(retry, false)],
                usage,
                warnings,
                refreshed_at: now,
            });
        }
        self.build_snapshot(status, &body, credential, usage, warnings, now)
    }

    fn build_snapshot(
        &self,
        status: StatusCode,
        body: &serde_json::Value,
        credential: &ClaudeCredential,
        usage: crate::models::UsageHistory,
        warnings: Vec<String>,
        now: chrono::DateTime<Utc>,
    ) -> Result<ProviderSnapshot, ClaudeError> {
        let mapped = map_usage(status, body, &credential.oauth)?;
        let snapshot = ProviderSnapshot {
            provider_id: self.provider_id().into(),
            plan: mapped.plan,
            quotas: mapped.quotas,
            value_metrics: mapped.value_metrics,
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage,
            warnings,
            refreshed_at: now,
        };
        if let Ok(mut last) = self.last_good.lock() {
            *last = Some(snapshot.clone());
        }
        if let Ok(mut until) = self.rate_limited_until.lock() {
            *until = None;
        }
        Ok(snapshot)
    }

    fn activate_live_usage_cache(&self, fingerprint: [u8; 32]) {
        let changed = self
            .cached_credential_fingerprint
            .lock()
            .map(|mut active| {
                if active.as_ref() == Some(&fingerprint) {
                    false
                } else {
                    *active = Some(fingerprint);
                    true
                }
            })
            .unwrap_or(true);
        if !changed {
            return;
        }
        if let Ok(mut last) = self.last_good.lock() {
            *last = None;
        }
        if let Ok(mut until) = self.rate_limited_until.lock() {
            *until = None;
        }
    }

    fn replace_live_usage_fingerprint(&self, previous: [u8; 32], current: [u8; 32]) {
        if let Ok(mut active) = self.cached_credential_fingerprint.lock() {
            if active.as_ref() == Some(&previous) {
                *active = Some(current);
            }
        }
    }
}

fn rate_limit_notice(retry_seconds: u64, showing_stale_limits: bool) -> ProviderNotice {
    let retry = if retry_seconds == 0 {
        "Ready to retry".to_owned()
    } else {
        format!("Retrying in about {}", retry_minutes(retry_seconds))
    };
    ProviderNotice {
        id: "rateLimited".into(),
        title: "Live usage paused".into(),
        message: if showing_stale_limits {
            format!("Showing the last successful limits · {retry}")
        } else {
            retry
        },
        tone: ProviderNoticeTone::Warning,
    }
}

fn retry_minutes(retry_seconds: u64) -> String {
    let minutes = retry_seconds.div_ceil(60);
    format!(
        "{minutes} {}",
        if minutes == 1 { "minute" } else { "minutes" }
    )
}

fn refresh_credential(
    client: &ClaudeClient,
    credential: &mut ClaudeCredential,
    config: &auth::ClaudeOAuthConfig,
    now: chrono::DateTime<Utc>,
    warnings: &mut Vec<String>,
    credential_generation: &mut ClaudeCredentialGeneration,
    credential_scope: &ClaudeCredentialScope,
) -> Result<(), ClaudeError> {
    let refresh_token = credential
        .oauth
        .refresh_token
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or(ClaudeError::TokenExpired)?;
    let refreshed = client.refresh_token(refresh_token, config)?;
    match credential.update_and_save(
        refreshed.access_token,
        refreshed.refresh_token,
        refreshed.expires_in,
        now.timestamp_millis(),
        credential_generation,
        credential_scope,
    ) {
        Ok(true) => {
            *credential_generation = credential_generation
                .replacing(credential)
                .ok_or(ClaudeError::CredentialsChanged)?;
        }
        Ok(false) => {}
        Err(ClaudeError::CredentialsChanged) => return Err(ClaudeError::CredentialsChanged),
        Err(_) => {
            crate::app_error!(
                "auth:claude",
                "failed to persist rotated credentials; using them for this session only"
            );
            warnings.push(
                "The refreshed Claude login is active for this session but could not be saved."
                    .into(),
            );
        }
    }
    Ok(())
}

fn plan_name(credential: &ClaudeCredential) -> Option<String> {
    credential.oauth.subscription_type.as_ref().map(|value| {
        let mut chars = value.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
            .unwrap_or_default()
    })
}

fn saved_cli_dir(app_data_dir: &Path, provider_id: &str) -> PathBuf {
    let suffix = provider_id
        .split_once('@')
        .map(|(_, suffix)| suffix)
        .unwrap_or(provider_id);
    app_data_dir
        .join("claude")
        .join("accounts")
        .join(format!("cli_{suffix}"))
}

fn normalize_claude_credential_json(input: &str) -> Option<String> {
    let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if value.get("claudeAiOauth").is_some() {
            return Some(trimmed.to_owned());
        }
        let access = value
            .get("accessToken")
            .or_else(|| value.get("access_token"))
            .and_then(serde_json::Value::as_str);
        let refresh = value
            .get("refreshToken")
            .or_else(|| value.get("refresh_token"))
            .and_then(serde_json::Value::as_str);
        if access.is_some() || refresh.is_some() {
            let wrapped = serde_json::json!({
                "claudeAiOauth": {
                    "accessToken": access.unwrap_or(""),
                    "refreshToken": refresh.unwrap_or(""),
                    "expiresAt": 0,
                    "scopes": ["user:profile"]
                }
            });
            return serde_json::to_string_pretty(&wrapped).ok();
        }
        return None;
    }
    let stripped = trimmed
        .strip_prefix("Bearer ")
        .or_else(|| trimmed.strip_prefix("bearer "))
        .unwrap_or(trimmed)
        .trim();
    if stripped.len() < 16 || stripped.chars().any(char::is_whitespace) {
        return None;
    }
    let wrapped = serde_json::json!({
        "claudeAiOauth": {
            "accessToken": "",
            "refreshToken": stripped,
            "expiresAt": 0,
            "scopes": ["user:profile"]
        }
    });
    serde_json::to_string_pretty(&wrapped).ok()
}

impl ClaudeProvider {
    fn create_managed_accounts(
        &self,
        storage: &Storage,
        app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        label: Option<&str>,
        raw_credential: Option<&str>,
    ) -> Result<Vec<crate::providers::AddedAccountRuntime>, String> {
        let custom_name = label
            .map(|value| value.trim().chars().take(48).collect::<String>())
            .filter(|value| !value.is_empty());
        let mut records = storage
            .load_provider_account_records(MANAGED_FAMILY)
            .map_err(|_| "Account metadata could not be saved.".to_owned())?;
        let mut occupied_ids = existing_ids.clone();
        let trimmed_input = raw_credential.map(str::trim).filter(|s| !s.is_empty());

        if let Some(input) = trimmed_input {
            if let Some(config_dir) = cage::resolve_cage_config_dir(Path::new(input)) {
                let mut combined_dirs = collect_known_cage_dirs(storage);
                let target_dir_key = cage::normalized_cage_dir_key(&config_dir);
                if !combined_dirs
                    .iter()
                    .any(|(d, _, _)| cage::normalized_cage_dir_key(d) == target_dir_key)
                {
                    combined_dirs.push((config_dir.clone(), false, true));
                }
                let all_targets = cage::targets_from_dirs_detailed(&combined_dirs);
                let current_id = self.current_account_identity();
                let new_targets = all_targets
                    .into_iter()
                    .filter(|t| {
                        cage::normalized_cage_dir_key(&t.config_dir) == target_dir_key
                            && current_id.as_deref() != Some(t.identity.as_str())
                            && !records
                                .iter()
                                .any(|(k, pid, _)| k == &t.identity && occupied_ids.contains(pid))
                    })
                    .collect::<Vec<_>>();
                if new_targets.is_empty() {
                    return Err("That Cage profile is already added.".to_owned());
                }

                let client = ClaudeClient::new().map_err(|e| e.to_string())?;
                let mut added_runtimes = Vec::with_capacity(new_targets.len());
                for (idx, target) in new_targets.into_iter().enumerate() {
                    let provider_id = crate::providers::allocate_family_account_id(
                        "claude",
                        &records,
                        &occupied_ids,
                        &target.identity,
                    );
                    occupied_ids.insert(provider_id.clone());
                    let item_custom_name = if idx == 0 { custom_name.clone() } else { None };
                    let payload = if target.is_primary_in_profile {
                        serde_json::json!({
                            "kind": "cage",
                            "configDir": config_dir.to_string_lossy(),
                            "customName": item_custom_name,
                        })
                    } else {
                        serde_json::json!({
                            "kind": "cage_member",
                            "configDir": config_dir.to_string_lossy(),
                            "accountId": target.account_id,
                        })
                    };
                    let payload_str = payload.to_string();
                    storage
                        .save_provider_account_record(
                            MANAGED_FAMILY,
                            &target.identity,
                            &provider_id,
                            &payload_str,
                        )
                        .map_err(|_| "Account metadata could not be saved.".to_owned())?;
                    records.push((target.identity.clone(), provider_id.clone(), payload_str));
                    let effective_name = item_custom_name.or_else(|| Some(target.label.clone()));
                    let runtime = Self::new_scoped(
                        ClaudeRuntimeConfig {
                            definition: definition_for(&provider_id, "Claude", false),
                            credential_scope: ClaudeCredentialScope::Standard,
                            account_label: Some(target.label.clone()),
                            active_account: target.is_active_profile,
                            account_identity: Some(target.identity.clone()),
                            cage_target: Some(target),
                            removable_dir: None,
                            removable_record: true,
                            primary_cleared: false,
                            log_roots: Vec::new(),
                            include_standard_logs: false,
                            include_pi: false,
                        },
                        self.storage.clone(),
                        self.pricing.clone(),
                        client.clone(),
                    );
                    added_runtimes.push(crate::providers::AddedAccountRuntime {
                        provider_id,
                        custom_name: effective_name,
                        runtime: Arc::new(runtime),
                        pending_record: None,
                    });
                }
                return Ok(added_runtimes);
            }

            if looks_like_filesystem_path(input) {
                return Err("That folder does not contain a valid Claude Cage profile.".to_owned());
            }

            let cred_json = normalize_claude_credential_json(input).ok_or_else(|| {
                "The pasted credential is invalid. Paste a Cage profile folder path or Claude .credentials.json.".to_owned()
            })?;
            let identity = crate::hashing::sha256_hex(cred_json.as_bytes());
            if records
                .iter()
                .any(|(k, _, _)| k != crate::storage::PRIMARY_CLEARED_IDENTITY && k == &identity)
            {
                return Err("That account is already added.".to_owned());
            }
            let _ = storage.delete_provider_account_identity(IGNORED_FAMILY, &identity);
            let provider_id = crate::providers::allocate_family_account_id(
                "claude",
                &records,
                &occupied_ids,
                &identity,
            );
            let auth_dir = saved_cli_dir(app_data_dir, &provider_id);
            fs::create_dir_all(&auth_dir)
                .map_err(|_| "Account credentials could not be saved.".to_owned())?;
            fs::write(auth_dir.join(".credentials.json"), cred_json.as_bytes())
                .map_err(|_| "Account credentials could not be saved.".to_owned())?;
            if let Err(err) = write_saved_cli_identity_marker(&auth_dir, &identity) {
                let _ = fs::remove_dir_all(&auth_dir);
                return Err(err);
            }
            let payload = serde_json::json!({
                "kind": "saved_cli",
                "customName": custom_name,
            });
            if storage
                .save_provider_account_record(
                    MANAGED_FAMILY,
                    &identity,
                    &provider_id,
                    &payload.to_string(),
                )
                .is_err()
            {
                let _ = fs::remove_dir_all(&auth_dir);
                return Err("Account metadata could not be saved.".to_owned());
            }
            let client = ClaudeClient::new().map_err(|e| e.to_string())?;
            let runtime = Self::new_scoped(
                ClaudeRuntimeConfig {
                    definition: definition_for(&provider_id, "Claude", false),
                    credential_scope: ClaudeCredentialScope::ConfigDir {
                        path: auth_dir.clone(),
                        keychain_literal: auth_dir.to_string_lossy().into_owned(),
                    },
                    cage_target: None,
                    removable_dir: Some(auth_dir),
                    removable_record: true,
                    primary_cleared: false,
                    active_account: false,
                    account_label: custom_name.clone(),
                    account_identity: Some(identity),
                    log_roots: Vec::new(),
                    include_standard_logs: false,
                    include_pi: false,
                },
                self.storage.clone(),
                self.pricing.clone(),
                client,
            );
            return Ok(vec![crate::providers::AddedAccountRuntime {
                provider_id,
                custom_name,
                runtime: Arc::new(runtime),
                pending_record: None,
            }]);
        }

        let current_id = self.current_account_identity();
        let known_dirs = collect_known_cage_dirs(storage);
        for target in cage::targets_from_dirs_detailed(&known_dirs) {
            let candidate_id = format!("claude@{}", &target.identity[..8]);
            if current_id.as_deref() == Some(target.identity.as_str())
                || occupied_ids.contains(&candidate_id)
                || records
                    .iter()
                    .any(|(k, pid, _)| k == &target.identity && occupied_ids.contains(pid))
            {
                continue;
            }
            let provider_id = crate::providers::allocate_family_account_id(
                "claude",
                &records,
                &occupied_ids,
                &target.identity,
            );
            let payload = if target.is_primary_in_profile {
                serde_json::json!({
                    "kind": "cage",
                    "configDir": target.config_dir.to_string_lossy(),
                    "customName": custom_name,
                })
            } else {
                serde_json::json!({
                    "kind": "cage_member",
                    "configDir": target.config_dir.to_string_lossy(),
                    "accountId": target.account_id,
                })
            };
            storage
                .save_provider_account_record(
                    MANAGED_FAMILY,
                    &target.identity,
                    &provider_id,
                    &payload.to_string(),
                )
                .map_err(|_| "Account metadata could not be saved.".to_owned())?;
            let client = ClaudeClient::new().map_err(|e| e.to_string())?;
            let effective_name = custom_name.or_else(|| Some(target.label.clone()));
            let runtime = Self::new_scoped(
                ClaudeRuntimeConfig {
                    definition: definition_for(&provider_id, "Claude", false),
                    credential_scope: ClaudeCredentialScope::Standard,
                    account_label: Some(target.label.clone()),
                    active_account: target.is_active_profile,
                    account_identity: Some(target.identity.clone()),
                    cage_target: Some(target),
                    removable_dir: None,
                    removable_record: true,
                    primary_cleared: false,
                    log_roots: Vec::new(),
                    include_standard_logs: false,
                    include_pi: false,
                },
                self.storage.clone(),
                self.pricing.clone(),
                client,
            );
            return Ok(vec![crate::providers::AddedAccountRuntime {
                provider_id,
                custom_name: effective_name,
                runtime: Arc::new(runtime),
                pending_record: None,
            }]);
        }

        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from);
        if let Some(cred_path) = home
            .map(|h| h.join(".claude").join(".credentials.json"))
            .filter(|p| p.is_file())
        {
            let bytes = fs::read(&cred_path)
                .map_err(|_| "Claude CLI credentials could not be read.".to_owned())?;
            let standard_identity = accounts::identity_for_scope(&ClaudeCredentialScope::Standard);
            let identity = standard_identity
                .clone()
                .unwrap_or_else(|| crate::hashing::sha256_hex(&bytes));
            if records
                .iter()
                .any(|(k, _, _)| k != crate::storage::PRIMARY_CLEARED_IDENTITY && k == &identity)
            {
                return Err("That account is already added.".to_owned());
            }
            let _ = storage.delete_provider_account_identity(IGNORED_FAMILY, &identity);
            let provider_id = crate::providers::allocate_family_account_id(
                "claude",
                &records,
                &occupied_ids,
                &identity,
            );
            let auth_dir = saved_cli_dir(app_data_dir, &provider_id);
            fs::create_dir_all(&auth_dir)
                .map_err(|_| "Account credentials could not be saved.".to_owned())?;
            fs::write(auth_dir.join(".credentials.json"), &bytes)
                .map_err(|_| "Account credentials could not be saved.".to_owned())?;
            if let Err(err) = write_saved_cli_identity_marker(&auth_dir, &identity) {
                let _ = fs::remove_dir_all(&auth_dir);
                return Err(err);
            }
            let payload = serde_json::json!({
                "kind": "saved_cli",
                "customName": custom_name,
            });
            storage
                .save_provider_account_record(
                    MANAGED_FAMILY,
                    &identity,
                    &provider_id,
                    &payload.to_string(),
                )
                .map_err(|_| "Account metadata could not be saved.".to_owned())?;
            let client = ClaudeClient::new().map_err(|e| e.to_string())?;
            let runtime = Self::new_scoped(
                ClaudeRuntimeConfig {
                    definition: definition_for(&provider_id, "Claude", false),
                    credential_scope: ClaudeCredentialScope::ConfigDir {
                        path: auth_dir.clone(),
                        keychain_literal: auth_dir.to_string_lossy().into_owned(),
                    },
                    cage_target: None,
                    removable_dir: Some(auth_dir),
                    removable_record: true,
                    primary_cleared: false,
                    active_account: false,
                    account_label: custom_name.clone(),
                    account_identity: Some(identity),
                    log_roots: Vec::new(),
                    include_standard_logs: false,
                    include_pi: false,
                },
                self.storage.clone(),
                self.pricing.clone(),
                client,
            );
            return Ok(vec![crate::providers::AddedAccountRuntime {
                provider_id,
                custom_name,
                runtime: Arc::new(runtime),
                pending_record: None,
            }]);
        }

        Err(
            "No additional Claude or Cage account was found. Add another account in Cage first, or paste a Cage profile path / credential JSON."
                .to_owned(),
        )
    }
}

impl crate::providers::UsageProvider for ClaudeProvider {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn definition(&self) -> ProviderDefinition {
        let mut def = self.definition.clone();
        if self.current_cage_target().is_some() || self.cage_backed.load(Ordering::Relaxed) {
            apply_cage_isolation(&mut def);
        } else if self.provider_id() == "claude" {
            def = definition();
        }
        def
    }

    fn slot_epoch(&self) -> u64 {
        self.slot_epoch.load(Ordering::SeqCst)
    }

    fn invalidate_slot(&self) {
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn has_local_credentials(&self) -> bool {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return false;
        }
        if let Some(target) = self.current_cage_target() {
            return cage::has_cage_data(&target);
        }
        let scope = self.current_credential_scope();
        auth::has_local_credentials(&scope)
            || (matches!(scope, ClaudeCredentialScope::Standard)
                && self.provider_id() == "claude"
                && !cage::discover_cage_targets().is_empty())
    }

    fn cache_identity(&self) -> crate::providers::OwnedCacheIdentity {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return crate::providers::OwnedCacheIdentity::Unresolved;
        }
        self.current_account_identity()
            .map(crate::providers::OwnedCacheIdentity::Resolved)
            .unwrap_or(crate::providers::OwnedCacheIdentity::Unresolved)
    }

    fn supports_account_names(&self) -> bool {
        true
    }

    fn supports_multi_account_management(&self) -> bool {
        self.provider_id() == "claude"
    }

    fn supports_folder_account_import(&self) -> bool {
        self.provider_id() == "claude"
    }

    fn is_removable_account(&self) -> bool {
        self.slot
            .read()
            .ok()
            .is_some_and(|slot| slot.removable_record)
            && crate::providers::is_account_provider_id(self.provider_id())
    }

    fn has_removable_primary_account(&self, storage: &Storage, app_data_dir: &Path) -> bool {
        if self.provider_id() != "claude" || self.primary_cleared.load(Ordering::SeqCst) {
            return false;
        }
        self.current_account_identity().is_some()
            || saved_cli_dir(app_data_dir, "claude")
                .join(".credentials.json")
                .is_file()
            || storage
                .load_provider_account_records(MANAGED_FAMILY)
                .ok()
                .is_some_and(|records| {
                    records.iter().any(|(id, pid, _)| {
                        pid == "claude" && id != crate::storage::PRIMARY_CLEARED_IDENTITY
                    })
                })
    }

    fn account_identity(&self) -> Option<String> {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return None;
        }
        self.current_account_identity()
    }

    fn account_label(&self) -> Option<String> {
        self.cached_label.lock().ok().and_then(|g| g.clone())
    }

    fn account_email(&self) -> Option<String> {
        self.cached_email.lock().ok().and_then(|g| g.clone())
    }

    fn is_active_account(&self) -> bool {
        !self.primary_cleared.load(Ordering::SeqCst) && self.active_flag.load(Ordering::Relaxed)
    }

    fn add_account(
        &self,
        storage: &Storage,
        app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        label: Option<&str>,
        credential: Option<&str>,
    ) -> Result<crate::providers::AddedAccountRuntime, String> {
        self.add_accounts(storage, app_data_dir, existing_ids, label, credential)?
            .into_iter()
            .next()
            .ok_or_else(|| "Account metadata could not be saved.".to_owned())
    }

    fn add_accounts(
        &self,
        storage: &Storage,
        app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        label: Option<&str>,
        credential: Option<&str>,
    ) -> Result<Vec<crate::providers::AddedAccountRuntime>, String> {
        if self.provider_id() != "claude" {
            return Err("That provider does not support managing additional accounts.".to_owned());
        }
        self.create_managed_accounts(storage, app_data_dir, existing_ids, label, credential)
    }

    fn sync_dynamic_accounts(
        &self,
        storage: &Storage,
        _app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        existing_identities: &HashSet<String>,
    ) -> Vec<crate::providers::AddedAccountRuntime> {
        if self.provider_id() != "claude" || self.primary_cleared.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let Ok(client) = ClaudeClient::new() else {
            return Vec::new();
        };
        let all_cage_dirs = collect_known_cage_dirs(storage);
        let cage_targets = cage::targets_from_dirs_detailed(&all_cage_dirs);
        let mut records = storage
            .load_provider_account_records(MANAGED_FAMILY)
            .unwrap_or_default();
        let mut occupied_ids = existing_ids.clone();
        let mut occupied_identities = existing_identities.clone();

        let primary_claims_first = self.current_account_identity().is_none()
            && !auth::has_local_credentials(&ClaudeCredentialScope::Standard);
        let mut added = Vec::new();

        for (index, target) in cage_targets.into_iter().enumerate() {
            if index == 0 && primary_claims_first {
                occupied_identities.insert(target.identity);
                continue;
            }
            if occupied_identities.contains(&target.identity) {
                continue;
            }
            let provider_id = records
                .iter()
                .find(|(k, pid, _)| k == &target.identity && !occupied_ids.contains(pid))
                .map(|(_, pid, _)| pid.clone())
                .unwrap_or_else(|| {
                    crate::providers::allocate_family_account_id(
                        "claude",
                        &records,
                        &occupied_ids,
                        &target.identity,
                    )
                });
            let payload = serde_json::json!({
                "kind": "cage_member",
                "configDir": target.config_dir.to_string_lossy(),
                "accountId": target.account_id,
            })
            .to_string();
            records.push((
                target.identity.clone(),
                provider_id.clone(),
                payload.clone(),
            ));
            occupied_ids.insert(provider_id.clone());
            occupied_identities.insert(target.identity.clone());
            let is_official_dir = cage::discover_cage_config_dirs().iter().any(|(d, _)| {
                cage::normalized_cage_dir_key(d)
                    == cage::normalized_cage_dir_key(&target.config_dir)
            });
            let target_identity = target.identity.clone();
            let runtime = Self::new_scoped(
                ClaudeRuntimeConfig {
                    definition: definition_for(&provider_id, "Claude", false),
                    credential_scope: ClaudeCredentialScope::Standard,
                    account_label: Some(target.label.clone()),
                    active_account: target.is_active_profile,
                    account_identity: Some(target.identity.clone()),
                    cage_target: Some(target),
                    removable_dir: None,
                    removable_record: !is_official_dir,
                    primary_cleared: false,
                    log_roots: Vec::new(),
                    include_standard_logs: false,
                    include_pi: false,
                },
                self.storage.clone(),
                self.pricing.clone(),
                client.clone(),
            );
            added.push(crate::providers::AddedAccountRuntime {
                provider_id: provider_id.clone(),
                custom_name: None,
                runtime: Arc::new(runtime),
                pending_record: Some((
                    MANAGED_FAMILY.to_owned(),
                    target_identity,
                    provider_id,
                    payload,
                )),
            });
        }
        added
    }

    fn companion_account_ids_on_remove(&self, storage: &Storage) -> Vec<String> {
        let Some(target) = self.current_cage_target() else {
            return Vec::new();
        };
        if !target.is_primary_in_profile {
            return Vec::new();
        }
        let target_dir_key = cage::normalized_cage_dir_key(&target.config_dir);
        let is_official_dir = cage::discover_cage_config_dirs()
            .iter()
            .any(|(d, _)| cage::normalized_cage_dir_key(d) == target_dir_key);
        if is_official_dir {
            return Vec::new();
        }
        storage
            .load_provider_account_records(MANAGED_FAMILY)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(_, pid, payload_str)| {
                if pid == self.provider_id() {
                    return None;
                }
                let payload = serde_json::from_str::<serde_json::Value>(&payload_str).ok()?;
                let dir_str = payload
                    .get("configDir")
                    .and_then(serde_json::Value::as_str)?;
                let resolved = cage::resolve_cage_config_dir(Path::new(dir_str))
                    .unwrap_or_else(|| PathBuf::from(dir_str));
                (cage::normalized_cage_dir_key(&resolved) == target_dir_key).then_some(pid)
            })
            .collect()
    }

    fn promote_account_from(
        &self,
        source_provider_id: &str,
        source_identity: Option<&str>,
        source_label: Option<&str>,
        source_active: bool,
        storage: &Storage,
        app_data_dir: &Path,
    ) -> Result<(), String> {
        if self.provider_id() != "claude" {
            return Err("That account cannot be removed.".to_owned());
        }
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        let records = storage
            .load_provider_account_records(MANAGED_FAMILY)
            .map_err(|_| "Account metadata could not be removed.".to_owned())?;
        let Some((src_identity_check, _, src_payload_preview)) = records
            .iter()
            .find(|(_, pid, _)| pid == source_provider_id)
            .cloned()
        else {
            return Err("That account cannot be removed.".to_owned());
        };
        let src_payload = serde_json::from_str::<serde_json::Value>(&src_payload_preview)
            .unwrap_or_else(|_| serde_json::json!({}));
        let kind = src_payload
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();

        let (old_removable_dir, old_identity) = self
            .slot
            .read()
            .ok()
            .map(|slot| (slot.removable_dir.clone(), slot.account_identity.clone()))
            .unwrap_or((None, None));
        let old_was_managed = old_identity.as_ref().is_some_and(|old_id| {
            records
                .iter()
                .any(|(rec_id, _, _)| rec_id == old_id && rec_id != &src_identity_check)
        });

        if kind == "saved_cli" {
            let src_dir = saved_cli_dir(app_data_dir, source_provider_id);
            let dst_dir = saved_cli_dir(app_data_dir, "claude");
            if dst_dir.exists() && old_identity.as_deref() != Some(src_identity_check.as_str()) {
                archive_saved_cli_projects(app_data_dir, &dst_dir, old_identity.as_deref())?;
            }
            if let Some(old_dir) = old_removable_dir
                .as_ref()
                .filter(|d| *d != &dst_dir && *d != &src_dir)
            {
                archive_saved_cli_projects(app_data_dir, old_dir, old_identity.as_deref())?;
            }

            let backup_dir = saved_cli_dir(app_data_dir, "claude.__backup__");
            let _ = fs::remove_dir_all(&backup_dir);
            let had_existing_dst = dst_dir.join(".credentials.json").is_file();
            if had_existing_dst {
                copy_saved_cli_directory(&dst_dir, &backup_dir)?;
                let _ = fs::remove_dir_all(&dst_dir);
            } else if dst_dir.is_dir() {
                let _ = fs::remove_dir_all(&dst_dir);
            }
            if let Err(err) = copy_saved_cli_directory(&src_dir, &dst_dir) {
                let _ = fs::remove_dir_all(&dst_dir);
                if had_existing_dst {
                    let _ = copy_saved_cli_directory(&backup_dir, &dst_dir);
                    let _ = fs::remove_dir_all(&backup_dir);
                }
                return Err(err);
            }
            let (src_identity, _) = match storage.promote_provider_account_record(
                MANAGED_FAMILY,
                source_provider_id,
                "claude",
            ) {
                Ok(promoted) => promoted,
                Err(_) => {
                    let _ = fs::remove_dir_all(&dst_dir);
                    if had_existing_dst {
                        let _ = copy_saved_cli_directory(&backup_dir, &dst_dir);
                    }
                    let _ = fs::remove_dir_all(&backup_dir);
                    return Err("Account metadata could not be saved.".to_owned());
                }
            };
            let _ = fs::remove_dir_all(&backup_dir);
            if src_dir != dst_dir {
                let _ = fs::remove_dir_all(&src_dir);
            }
            if let Some(old_dir) = old_removable_dir.filter(|d| d != &dst_dir && d != &src_dir) {
                let _ = fs::remove_dir_all(old_dir);
            }
            if let Some(old_id) = &old_identity {
                if old_id != &src_identity {
                    let _ = storage.delete_provider_account_identity("claude", old_id);
                    if old_was_managed {
                        let _ = storage.delete_provider_account_identity(MANAGED_FAMILY, old_id);
                    } else {
                        let _ = storage.save_provider_account_record(
                            IGNORED_FAMILY,
                            old_id,
                            old_id,
                            "{}",
                        );
                    }
                }
            }
            if let Ok(mut slot) = self.slot.write() {
                slot.credential_scope = ClaudeCredentialScope::ConfigDir {
                    path: dst_dir.clone(),
                    keychain_literal: dst_dir.to_string_lossy().into_owned(),
                };
                slot.cage_target = None;
                slot.removable_dir = Some(dst_dir);
                slot.removable_record = true;
                slot.account_identity = Some(src_identity);
                slot.log_roots.clear();
                slot.include_standard_logs = true;
                slot.include_pi = true;
            }
            self.primary_cleared.store(false, Ordering::SeqCst);
            self.cage_backed.store(false, Ordering::Relaxed);
            self.active_flag.store(source_active, Ordering::Relaxed);
            if let Ok(mut label) = self.cached_label.lock() {
                *label = source_label.map(str::to_owned);
            }
            let promoted_scope = self.current_credential_scope();
            if let Ok(mut email) = self.cached_email.lock() {
                *email = accounts::email_for_scope(&promoted_scope);
            }
            self.slot_epoch.fetch_add(1, Ordering::SeqCst);
            return Ok(());
        }

        if let Some(old_dir) = &old_removable_dir {
            archive_saved_cli_projects(app_data_dir, old_dir, old_identity.as_deref())?;
        }
        let (src_identity, _) = storage
            .promote_provider_account_record(MANAGED_FAMILY, source_provider_id, "claude")
            .map_err(|_| "Account metadata could not be saved.".to_owned())?;
        if let Some(old_dir) = old_removable_dir {
            let _ = fs::remove_dir_all(old_dir);
        }
        if let Some(old_id) = &old_identity {
            if old_id != &src_identity {
                let _ = storage.delete_provider_account_identity("claude", old_id);
                if old_was_managed {
                    let _ = storage.delete_provider_account_identity(MANAGED_FAMILY, old_id);
                } else {
                    let _ =
                        storage.save_provider_account_record(IGNORED_FAMILY, old_id, old_id, "{}");
                }
            }
        }

        let all_cage_dirs = collect_known_cage_dirs(storage);
        let target = cage::targets_from_dirs_detailed(&all_cage_dirs)
            .into_iter()
            .find(|t| {
                t.identity == src_identity
                    || source_identity.is_some_and(|sid| sid == t.identity.as_str())
            });
        let resolved_label = source_label
            .map(str::to_owned)
            .or_else(|| target.as_ref().map(|t| t.label.clone()));
        let resolved_email = target.as_ref().and_then(|t| t.email.clone());
        let resolved_active = target
            .as_ref()
            .map_or(source_active, |t| t.is_active_profile);
        if let Ok(mut slot) = self.slot.write() {
            slot.credential_scope = ClaudeCredentialScope::Standard;
            slot.cage_target = target;
            slot.removable_dir = None;
            slot.removable_record = true;
            slot.account_identity = Some(src_identity);
            slot.log_roots.clear();
            slot.include_standard_logs = false;
            slot.include_pi = false;
        }
        self.primary_cleared.store(false, Ordering::SeqCst);
        self.cage_backed.store(true, Ordering::Relaxed);
        self.active_flag.store(resolved_active, Ordering::Relaxed);
        if let Ok(mut label) = self.cached_label.lock() {
            *label = resolved_label;
        }
        if let Ok(mut email) = self.cached_email.lock() {
            *email = resolved_email;
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn clear_primary_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        if self.provider_id() != "claude" {
            return Err("That account cannot be removed.".to_owned());
        }
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (old_removable_dir, old_identity) = self
            .slot
            .read()
            .ok()
            .map(|slot| (slot.removable_dir.clone(), slot.account_identity.clone()))
            .unwrap_or((None, None));
        if let Some(dir) = &old_removable_dir {
            archive_saved_cli_projects(app_data_dir, dir, old_identity.as_deref())?;
        }
        let managed_records = storage
            .load_provider_account_records(MANAGED_FAMILY)
            .unwrap_or_default();
        let old_was_managed = old_identity.as_ref().is_some_and(|old_id| {
            managed_records
                .iter()
                .any(|(rec_id, _, _)| rec_id == old_id)
        });
        let mut extra_deletes = Vec::new();
        if let Some(old_id) = old_identity.as_deref() {
            extra_deletes.push((MANAGED_FAMILY, old_id));
            extra_deletes.push(("claude", old_id));
        }
        storage
            .mark_primary_account_cleared(MANAGED_FAMILY, "claude", &extra_deletes)
            .map_err(|_| "Account metadata could not be removed.".to_owned())?;
        if let Some(old_id) = &old_identity {
            if !old_was_managed {
                let _ = storage.save_provider_account_record(IGNORED_FAMILY, old_id, old_id, "{}");
            }
        }
        if let Some(dir) = old_removable_dir {
            let _ = fs::remove_dir_all(dir);
        }
        if let Ok(mut slot) = self.slot.write() {
            slot.credential_scope = ClaudeCredentialScope::Standard;
            slot.cage_target = None;
            slot.removable_dir = None;
            slot.removable_record = false;
            slot.account_identity = None;
            slot.log_roots.clear();
            slot.include_standard_logs = true;
            slot.include_pi = true;
        }
        self.primary_cleared.store(true, Ordering::SeqCst);
        self.cage_backed.store(false, Ordering::Relaxed);
        self.active_flag.store(false, Ordering::Relaxed);
        if let Ok(mut label) = self.cached_label.lock() {
            *label = None;
        }
        if let Ok(mut email) = self.cached_email.lock() {
            *email = None;
        }
        if let Ok(mut last) = self.last_good.lock() {
            *last = None;
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn remove_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        if !self.is_removable_account() {
            return Err("That account cannot be removed.".to_owned());
        }
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        let (removable_dir, account_identity) = self
            .slot
            .read()
            .ok()
            .map(|slot| (slot.removable_dir.clone(), slot.account_identity.clone()))
            .unwrap_or((None, None));
        if let Some(dir) = &removable_dir {
            archive_saved_cli_projects(app_data_dir, dir, account_identity.as_deref())?;
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        if let Some(dir) = removable_dir {
            let _ = fs::remove_dir_all(dir);
        }
        let _ = storage.delete_provider_account_record(MANAGED_FAMILY, self.provider_id());
        let _ = storage.delete_snapshot(self.provider_id());
        Ok(())
    }

    fn refresh(&self) -> Result<ProviderSnapshot, crate::providers::ProviderError> {
        self.refresh_inner().map_err(claude_provider_error)
    }

    fn refresh_for_service(
        &self,
    ) -> Result<crate::providers::ProviderRefresh, crate::providers::ProviderError> {
        let start_epoch = self.slot_epoch.load(Ordering::SeqCst);
        let snapshot = self.refresh_inner().map_err(claude_provider_error)?;
        let cache_identity = {
            let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.ensure_epoch(start_epoch)
                .map_err(claude_provider_error)?;
            crate::providers::UsageProvider::cache_identity(self)
                .resolved_value()
                .map(str::to_owned)
        };
        Ok(crate::providers::ProviderRefresh {
            snapshot,
            cache_identity,
            account: None,
        })
    }
}

fn claude_provider_error(error: ClaudeError) -> crate::providers::ProviderError {
    use crate::models::ProviderErrorKind as Kind;

    let kind = match error {
        ClaudeError::NotLoggedIn
        | ClaudeError::DesktopAppOnly
        | ClaudeError::SessionExpired
        | ClaudeError::TokenExpired
        | ClaudeError::CredentialsChanged
        | ClaudeError::AccountChanged => Kind::Authentication,
        ClaudeError::InvalidOAuthUrl | ClaudeError::InvalidResponse => Kind::InvalidResponse,
        ClaudeError::AuthWrite => Kind::CredentialStorage,
        ClaudeError::RequestFailed(429) => Kind::RateLimited,
        ClaudeError::RequestFailed(_) | ClaudeError::ConnectionFailed => Kind::Network,
        ClaudeError::LocalUsage => Kind::LocalData,
        ClaudeError::AccountStore(_) => Kind::Internal,
    };
    crate::providers::ProviderError::from_display(kind, error)
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{Read, Write},
        net::TcpListener,
        sync::{mpsc, Arc},
        thread,
        time::Duration as StdDuration,
    };

    use chrono::{Duration, Utc};
    use tempfile::tempdir;

    use crate::{
        models::{ProviderNoticeTone, ProviderSnapshot, UsageHistory},
        pricing::PricingStore,
        storage::Storage,
    };

    use super::{
        accounts::{self, ClaudeAccount, ClaudeAccountDiscovery},
        auth::{ClaudeCredentialScope, ClaudeOAuthConfig},
        client::ClaudeClient,
        definition, definition_for, rate_limit_notice, runtime_configs, ClaudeError,
        ClaudeProvider, ClaudeRuntimeConfig,
    };

    fn credential_json(access: &str, refresh: &str, plan: &str) -> String {
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"{access}","refreshToken":"{refresh}","expiresAt":4102444800000,"subscriptionType":"{plan}","scopes":["user:profile"]}}}}"#
        )
    }

    fn write_http_response(stream: &mut impl Write, utilization: u8) {
        let body = format!(
            r#"{{"five_hour":{{"utilization":{utilization},"resets_at":"2099-01-01T00:00:00Z"}}}}"#
        );
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    }

    #[test]
    fn account_definition_has_isolated_provider_and_metric_ids() {
        let definition = definition_for("claude@1234abcd", "Claude — Work", false);

        assert_eq!(definition.id, "claude@1234abcd");
        assert_eq!(definition.display_name, "Claude — Work");
        assert!(!definition.fallback_enabled);
        assert!(definition
            .metrics
            .iter()
            .all(|metric| metric.id.starts_with("claude@1234abcd.")));
        assert!(definition
            .metrics
            .iter()
            .all(|metric| !metric.default_pinned));
    }

    #[test]
    fn bare_account_in_a_config_dir_replaces_the_empty_default_placeholder() {
        let configs = runtime_configs(ClaudeAccountDiscovery {
            default_account: None,
            accounts: vec![ClaudeAccount {
                id: "claude".into(),
                display_name: "Claude".into(),
                label: Some("Personal".into()),
                identity: "identity-a".into(),
                credential_scope: ClaudeCredentialScope::ConfigDir {
                    path: "account-a".into(),
                    keychain_literal: "account-a".into(),
                },
                log_roots: vec!["account-a".into()],
            }],
        });

        assert_eq!(configs.len(), 1);
        assert_eq!(configs[0].definition.id, "claude");
        assert!(matches!(
            &configs[0].credential_scope,
            ClaudeCredentialScope::ConfigDir { .. }
        ));
        assert!(!configs[0].include_standard_logs);
        assert!(!configs[0].include_pi);
    }

    #[test]
    fn swapped_accounts_keep_their_ids_while_sources_change() {
        let configs = runtime_configs(ClaudeAccountDiscovery {
            default_account: Some(ClaudeAccount {
                id: "claude@1234abcd".into(),
                display_name: "Claude — Work".into(),
                label: Some("Work".into()),
                identity: "identity-b".into(),
                credential_scope: ClaudeCredentialScope::Standard,
                log_roots: Vec::new(),
            }),
            accounts: vec![ClaudeAccount {
                id: "claude".into(),
                display_name: "Claude".into(),
                label: Some("Personal".into()),
                identity: "identity-a".into(),
                credential_scope: ClaudeCredentialScope::ConfigDir {
                    path: "account-a".into(),
                    keychain_literal: "account-a".into(),
                },
                log_roots: vec!["account-a".into()],
            }],
        });

        assert_eq!(
            configs
                .iter()
                .map(|config| config.definition.id.as_str())
                .collect::<Vec<_>>(),
            ["claude@1234abcd", "claude"]
        );
        assert!(matches!(
            &configs[0].credential_scope,
            ClaudeCredentialScope::Standard
        ));
        assert!(matches!(
            &configs[1].credential_scope,
            ClaudeCredentialScope::ConfigDir { .. }
        ));
    }

    #[test]
    fn rate_limit_notice_distinguishes_empty_and_stale_live_usage() {
        let empty = rate_limit_notice(301, false);
        assert_eq!(empty.title, "Live usage paused");
        assert_eq!(empty.message, "Retrying in about 6 minutes");
        assert_eq!(empty.tone, ProviderNoticeTone::Warning);

        let stale = rate_limit_notice(60, true);
        assert_eq!(
            stale.message,
            "Showing the last successful limits · Retrying in about 1 minute"
        );
    }

    #[test]
    fn account_change_clears_live_usage_and_rate_limit_cache() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let provider = ClaudeProvider::new(storage, pricing).unwrap();
        let snapshot = ProviderSnapshot {
            provider_id: "claude".into(),
            plan: None,
            quotas: Vec::new(),
            value_metrics: Vec::new(),
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage: UsageHistory::default(),
            warnings: Vec::new(),
            refreshed_at: Utc::now(),
        };

        provider.activate_live_usage_cache([1; 32]);
        *provider.last_good.lock().unwrap() = Some(snapshot);
        *provider.rate_limited_until.lock().unwrap() = Some(Utc::now() + Duration::minutes(5));
        provider.activate_live_usage_cache([1; 32]);
        assert!(provider.last_good.lock().unwrap().is_some());
        assert!(provider.rate_limited_until.lock().unwrap().is_some());

        provider.activate_live_usage_cache([2; 32]);
        assert!(provider.last_good.lock().unwrap().is_none());
        assert!(provider.rate_limited_until.lock().unwrap().is_none());
    }

    #[test]
    fn login_changed_during_usage_request_is_not_published_under_the_old_card() {
        let directory = tempdir().unwrap();
        let account_root = directory.path().join("account");
        fs::create_dir_all(&account_root).unwrap();
        let credential_path = account_root.join(".credentials.json");
        let identity_path = account_root.join(".claude.json");
        fs::write(
            &credential_path,
            credential_json("account-a", "refresh-a", "pro"),
        )
        .unwrap();
        fs::write(
            &identity_path,
            r#"{"oauthAccount":{"accountUuid":"account-a"}}"#,
        )
        .unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (first_request_tx, first_request_rx) = mpsc::sync_channel(0);
        let (first_response_tx, first_response_rx) = mpsc::sync_channel(0);
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut bytes = [0_u8; 4096];
            let length = stream.read(&mut bytes).unwrap();
            let request = String::from_utf8_lossy(&bytes[..length]);
            let authorization = request
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("authorization:"))
                .and_then(|line| line.split_once(':'))
                .map(|(_, value)| value.trim().to_owned())
                .unwrap();
            first_request_tx.send(()).unwrap();
            first_response_rx.recv().unwrap();
            write_http_response(&mut stream, 25);
            authorization
        });

        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let credential_scope = ClaudeCredentialScope::ConfigDir {
            path: account_root.clone(),
            keychain_literal: account_root.to_string_lossy().into_owned(),
        };
        let provider = Arc::new(ClaudeProvider::new_scoped(
            ClaudeRuntimeConfig {
                definition: definition(),
                account_identity: accounts::identity_for_scope(&credential_scope),
                credential_scope,
                cage_target: None,
                removable_dir: None,
                removable_record: false,
                primary_cleared: false,
                active_account: false,
                account_label: None,
                log_roots: vec![account_root],
                include_standard_logs: false,
                include_pi: false,
            },
            storage,
            pricing,
            ClaudeClient::new().unwrap(),
        ));
        let config = ClaudeOAuthConfig {
            usage_url: format!("{base}/usage"),
            refresh_url: format!("{base}/token"),
            client_id: "test-client".into(),
        };
        let refresh = thread::spawn(move || provider.refresh_inner_with_config(&config));

        first_request_rx
            .recv_timeout(StdDuration::from_secs(2))
            .unwrap();
        fs::write(
            &credential_path,
            credential_json("account-b", "refresh-b", "max"),
        )
        .unwrap();
        fs::write(
            &identity_path,
            r#"{"oauthAccount":{"accountUuid":"account-b"}}"#,
        )
        .unwrap();
        first_response_tx.send(()).unwrap();

        let error = refresh.join().unwrap().unwrap_err();
        let authorization = server.join().unwrap();
        assert!(matches!(error, ClaudeError::AccountChanged));
        assert_eq!(authorization, "Bearer account-a");
    }

    #[test]
    fn cage_backed_runtime_strips_host_browser_links_for_isolation() {
        use crate::providers::UsageProvider;

        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let target = super::cage::CageAccountTarget {
            config_dir: directory.path().join("US04").join("Config"),
            account_id: Some("acct-1".into()),
            guest_id: "acct-1".into(),
            identity: "cage-identity-1".into(),
            analytics_identity: "cage-analytics-identity-1".into(),
            label: "US04 · acct".into(),
            email: Some("acct@example.com".into()),
            is_primary_in_profile: true,
            is_active_profile: true,
        };
        let provider = ClaudeProvider::new_scoped(
            ClaudeRuntimeConfig {
                definition: definition(),
                credential_scope: ClaudeCredentialScope::Standard,
                cage_target: Some(target),
                removable_dir: None,
                removable_record: false,
                primary_cleared: false,
                active_account: true,
                account_label: Some("US04 · acct".into()),
                account_identity: Some("cage-identity-1".into()),
                log_roots: Vec::new(),
                include_standard_logs: false,
                include_pi: false,
            },
            storage,
            pricing,
            ClaudeClient::new().unwrap(),
        );
        let def = provider.definition();
        assert!(def.links.is_empty());
        assert_eq!(
            def.local_usage_source_note.as_deref(),
            Some(super::cage::CAGE_USAGE_SOURCE_NOTE)
        );
    }

    #[test]
    fn saved_cli_account_preserves_marker_across_token_rotation_and_promotion() {
        use crate::providers::UsageProvider;
        use std::collections::HashSet;

        let directory = tempdir().unwrap();
        let app_data_dir = directory.path().join("app-data");
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());

        let primary = ClaudeProvider::new_scoped(
            ClaudeRuntimeConfig {
                definition: definition(),
                credential_scope: ClaudeCredentialScope::Standard,
                cage_target: None,
                removable_dir: None,
                removable_record: false,
                primary_cleared: false,
                active_account: false,
                account_label: None,
                account_identity: Some("legacy-primary-id".into()),
                log_roots: Vec::new(),
                include_standard_logs: true,
                include_pi: true,
            },
            storage.clone(),
            pricing.clone(),
            ClaudeClient::new().unwrap(),
        );

        let initial_cred = credential_json("access-v1", "refresh-v1", "pro");
        let mut added_list = primary
            .add_accounts(
                &storage,
                &app_data_dir,
                &HashSet::from(["claude".to_owned()]),
                Some("Personal"),
                Some(&initial_cred),
            )
            .unwrap();
        assert_eq!(added_list.len(), 1);
        let added = added_list.pop().unwrap();
        let saved_dir = super::saved_cli_dir(&app_data_dir, &added.provider_id);
        assert!(saved_dir.join(".openquota-account.json").is_file());

        // Rotate OAuth tokens inside saved_cli without any .claude.json present:
        // marker file keeps identity stable so ensure_account_identity_current succeeds.
        fs::write(
            saved_dir.join(".credentials.json"),
            credential_json("access-v2-rotated", "refresh-v2-rotated", "pro"),
        )
        .unwrap();
        let added_scope = ClaudeCredentialScope::ConfigDir {
            path: saved_dir.clone(),
            keychain_literal: saved_dir.to_string_lossy().into_owned(),
        };
        let expected_identity = added.runtime.account_identity().unwrap();
        assert_eq!(
            accounts::identity_for_scope(&added_scope).as_deref(),
            Some(expected_identity.as_str())
        );

        let epoch_before = primary.slot_epoch();
        primary
            .promote_account_from(
                &added.provider_id,
                Some(&expected_identity),
                Some("Personal"),
                false,
                &storage,
                &app_data_dir,
            )
            .unwrap();
        assert!(primary.slot_epoch() > epoch_before);
        assert_eq!(
            primary.account_identity().as_deref(),
            Some(expected_identity.as_str())
        );
        assert!(!saved_dir.exists());
        assert!(super::saved_cli_dir(&app_data_dir, "claude")
            .join(".openquota-account.json")
            .is_file());
        let slot_guard = primary.slot.read().unwrap();
        assert!(slot_guard.include_standard_logs);
        assert!(slot_guard.include_pi);
        drop(slot_guard);

        let recovered = super::runtimes(storage.clone(), pricing.clone(), &app_data_dir).unwrap();
        let recovered_primary = recovered
            .iter()
            .find(|p| p.definition().id == "claude")
            .unwrap();
        assert_eq!(
            recovered_primary.account_identity().as_deref(),
            Some(expected_identity.as_str())
        );
        assert!(recovered_primary.has_local_credentials());

        primary
            .clear_primary_account(&storage, &app_data_dir)
            .unwrap();
        assert!(!primary.has_local_credentials());
        assert_eq!(primary.account_identity(), None);

        let after_clear = super::runtimes(storage, pricing, &app_data_dir).unwrap();
        let cleared_primary = after_clear
            .iter()
            .find(|p| p.definition().id == "claude")
            .unwrap();
        assert!(!cleared_primary.has_local_credentials());
        assert_eq!(cleared_primary.account_identity(), None);
    }
}
