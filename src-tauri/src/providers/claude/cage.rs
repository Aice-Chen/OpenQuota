use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use chrono::{DateTime, Days, Local, NaiveDate, Utc};
use serde::Deserialize;

use crate::{
    child_process::background_command,
    hashing::sha256_hex,
    models::{
        MetricValue, MetricValueKind, ProviderNotice, ProviderNoticeTone, ProviderSnapshot,
        QuotaFormat, QuotaWindow, UsageHistory, ValueMetric,
    },
    pricing::{ModelPricing, TokenBreakdown},
    providers::daily_usage::DailyUsageAccumulator,
};

pub const CAGE_USAGE_SOURCE_NOTE: &str = "From your Claude Cage usage history (estimated)";
const FIVE_HOURS_SECONDS: u64 = 5 * 60 * 60;
const SEVEN_DAYS_SECONDS: u64 = 7 * 24 * 60 * 60;
const CAGE_USAGE_REFRESH_INTERVAL_SECS: i64 = 20;
const CAGE_PANEL_POLL_TIMEOUT: Duration = Duration::from_secs(15);
const CAGE_PANEL_POLL_STEP: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CageAccountTarget {
    pub config_dir: PathBuf,
    pub account_id: Option<String>,
    pub guest_id: String,
    pub identity: String,
    pub analytics_identity: String,
    pub label: String,
    pub email: Option<String>,
    pub is_primary_in_profile: bool,
    pub is_active_profile: bool,
}

#[derive(Debug, Default, Deserialize)]
struct CageAccountListFile {
    #[serde(default)]
    desktop_labels: BTreeMap<String, String>,
    #[serde(default)]
    accounts: Vec<CageAccountEntry>,
}

#[derive(Debug, Default, Deserialize)]
struct CageProfileAccountFile {
    #[serde(default)]
    username: String,
}

#[derive(Debug, Clone, Deserialize)]
struct CageAccountEntry {
    #[serde(default)]
    number: u32,
    #[serde(default)]
    id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    profile_id: String,
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    status: String,
    #[serde(default)]
    email: String,
    #[serde(default)]
    plan: String,
    #[serde(default)]
    quota: Option<CageQuota>,
    #[serde(default)]
    extra_usage: Option<CageExtraUsage>,
    #[serde(default)]
    rate_limit_resets: Option<serde_json::Value>,
    #[serde(default)]
    usage_status: String,
    #[serde(default)]
    usage_checked_at: i64,
}

impl CageAccountEntry {
    fn guest_id(&self) -> &str {
        if self.source == "default" {
            "default"
        } else if !self.profile_id.is_empty() {
            self.profile_id.as_str()
        } else {
            self.id.as_str()
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
struct CageQuota {
    #[serde(default)]
    five_hour: Option<CageQuotaWindow>,
    #[serde(default)]
    seven_day: Option<CageQuotaWindow>,
    #[serde(default)]
    extra_usage: Option<CageExtraUsage>,
    #[serde(default)]
    rate_limit_resets: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
struct CageExtraUsage {
    #[serde(default)]
    is_enabled: Option<bool>,
    #[serde(default)]
    used_credits: Option<f64>,
    #[serde(default)]
    used_dollars: Option<f64>,
    #[serde(default)]
    monthly_limit: Option<f64>,
    #[serde(default)]
    monthly_limit_dollars: Option<f64>,
}

#[derive(Debug, Clone, Deserialize)]
struct CageQuotaWindow {
    used_percentage: f64,
    #[serde(default)]
    resets_at: i64,
}

#[derive(Debug, Default, Deserialize)]
struct CageTokenUsageFile {
    #[serde(default = "default_true")]
    enabled: bool,
    #[serde(default)]
    snapshot: CageTokenUsageSnapshot,
}

#[derive(Debug, Default, Deserialize)]
struct CageTokenUsageSnapshot {
    #[serde(default)]
    days: Vec<CageTokenUsageDay>,
}

#[derive(Debug, Clone, Deserialize)]
struct CageTokenUsageDay {
    #[serde(default)]
    date: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
}

fn default_true() -> bool {
    true
}

pub fn active_cage_config_dir() -> Option<PathBuf> {
    let raw = cage_config_env()?;
    resolve_cage_config_dir(Path::new(&raw))
}

pub fn resolve_cage_config_dir(input: &Path) -> Option<PathBuf> {
    if input.is_file() {
        return input.parent().map(Path::to_path_buf);
    }
    if input.is_dir() {
        let nested = input.join("Config");
        if is_cage_config_dir(&nested) {
            return Some(nested);
        }
        if is_cage_config_dir(input) {
            return Some(input.to_path_buf());
        }
    }
    None
}

pub(super) fn is_cage_config_dir(dir: &Path) -> bool {
    dir.is_dir()
        && (dir.join("config.json").is_file()
            || dir.join("claude-accounts.json").is_file()
            || dir.join("token-usage.json").is_file()
            || dir.join("account.json").is_file())
}

fn cage_config_env() -> Option<String> {
    if let Some(val) = env::var_os("CLAUDE_CAGE_CONFIG") {
        let text = val.to_string_lossy().trim().to_owned();
        if !text.is_empty() {
            return Some(text);
        }
    }
    if let Some(val) = crate::provider_environment::value("CLAUDE_CAGE_CONFIG") {
        let text = val.trim().to_owned();
        if !text.is_empty() {
            return Some(text);
        }
    }
    #[cfg(target_os = "windows")]
    {
        read_windows_user_env("CLAUDE_CAGE_CONFIG")
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

#[cfg(target_os = "windows")]
fn read_windows_user_env(name: &str) -> Option<String> {
    let mut cmd = background_command("reg");
    cmd.args(["query", "HKCU\\Environment", "/v", name]);
    let output = crate::child_process::output_with_timeout(&mut cmd, Duration::from_millis(400))
        .ok()
        .filter(|out| out.status.success())?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed
            .to_ascii_lowercase()
            .starts_with(&name.to_ascii_lowercase())
        {
            continue;
        }
        let rest = trimmed[name.len()..].trim_start();
        if let Some((_, value)) = rest
            .split_once("REG_SZ")
            .or_else(|| rest.split_once("REG_EXPAND_SZ"))
        {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

pub fn discover_cage_config_dirs() -> Vec<(PathBuf, bool)> {
    let active = active_cage_config_dir();
    let home = env::var_os("USERPROFILE")
        .or_else(|| env::var_os("HOME"))
        .map(PathBuf::from);
    discover_cage_config_dirs_with(active.as_deref(), home.as_deref())
}

pub fn discover_cage_config_dirs_with(
    active_config: Option<&Path>,
    home: Option<&Path>,
) -> Vec<(PathBuf, bool)> {
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    fn push(
        seen: &mut HashSet<String>,
        result: &mut Vec<(PathBuf, bool)>,
        dir: PathBuf,
        is_active: bool,
    ) {
        if seen.insert(normalized_path_key(&dir)) {
            result.push((dir, is_active));
        }
    }

    if let Some(active_dir) = active_config.and_then(resolve_cage_config_dir) {
        push(&mut seen, &mut result, active_dir, true);
    }

    if let Some(home) = home {
        if let Some(default_dir) = resolve_cage_config_dir(&home.join(".claude-cage")) {
            let is_active = result.is_empty();
            push(&mut seen, &mut result, default_dir, is_active);
        }
    }

    result
}

pub fn discover_cage_targets() -> Vec<CageAccountTarget> {
    let dirs = discover_cage_config_dirs();
    targets_from_dirs(&dirs, false)
}

pub fn targets_from_dirs(dirs: &[(PathBuf, bool)], include_empty: bool) -> Vec<CageAccountTarget> {
    let detailed = dirs
        .iter()
        .map(|(dir, active)| (dir.clone(), *active, include_empty))
        .collect::<Vec<_>>();
    targets_from_dirs_detailed(&detailed)
}

fn ordered_accounts(accounts: &[CageAccountEntry]) -> Vec<&CageAccountEntry> {
    let mut indexed = accounts.iter().enumerate().collect::<Vec<_>>();
    indexed.sort_by_key(|(idx, account)| {
        let number_rank = if account.number > 0 {
            account.number
        } else {
            u32::MAX
        };
        (number_rank, *idx)
    });
    indexed.into_iter().map(|(_, account)| account).collect()
}

fn active_account_id_in_ordered<'a>(ordered: &[&'a CageAccountEntry]) -> Option<&'a str> {
    ordered
        .iter()
        .copied()
        .find(|a| a.enabled && a.status == "ready")
        .or_else(|| ordered.iter().copied().find(|a| a.enabled))
        .or_else(|| ordered.first().copied())
        .map(|a| a.id.as_str())
}

pub fn targets_from_dirs_detailed(dirs: &[(PathBuf, bool, bool)]) -> Vec<CageAccountTarget> {
    let any_running = dirs.iter().any(|(dir, _, _)| is_cage_profile_running(dir));
    let multi_profile = dirs.len() > 1;
    let mut targets = Vec::new();

    for (config_dir, is_default_active, include_empty) in dirs {
        let profile_active = if any_running {
            is_cage_profile_running(config_dir)
        } else {
            *is_default_active
        };
        let accounts_file = load_accounts_file(config_dir);
        let usage_file = load_usage_file(config_dir);
        let env_name = profile_env_name(config_dir, &accounts_file.desktop_labels);
        let ordered = ordered_accounts(&accounts_file.accounts);

        if !ordered.is_empty() {
            let active_id = active_account_id_in_ordered(&ordered);
            for (index, account) in ordered.into_iter().enumerate() {
                let acct_short = short_account_name(account);
                let label = if multi_profile {
                    format!("{env_name} · {acct_short}")
                } else {
                    acct_short
                };
                let identity = if index == 0 {
                    cage_target_identity(config_dir, None)
                } else {
                    cage_target_identity(config_dir, Some(&account.id))
                };
                let analytics_identity =
                    cage_analytics_identity(config_dir, member_analytics_discriminator(account));
                let is_active = profile_active && Some(account.id.as_str()) == active_id;
                let email = {
                    let trimmed = account.email.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                };
                targets.push(CageAccountTarget {
                    config_dir: config_dir.clone(),
                    account_id: Some(account.id.clone()),
                    guest_id: account.guest_id().to_owned(),
                    identity,
                    analytics_identity,
                    label,
                    email,
                    is_primary_in_profile: index == 0,
                    is_active_profile: is_active,
                });
            }
        } else if *include_empty || !usage_file.snapshot.days.is_empty() {
            let identity = cage_target_identity(config_dir, None);
            let username_disc = fs::read(config_dir.join("account.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<CageProfileAccountFile>(&bytes).ok())
                .map(|f| f.username.trim().to_owned())
                .filter(|s| !s.is_empty());
            let analytics_identity =
                cage_analytics_identity(config_dir, username_disc.as_deref().unwrap_or("default"));
            targets.push(CageAccountTarget {
                config_dir: config_dir.clone(),
                account_id: None,
                guest_id: "default".to_owned(),
                identity,
                analytics_identity,
                label: env_name,
                email: username_disc.filter(|u| u.contains('@')),
                is_primary_in_profile: true,
                is_active_profile: profile_active,
            });
        }
    }

    targets
}

fn control_pid(config_dir: &Path) -> u32 {
    let Ok(bytes) = fs::read(config_dir.join("control.json")) else {
        return 0;
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return 0;
    };
    value
        .get("pid")
        .and_then(serde_json::Value::as_u64)
        .or_else(|| {
            value
                .pointer("/controller/pid")
                .and_then(serde_json::Value::as_u64)
        })
        .and_then(|raw| u32::try_from(raw).ok())
        .unwrap_or(0)
}

pub fn is_cage_profile_running(config_dir: &Path) -> bool {
    is_pid_alive(control_pid(config_dir))
}

#[cfg(target_os = "windows")]
fn is_pid_alive(pid: u32) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    if pid == 0 {
        return false;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return false;
        }
        let mut exit_code: u32 = 0;
        let ok = GetExitCodeProcess(handle, &mut exit_code);
        CloseHandle(handle);
        ok != 0 && exit_code == 259
    }
}

#[cfg(target_os = "linux")]
fn is_pid_alive(pid: u32) -> bool {
    pid > 0 && Path::new(&format!("/proc/{pid}")).exists()
}

#[cfg(all(not(target_os = "windows"), not(target_os = "linux")))]
fn is_pid_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    let mut cmd = background_command("ps");
    cmd.args(["-p", &pid.to_string()]);
    crate::child_process::output_with_timeout(&mut cmd, Duration::from_millis(250))
        .ok()
        .is_some_and(|out| out.status.success())
}

fn is_target_active_in_dirs(
    target: &CageAccountTarget,
    ordered: &[&CageAccountEntry],
    known_dirs: &[PathBuf],
) -> bool {
    let any_running = known_dirs.iter().any(|dir| is_cage_profile_running(dir));
    let profile_active = if any_running {
        is_cage_profile_running(&target.config_dir)
    } else if let Some(active_dir) = active_cage_config_dir() {
        normalized_path_key(&active_dir) == normalized_path_key(&target.config_dir)
    } else {
        target.is_active_profile
    };
    if !profile_active {
        return false;
    }
    if ordered.is_empty() {
        return target.is_primary_in_profile;
    }
    let active_id = active_account_id_in_ordered(ordered);
    match target.account_id.as_deref() {
        Some(id) if ordered.iter().any(|a| a.id == id) => Some(id) == active_id,
        _ if target.is_primary_in_profile => ordered.first().map(|a| a.id.as_str()) == active_id,
        _ => false,
    }
}

pub fn has_cage_data(target: &CageAccountTarget) -> bool {
    is_cage_config_dir(&target.config_dir)
}

#[cfg(test)]
pub fn refresh_cage_target(
    provider_id: &str,
    target: &CageAccountTarget,
    pricing: &ModelPricing,
    now: DateTime<Utc>,
) -> Result<ProviderSnapshot, String> {
    refresh_cage_target_in_context(
        provider_id,
        target,
        std::slice::from_ref(&target.config_dir),
        pricing,
        now,
    )
    .map(|(snapshot, _, _, _)| snapshot)
}

pub fn refresh_cage_target_in_context(
    provider_id: &str,
    target: &CageAccountTarget,
    known_dirs: &[PathBuf],
    pricing: &ModelPricing,
    now: DateTime<Utc>,
) -> Result<(ProviderSnapshot, String, Option<String>, bool), String> {
    if !is_cage_config_dir(&target.config_dir) {
        return Err("Cage configuration directory could not be found.".to_owned());
    }

    maybe_trigger_live_cage_refresh(&target.config_dir, now);

    let accounts_file = load_accounts_file(&target.config_dir);
    let usage_file = load_usage_file(&target.config_dir);
    let ordered = ordered_accounts(&accounts_file.accounts);

    let matched_account = if target.is_primary_in_profile {
        target
            .account_id
            .as_deref()
            .and_then(|id| ordered.iter().copied().find(|account| account.id == id))
            .or_else(|| ordered.first().copied())
    } else {
        target
            .account_id
            .as_deref()
            .and_then(|id| ordered.iter().copied().find(|account| account.id == id))
    };

    let env_name = profile_env_name(&target.config_dir, &accounts_file.desktop_labels);
    let multi_profile = known_dirs.len() > 1;
    let dynamic_label = match matched_account {
        Some(account) => {
            let acct_short = short_account_name(account);
            if multi_profile {
                format!("{env_name} · {acct_short}")
            } else {
                acct_short
            }
        }
        None => env_name,
    };
    let dynamic_email = matched_account
        .map(|account| account.email.trim())
        .filter(|email| !email.is_empty())
        .map(str::to_owned);
    let is_active = is_target_active_in_dirs(target, &ordered, known_dirs);

    let plan = matched_account.and_then(|account| normalize_plan(&account.plan));
    let quotas = matched_account
        .and_then(|account| account.quota.as_ref())
        .map(|quota| map_cage_quotas(quota, now))
        .unwrap_or_default();
    let mut value_metrics = Vec::new();
    if let Some(account) = matched_account {
        if let Some(extra) = account
            .extra_usage
            .as_ref()
            .or_else(|| account.quota.as_ref().and_then(|q| q.extra_usage.as_ref()))
        {
            map_cage_extra_usage(extra, &mut value_metrics);
        }
        if let Some(resets) = account
            .rate_limit_resets
            .as_ref()
            .or_else(|| {
                account
                    .quota
                    .as_ref()
                    .and_then(|q| q.rate_limit_resets.as_ref())
            })
            .and_then(super::mapper::parse_rate_limit_resets)
        {
            value_metrics.push(resets);
        }
    }

    let mut notices = Vec::new();
    if quotas.is_empty() {
        if let Some(account) = matched_account {
            if account.status == "signed_out"
                || account.status == "changed"
                || account.usage_status == "identity_changed"
            {
                notices.push(ProviderNotice {
                    id: "cageSignedOut".into(),
                    title: "Cage sign-in required".into(),
                    message: "Sign in to Claude inside Cage to load live quotas".into(),
                    tone: ProviderNoticeTone::Warning,
                });
            } else {
                notices.push(ProviderNotice {
                    id: "cageQuotaPending".into(),
                    title: "Quota not yet synced".into(),
                    message: "Open and unlock Cage to refresh subscription limits".into(),
                    tone: ProviderNoticeTone::Info,
                });
            }
        } else {
            notices.push(ProviderNotice {
                id: "cageSignedOut".into(),
                title: "Cage sign-in required".into(),
                message: "Sign in to Claude inside Cage to load live quotas".into(),
                tone: ProviderNoticeTone::Warning,
            });
        }
    }

    let single_account_profile = ordered.len() <= 1;
    let effective_guest_id = matched_account
        .map(|account| account.guest_id())
        .unwrap_or(&target.guest_id);
    let usage = build_cage_usage(
        &usage_file,
        effective_guest_id,
        target.is_primary_in_profile,
        single_account_profile,
        pricing,
        now,
    );

    Ok((
        ProviderSnapshot {
            provider_id: provider_id.to_owned(),
            plan,
            quotas,
            value_metrics,
            status_metrics: Vec::new(),
            notices,
            usage,
            warnings: Vec::new(),
            refreshed_at: now,
        },
        dynamic_label,
        dynamic_email,
        is_active,
    ))
}

fn map_cage_extra_usage(extra: &CageExtraUsage, value_metrics: &mut Vec<ValueMetric>) {
    if extra.is_enabled != Some(true) {
        return;
    }
    let used = extra
        .used_dollars
        .or_else(|| extra.used_credits.map(|cents| cents / 100.0))
        .filter(|value| value.is_finite())
        .map(|value| value.max(0.0))
        .unwrap_or(0.0);
    let raw_limit = extra
        .monthly_limit_dollars
        .or_else(|| extra.monthly_limit.map(|cents| cents / 100.0))
        .filter(|value| value.is_finite());
    if let Some(limit_value) = raw_limit.filter(|value| *value > 0.0) {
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
    } else if raw_limit.is_none() && used > 0.0 {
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

fn map_cage_quotas(quota: &CageQuota, now: DateTime<Utc>) -> Vec<QuotaWindow> {
    let mut windows = Vec::new();
    if let Some(five_hour) = &quota.five_hour {
        if let Some(window) =
            map_cage_window("session", "Claude · 5h", FIVE_HOURS_SECONDS, five_hour, now)
        {
            windows.push(window);
        }
    }
    if let Some(seven_day) = &quota.seven_day {
        if let Some(window) = map_cage_window(
            "weekly",
            "Claude · Week",
            SEVEN_DAYS_SECONDS,
            seven_day,
            now,
        ) {
            windows.push(window);
        }
    }
    windows
}

fn map_cage_window(
    id: &str,
    label: &str,
    period_seconds: u64,
    window: &CageQuotaWindow,
    now: DateTime<Utc>,
) -> Option<QuotaWindow> {
    if !window.used_percentage.is_finite() || window.used_percentage < 0.0 {
        return None;
    }
    let expired = window.resets_at > 0 && window.resets_at <= now.timestamp();
    let (used_percent, resets_at) = if expired {
        (0.0, None)
    } else {
        (
            window.used_percentage.clamp(0.0, 100.0),
            (window.resets_at > 0)
                .then(|| DateTime::from_timestamp(window.resets_at, 0))
                .flatten(),
        )
    };
    Some(QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent,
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

#[derive(Debug, Clone)]
pub(crate) struct RawCageDailyUsage {
    pub(crate) date: NaiveDate,
    pub(crate) model: String,
    pub(crate) source: String,
    pub(crate) input_tokens: u64,
    pub(crate) cache_write_tokens: u64,
    pub(crate) cache_read_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) estimated_cost_usd: f64,
}

pub(crate) fn extract_cage_target_usage(
    target: &CageAccountTarget,
    pricing: &ModelPricing,
) -> Option<(PathBuf, Vec<RawCageDailyUsage>)> {
    let usage_path = target.config_dir.join("token-usage.json");
    if !usage_path.is_file() {
        return None;
    }
    let accounts_file = load_accounts_file(&target.config_dir);
    let usage_file = load_usage_file(&target.config_dir);
    if !usage_file.enabled || usage_file.snapshot.days.is_empty() {
        return Some((usage_path, Vec::new()));
    }
    let ordered = ordered_accounts(&accounts_file.accounts);
    let matched_account = if target.is_primary_in_profile {
        target
            .account_id
            .as_deref()
            .and_then(|id| ordered.iter().copied().find(|account| account.id == id))
            .or_else(|| ordered.first().copied())
    } else {
        target
            .account_id
            .as_deref()
            .and_then(|id| ordered.iter().copied().find(|account| account.id == id))
    };
    let single_account_profile = ordered.len() <= 1;
    let effective_guest_id = matched_account
        .map(|account| account.guest_id())
        .unwrap_or(&target.guest_id);

    let mut rows = Vec::new();
    for day in &usage_file.snapshot.days {
        let Ok(date) = NaiveDate::parse_from_str(day.date.trim(), "%Y-%m-%d") else {
            continue;
        };
        let matches_account = single_account_profile
            || day.source == effective_guest_id
            || (target.is_primary_in_profile
                && matches!(day.source.as_str(), "default" | "unknown" | ""));
        if !matches_account {
            continue;
        }
        let total_tokens = day
            .input_tokens
            .saturating_add(day.output_tokens)
            .saturating_add(day.cache_read_input_tokens)
            .saturating_add(day.cache_creation_input_tokens);
        if total_tokens == 0 {
            continue;
        }
        let model = day.model.trim();
        if model.is_empty() {
            continue;
        }
        let breakdown = TokenBreakdown {
            input: day.input_tokens,
            cache_write_5m: day.cache_creation_input_tokens,
            cache_read: day.cache_read_input_tokens,
            output: day.output_tokens,
            ..TokenBreakdown::default()
        };
        let cost = pricing
            .estimated_cost_dollars(model, breakdown, false)
            .filter(|c| c.is_finite() && *c >= 0.0)
            .unwrap_or(0.0);
        rows.push(RawCageDailyUsage {
            date,
            model: model.to_owned(),
            source: day.source.clone(),
            input_tokens: day.input_tokens,
            cache_write_tokens: day.cache_creation_input_tokens,
            cache_read_tokens: day.cache_read_input_tokens,
            output_tokens: day.output_tokens,
            estimated_cost_usd: cost,
        });
    }
    Some((usage_path, rows))
}

fn build_cage_usage(
    usage_file: &CageTokenUsageFile,
    guest_id: &str,
    is_primary_in_profile: bool,
    single_account_profile: bool,
    pricing: &ModelPricing,
    now: DateTime<Utc>,
) -> UsageHistory {
    if !usage_file.enabled || usage_file.snapshot.days.is_empty() {
        return UsageHistory::default();
    }
    let since_date = now
        .with_timezone(&Local)
        .date_naive()
        .checked_sub_days(Days::new(30))
        .unwrap_or(NaiveDate::MIN);

    let mut accumulator = DailyUsageAccumulator::default();
    for day in &usage_file.snapshot.days {
        let Ok(date) = NaiveDate::parse_from_str(day.date.trim(), "%Y-%m-%d") else {
            continue;
        };
        if date < since_date {
            continue;
        }
        let matches_account = single_account_profile
            || day.source == guest_id
            || (is_primary_in_profile && matches!(day.source.as_str(), "default" | "unknown" | ""));
        if !matches_account {
            continue;
        }
        let total_tokens = day
            .input_tokens
            .saturating_add(day.output_tokens)
            .saturating_add(day.cache_read_input_tokens)
            .saturating_add(day.cache_creation_input_tokens);
        if total_tokens == 0 {
            continue;
        }
        let model = day.model.trim();
        if model.is_empty() {
            continue;
        }
        let breakdown = TokenBreakdown {
            input: day.input_tokens,
            cache_write_5m: day.cache_creation_input_tokens,
            cache_read: day.cache_read_input_tokens,
            output: day.output_tokens,
            ..TokenBreakdown::default()
        };
        if let Some(cost) = pricing.estimated_cost_dollars(model, breakdown, false) {
            accumulator.add(date, total_tokens, cost, model);
        } else {
            accumulator.add_unknown_model(date, model);
        }
    }

    accumulator.build(now, CAGE_USAGE_SOURCE_NOTE)
}

fn max_usage_checked_at(accounts_file: &CageAccountListFile) -> i64 {
    accounts_file
        .accounts
        .iter()
        .map(|a| a.usage_checked_at)
        .max()
        .unwrap_or(0)
}

fn parse_usage_panel_running(stdout: &[u8]) -> Option<bool> {
    let value = serde_json::from_slice::<serde_json::Value>(stdout).ok()?;
    if value.get("status").and_then(serde_json::Value::as_str) != Some("completed") {
        return None;
    }
    value
        .pointer("/data/usage_panel_running")
        .and_then(serde_json::Value::as_bool)
}

fn run_cage_agent_call(
    cage_bin: &Path,
    config_file: &Path,
    operation: &str,
    stdin_json: Option<&[u8]>,
    timeout: Duration,
) -> Option<Vec<u8>> {
    let mut cmd = background_command(&cage_bin.to_string_lossy());
    cmd.env("CLAUDE_CAGE_CONFIG", config_file)
        .args(["agent", "call", operation]);
    if stdin_json.is_some() {
        cmd.args(["--input", "-"]).stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::null());

    let mut child = cmd.spawn().ok()?;
    if let Some(payload) = stdin_json {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload);
        }
    }
    let deadline = std::time::Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                return child.wait_with_output().ok().map(|out| out.stdout);
            }
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn maybe_trigger_live_cage_refresh(config_dir: &Path, now: DateTime<Utc>) {
    let pid = control_pid(config_dir);
    if !is_pid_alive(pid) {
        return;
    }
    let accounts_path = config_dir.join("claude-accounts.json");
    let before_mtime = fs::metadata(&accounts_path)
        .and_then(|meta| meta.modified())
        .ok();
    let accounts = load_accounts_file(config_dir);
    let prev_checked_at = max_usage_checked_at(&accounts);
    let due = accounts.accounts.is_empty()
        || accounts.accounts.iter().any(|account| {
            account.status == "ready"
                && (account.usage_checked_at == 0
                    || now.timestamp().saturating_sub(account.usage_checked_at)
                        >= CAGE_USAGE_REFRESH_INTERVAL_SECS)
        });
    if !due {
        return;
    }
    let Some(cage_bin) = locate_cage_cli(pid) else {
        return;
    };
    let config_file = config_dir.join("config.json");
    if !config_file.is_file() {
        return;
    }

    let Some(stdout) = run_cage_agent_call(
        &cage_bin,
        &config_file,
        "claude-accounts.change",
        Some(br#"{"action":"usage_panel"}"#),
        Duration::from_secs(4),
    ) else {
        crate::app_debug!(
            "plugin:claude",
            "cage usage_panel trigger timed out or failed"
        );
        return;
    };

    let Some(panel_running) = parse_usage_panel_running(&stdout) else {
        crate::app_debug!(
            "plugin:claude",
            "cage usage_panel returned non-completed status"
        );
        return;
    };
    if !panel_running {
        return;
    }

    let poll_start = std::time::Instant::now();
    let mut last_status_probe = poll_start;
    while poll_start.elapsed() < CAGE_PANEL_POLL_TIMEOUT {
        std::thread::sleep(CAGE_PANEL_POLL_STEP);
        let current_mtime = fs::metadata(&accounts_path)
            .and_then(|meta| meta.modified())
            .ok();
        let mtime_advanced = match (before_mtime, current_mtime) {
            (Some(prev), Some(curr)) => curr > prev,
            (None, Some(_)) => true,
            _ => false,
        };
        if mtime_advanced {
            let updated = load_accounts_file(config_dir);
            if max_usage_checked_at(&updated) > prev_checked_at || !updated.accounts.is_empty() {
                break;
            }
        }
        if last_status_probe.elapsed() >= Duration::from_secs(2) {
            last_status_probe = std::time::Instant::now();
            if let Some(status_out) = run_cage_agent_call(
                &cage_bin,
                &config_file,
                "claude-accounts.get",
                None,
                Duration::from_secs(2),
            ) {
                if parse_usage_panel_running(&status_out) == Some(false) {
                    break;
                }
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn process_image_path(pid: u32) -> Option<PathBuf> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
    };
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0_u16; 1024];
        let mut len = u32::try_from(buf.len()).unwrap_or(1024);
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(handle);
        if ok != 0 && len > 0 {
            Some(PathBuf::from(String::from_utf16_lossy(
                &buf[..len as usize],
            )))
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn process_image_path(_pid: u32) -> Option<PathBuf> {
    None
}

fn locate_cage_cli(controller_pid: u32) -> Option<PathBuf> {
    if let Some(live_bin) = process_image_path(controller_pid).filter(|path| path.is_file()) {
        return Some(live_bin);
    }
    let mut candidates = vec![
        PathBuf::from(r"D:\Program\Cage\resources\cage.exe"),
        PathBuf::from(r"D:\Cage\resources\cage.exe"),
        PathBuf::from(r"D:\Program\Cairn\resources\cairn.exe"),
        PathBuf::from(r"D:\Cairn\resources\cairn.exe"),
    ];
    if let Some(local_app_data) = env::var_os("LOCALAPPDATA") {
        let programs = PathBuf::from(local_app_data).join("Programs");
        candidates.push(programs.join("Cage").join("resources").join("cage.exe"));
        candidates.push(programs.join("Cairn").join("resources").join("cairn.exe"));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn load_accounts_file(config_dir: &Path) -> CageAccountListFile {
    fs::read(config_dir.join("claude-accounts.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn load_usage_file(config_dir: &Path) -> CageTokenUsageFile {
    fs::read(config_dir.join("token-usage.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn load_profile_account_file(config_dir: &Path) -> CageProfileAccountFile {
    fs::read(config_dir.join("account.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn profile_env_name(config_dir: &Path, desktop_labels: &BTreeMap<String, String>) -> String {
    if let Some(default_label) = desktop_labels
        .get("default")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        return default_label.to_owned();
    }
    let profile_account = load_profile_account_file(config_dir);
    let username = profile_account.username.trim();
    if !username.is_empty() {
        return username.to_owned();
    }
    if config_dir
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("Config"))
    {
        if let Some(parent_name) = config_dir
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return parent_name.to_owned();
        }
    } else if let Some(dir_name) = config_dir
        .file_name()
        .and_then(|name| name.to_str())
        .map(str::trim)
        .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case(".claude-cage"))
    {
        return dir_name.to_owned();
    }
    "Cage".to_owned()
}

fn short_account_name(account: &CageAccountEntry) -> String {
    let label = account.label.trim();
    if !label.is_empty() {
        if let Some((local, _)) = label.split_once('@') {
            if !local.is_empty() {
                return local.to_owned();
            }
        }
        return label.to_owned();
    }
    let email = account.email.trim();
    if let Some((local, _)) = email.split_once('@') {
        if !local.is_empty() {
            return local.to_owned();
        }
    }
    format!("#{}", account.number_or_short_id())
}

impl CageAccountEntry {
    fn number_or_short_id(&self) -> String {
        if self.id.len() >= 6 {
            self.id[..6].to_owned()
        } else {
            "1".to_owned()
        }
    }
}

fn normalize_plan(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().collect::<String>() + chars.as_str())
}

pub fn cage_target_identity(config_dir: &Path, account_id: Option<&str>) -> String {
    let key = format!(
        "cage:{}:{}",
        normalized_path_key(config_dir),
        account_id.unwrap_or("default")
    );
    sha256_hex(key.as_bytes())
}

fn member_analytics_discriminator(account: &CageAccountEntry) -> &str {
    for candidate in [
        account.id.trim(),
        account.email.trim(),
        account.profile_id.trim(),
        account.label.trim(),
    ] {
        if !candidate.is_empty() {
            return candidate;
        }
    }
    "default"
}

pub fn cage_analytics_identity(config_dir: &Path, member_discriminator: &str) -> String {
    let canon = fs::canonicalize(config_dir).unwrap_or_else(|_| config_dir.to_path_buf());
    let trimmed = member_discriminator.trim();
    let effective = if trimmed.is_empty() {
        "default"
    } else {
        trimmed
    };
    let key = format!(
        "cage-analytics:{}:{}",
        normalized_path_key(&canon),
        effective.to_ascii_lowercase()
    );
    sha256_hex(key.as_bytes())
}

pub fn cage_dir_member_count(config_dir: &Path) -> usize {
    load_accounts_file(config_dir).accounts.len()
}

pub fn resolve_live_cage_target(target: &CageAccountTarget) -> CageAccountTarget {
    let refreshed =
        targets_from_dirs_detailed(&[(target.config_dir.clone(), target.is_active_profile, true)]);
    if target.is_primary_in_profile {
        refreshed
            .into_iter()
            .find(|t| t.is_primary_in_profile)
            .unwrap_or_else(|| target.clone())
    } else {
        refreshed
            .into_iter()
            .find(|t| t.account_id == target.account_id || t.identity == target.identity)
            .unwrap_or_else(|| target.clone())
    }
}

pub(super) fn normalized_cage_dir_key(path: &Path) -> String {
    normalized_path_key(path)
}

fn normalized_path_key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    #[cfg(target_os = "windows")]
    {
        text.trim_end_matches('/').to_ascii_lowercase()
    }
    #[cfg(not(target_os = "windows"))]
    {
        text.trim_end_matches('/').to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use chrono::{TimeZone, Utc};
    use tempfile::tempdir;

    use crate::pricing::test_bundled_pricing;

    use super::{
        discover_cage_config_dirs_with, max_usage_checked_at, parse_usage_panel_running,
        refresh_cage_target, targets_from_dirs, targets_from_dirs_detailed, CageAccountListFile,
    };

    #[test]
    fn parses_agent_usage_panel_running_envelope_and_max_checked_at() {
        assert_eq!(
            parse_usage_panel_running(
                br#"{"protocol":1,"status":"completed","data":{"usage_panel_running":true}}"#
            ),
            Some(true)
        );
        assert_eq!(
            parse_usage_panel_running(
                br#"{"protocol":1,"status":"completed","data":{"usage_panel_running":false}}"#
            ),
            Some(false)
        );
        assert_eq!(
            parse_usage_panel_running(
                br#"{"protocol":1,"status":"error","error":{"code":"invalid_input"}}"#
            ),
            None
        );
        let parsed: CageAccountListFile = serde_json::from_str(
            r#"{"accounts":[{"id":"a","usage_checked_at":100},{"id":"b","usage_checked_at":250}]}"#,
        )
        .unwrap();
        assert_eq!(max_usage_checked_at(&parsed), 250);
    }

    #[test]
    fn official_discovery_ignores_siblings_while_explicit_import_supports_multi_account() {
        let dir = tempdir().unwrap();
        let root = dir.path().join("CageData");
        let us04 = root.join("US04").join("Config");
        let jp11 = root.join("Japan11").join("Config");
        let backup = root.join("OldAccountBackup").join("Config");
        fs::create_dir_all(&us04).unwrap();
        fs::create_dir_all(&jp11).unwrap();
        fs::create_dir_all(&backup).unwrap();

        fs::write(us04.join("config.json"), "{}").unwrap();
        fs::write(
            us04.join("claude-accounts.json"),
            r#"{
                "desktop_labels": {"default": "美国"},
                "accounts": [
                    {
                        "number": 1,
                        "id": "aca625461416db381dcd8ce5",
                        "label": "marlisabethba@proton.me",
                        "source": "managed",
                        "enabled": true,
                        "status": "ready",
                        "email": "marlisabethba@proton.me",
                        "plan": "max",
                        "quota": {
                            "five_hour": {"used_percentage": 35.0, "resets_at": 1795700000},
                            "seven_day": {"used_percentage": 62.0, "resets_at": 1796000000}
                        }
                    },
                    {
                        "number": 2,
                        "id": "bbb789461416db381dcd8ce5",
                        "label": "secondary@proton.me",
                        "source": "managed",
                        "enabled": false,
                        "status": "ready",
                        "email": "secondary@proton.me",
                        "plan": "pro"
                    }
                ]
            }"#,
        )
        .unwrap();
        fs::write(
            us04.join("token-usage.json"),
            r#"{
                "enabled": true,
                "snapshot": {
                    "version": 1,
                    "days": [
                        {
                            "date": "2026-11-25",
                            "model": "claude-opus-5-5",
                            "source": "aca625461416db381dcd8ce5",
                            "input_tokens": 1000,
                            "output_tokens": 50000,
                            "cache_read_input_tokens": 1000000,
                            "cache_creation_input_tokens": 100000,
                            "requests": 10
                        }
                    ]
                }
            }"#,
        )
        .unwrap();

        fs::write(jp11.join("config.json"), "{}").unwrap();
        fs::write(jp11.join("account.json"), r#"{"username":"陈烟雨"}"#).unwrap();
        fs::write(backup.join("config.json"), "{}").unwrap();

        // Official discovery checks ONLY active_config and ~/.claude-cage, never probing siblings.
        let official_dirs = discover_cage_config_dirs_with(Some(&us04), None);
        assert_eq!(official_dirs.len(), 1);
        assert!(official_dirs[0].1);

        // Single-environment multi-account keeps concise account labels without redundant prefix.
        let single_env_targets = targets_from_dirs(&official_dirs, false);
        assert_eq!(single_env_targets.len(), 2);
        assert_eq!(single_env_targets[0].label, "marlisabethba");
        assert_eq!(single_env_targets[1].label, "secondary");
        assert!(single_env_targets[0].is_active_profile);
        assert!(!single_env_targets[1].is_active_profile);

        // Explicitly importing jp11 adds it alongside us04 and prefixes environment names.
        let combined = vec![(us04.clone(), true, false), (jp11.clone(), false, true)];
        let multi_env_targets = targets_from_dirs_detailed(&combined);
        assert_eq!(multi_env_targets.len(), 3);
        assert_eq!(multi_env_targets[0].label, "美国 · marlisabethba");
        assert_eq!(multi_env_targets[1].label, "美国 · secondary");
        assert_eq!(multi_env_targets[2].label, "陈烟雨");
        let empty_jp_identity = multi_env_targets[2].identity.clone();

        // Logging into jp11 later keeps the exact same primary slot identity (zero duplicates).
        fs::write(
            jp11.join("claude-accounts.json"),
            r#"{"accounts":[{"number":1,"id":"jp11first001","label":"tokyo@proton.me","enabled":true,"status":"ready","plan":"pro"}]}"#,
        )
        .unwrap();
        let after_login_targets = targets_from_dirs_detailed(&combined);
        assert_eq!(after_login_targets[2].identity, empty_jp_identity);
        assert_eq!(after_login_targets[2].label, "陈烟雨 · tokyo");

        let now = Utc.with_ymd_and_hms(2026, 11, 26, 4, 0, 0).unwrap();
        let pricing = test_bundled_pricing();
        let snapshot =
            refresh_cage_target("claude", &single_env_targets[0], &pricing, now).unwrap();

        assert_eq!(snapshot.plan.as_deref(), Some("Max"));
        assert_eq!(snapshot.quotas.len(), 2);
        assert_eq!(snapshot.quotas[0].id, "session");
        assert_eq!(snapshot.quotas[0].label, "Claude · 5h");
        assert_eq!(snapshot.quotas[0].used_percent, 35.0);
        assert_eq!(snapshot.quotas[1].id, "weekly");
        assert_eq!(snapshot.quotas[1].label, "Claude · Week");
        assert_eq!(snapshot.quotas[1].used_percent, 62.0);
        assert!(snapshot.notices.is_empty());

        let last30 = snapshot
            .usage
            .last_30_days
            .expect("Cage usage should be parsed");
        assert_eq!(last30.tokens, 1_151_000);
        assert!(last30.estimated_cost_usd.unwrap() > 1.0);
        assert!(last30.unknown_models.is_empty());
    }

    #[test]
    fn signed_out_cage_account_preserves_usage_and_emits_signin_notice() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("US04").join("Config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("claude-accounts.json"),
            r#"{
                "accounts": [{
                    "id": "aca625461416db381dcd8ce5",
                    "label": "marlisabethba@proton.me",
                    "source": "managed",
                    "enabled": true,
                    "status": "signed_out",
                    "usage_status": "identity_changed"
                }]
            }"#,
        )
        .unwrap();
        fs::write(
            config_dir.join("token-usage.json"),
            r#"{
                "enabled": true,
                "snapshot": {
                    "version": 1,
                    "days": [{
                        "date": "2026-11-24",
                        "model": "claude-opus-5-5",
                        "source": "aca625461416db381dcd8ce5",
                        "input_tokens": 408,
                        "output_tokens": 212983,
                        "cache_read_input_tokens": 95505828,
                        "cache_creation_input_tokens": 597777
                    }]
                }
            }"#,
        )
        .unwrap();

        let targets = targets_from_dirs(&[(config_dir, true)], false);
        let now = Utc.with_ymd_and_hms(2026, 11, 26, 4, 0, 0).unwrap();
        let pricing = test_bundled_pricing();
        let snapshot = refresh_cage_target("claude", &targets[0], &pricing, now).unwrap();

        assert!(snapshot.quotas.is_empty());
        assert_eq!(snapshot.notices.len(), 1);
        assert_eq!(snapshot.notices[0].id, "cageSignedOut");
        assert!(snapshot.usage.last_30_days.is_some());
    }

    #[test]
    fn parses_forward_compatible_extra_usage_and_resets_from_local_cage_file() {
        let dir = tempdir().unwrap();
        let config_dir = dir.path().join("US04").join("Config");
        fs::create_dir_all(&config_dir).unwrap();
        fs::write(
            config_dir.join("claude-accounts.json"),
            r#"{
                "accounts": [{
                    "id": "aca625461416db381dcd8ce5",
                    "label": "marlisabethba@proton.me",
                    "source": "managed",
                    "enabled": true,
                    "status": "ready",
                    "plan": "pro",
                    "quota": {
                        "five_hour": {"used_percentage": 12.0, "resets_at": 1795700000},
                        "seven_day": {"used_percentage": 54.0, "resets_at": 1796000000},
                        "extra_usage": {
                            "is_enabled": true,
                            "used_credits": 1550,
                            "monthly_limit": 5000
                        },
                        "rate_limit_resets": {
                            "available": 1,
                            "expiries_at": ["2099-07-01T00:00:00Z"]
                        }
                    }
                }]
            }"#,
        )
        .unwrap();

        let targets = targets_from_dirs(&[(config_dir, true)], false);
        let now = Utc.with_ymd_and_hms(2026, 11, 26, 4, 0, 0).unwrap();
        let pricing = test_bundled_pricing();
        let snapshot = refresh_cage_target("claude", &targets[0], &pricing, now).unwrap();

        assert_eq!(snapshot.quotas.len(), 2);
        assert_eq!(snapshot.value_metrics.len(), 2);
        assert_eq!(snapshot.value_metrics[0].id, "extra");
        assert_eq!(snapshot.value_metrics[0].values[0].number, 15.5);
        assert_eq!(snapshot.value_metrics[0].values[1].number, 50.0);
        assert_eq!(snapshot.value_metrics[1].id, "rateLimitResets");
        assert_eq!(snapshot.value_metrics[1].values[0].number, 1.0);
    }
}
