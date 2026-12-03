mod auth;
mod client;
mod discovery;
pub(crate) mod local_usage;
mod mapper;
mod rules;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
};

use chrono::Utc;
use serde_json::{json, Value};
use thiserror::Error;

use crate::{
    hashing::sha256_hex,
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderSnapshot, UsageHistory,
        UsagePeriodSelection,
    },
    pricing::PricingStore,
    providers::{
        is_account_provider_id, log_usage::scan_or_cached_usage, CacheIdentity, OwnedCacheIdentity,
        ProviderRefresh, UsageProvider,
    },
    storage::{Storage, PRIMARY_CLEARED_IDENTITY},
};

use self::{
    auth::{
        delete_account_credential, extract_token, has_account_credentials, load_account_token,
        normalize_manual_credential, read_account_raw_credential, read_default_raw_credential,
        save_account_credential, token_identity, AccessTokenCache,
    },
    client::{
        profile_from_claims, AntigravityClient, AntigravityUserProfile, CloudOutcome,
        CloudUserAgent, RefreshOutcome,
    },
    discovery::discover,
    local_usage::scan_local_usage,
    mapper::{
        build_credits_metric, build_legacy_quotas_with_rules, debug_overage_signal,
        debug_quota_summary_shape, extract_credits_amount, merge_missing_quotas,
        parse_cloud_models, parse_command_model_configs, parse_plan, parse_quota_buckets,
        parse_quota_summary_with_rules, parse_user_email, parse_user_email_short,
        parse_user_status,
    },
    rules::AntigravityRules,
};

static LIVE_CREDENTIAL_PROFILES: OnceLock<Mutex<HashMap<String, AntigravityUserProfile>>> =
    OnceLock::new();
static LIVE_IDE_EMAIL_HASH: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn cached_live_profile(live_id: &str) -> Option<AntigravityUserProfile> {
    LIVE_CREDENTIAL_PROFILES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|map| map.get(live_id).cloned())
}

fn store_live_profile(live_id: String, profile: AntigravityUserProfile) {
    if !profile.is_identified() {
        return;
    }
    if let Ok(mut map) = LIVE_CREDENTIAL_PROFILES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        if map.len() >= 32 && !map.contains_key(&live_id) {
            map.clear();
        }
        map.insert(live_id, profile);
    }
}

fn live_ide_email_hash() -> Option<String> {
    LIVE_IDE_EMAIL_HASH
        .get_or_init(|| Mutex::new(None))
        .lock()
        .ok()
        .and_then(|guard| guard.clone())
}

fn store_live_ide_email_hash(email_hash: Option<String>) {
    if let Ok(mut guard) = LIVE_IDE_EMAIL_HASH.get_or_init(|| Mutex::new(None)).lock() {
        *guard = email_hash;
    }
}

const FAMILY: &str = "antigravity";
const QUOTA_SUMMARY_PATH: &str = "/v1internal:retrieveUserQuotaSummary";
const FETCH_MODELS_PATH: &str = "/v1internal:fetchAvailableModels";
const LOAD_CODE_ASSIST_PATH: &str = "/v1internal:loadCodeAssist";
const RETRIEVE_QUOTA_PATH: &str = "/v1internal:retrieveUserQuota";

pub(crate) fn definition() -> ProviderDefinition {
    definition_for(FAMILY, "Antigravity")
}

pub(crate) fn definition_for(provider_id: &str, display_name: &str) -> ProviderDefinition {
    let is_default = provider_id == FAMILY;
    let mut metrics = vec![
        MetricDefinition::quota(
            &format!("{provider_id}.geminiPro"),
            "Gemini · 5h",
            "geminiPro",
            true,
            true,
            MetricSection::AlwaysVisible,
            true,
            "S",
        ),
        MetricDefinition::quota(
            &format!("{provider_id}.geminiWeekly"),
            "Gemini · Week",
            "geminiWeekly",
            false,
            true,
            MetricSection::AlwaysVisible,
            true,
            "W",
        ),
        MetricDefinition::quota(
            &format!("{provider_id}.claude"),
            "Claude · 5h",
            "claude",
            true,
            true,
            MetricSection::OnDemand,
            false,
            "C",
        ),
        MetricDefinition::quota(
            &format!("{provider_id}.claudeWeekly"),
            "Claude · Week",
            "claudeWeekly",
            false,
            true,
            MetricSection::OnDemand,
            false,
            "CW",
        ),
        MetricDefinition::value(
            &format!("{provider_id}.credits"),
            "Extra Usage",
            "credits",
            true,
            MetricSection::OnDemand,
            false,
            "E",
            None,
        ),
    ];
    if is_default {
        metrics.extend([
            MetricDefinition::trend(&format!("{provider_id}.trend")),
            MetricDefinition::usage(
                &format!("{provider_id}.today"),
                "Today",
                UsagePeriodSelection::Today,
                MetricSection::OnDemand,
                "T",
            ),
            MetricDefinition::usage(
                &format!("{provider_id}.yesterday"),
                "Yesterday",
                UsagePeriodSelection::Yesterday,
                MetricSection::OnDemand,
                "Y",
            ),
            MetricDefinition::usage(
                &format!("{provider_id}.last30"),
                "Last 30 Days",
                UsagePeriodSelection::Last30Days,
                MetricSection::OnDemand,
                "M",
            ),
        ]);
    }
    ProviderDefinition {
        id: provider_id.into(),
        display_name: display_name.into(),
        short_name: "A".into(),
        fallback_enabled: false,
        dynamic_quotas: true,
        local_usage_source_note: is_default.then(|| local_usage::USAGE_SOURCE_NOTE.into()),
        links: vec![],
        metrics,
    }
}

#[derive(Debug, Error)]
pub enum AntigravityError {
    #[error("Start Antigravity or run `agy` and try again.")]
    NotSignedIn,
    #[error("Antigravity sign-in expired. Open Antigravity or run `agy` to refresh.")]
    AuthExpired,
    #[error("Antigravity credentials could not be read from secure storage.")]
    CredentialStoreUnreadable,
    #[error("Antigravity credentials are invalid. Sign in again in Antigravity or `agy`.")]
    InvalidCredentialData,
    #[error("The Antigravity account changed while usage was refreshing. Refresh again.")]
    AccountChanged,
    #[error("Antigravity usage is temporarily unavailable. Try again shortly.")]
    Unavailable,
}

enum AntigravityAccountMode {
    Default {
        pinned_identity: Mutex<Option<String>>,
    },
    SavedAccount {
        provider_id: String,
        display_name: String,
        identity: String,
    },
}

struct LocalUsageContext {
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
}

pub struct AntigravityProvider {
    account: AntigravityAccountMode,
    slot_lock: Mutex<()>,
    primary_cleared: AtomicBool,
    slot_epoch: AtomicU64,
    storage: Option<Arc<Storage>>,
    cached_label: Mutex<Option<String>>,
    cached_email: Mutex<Option<String>>,
    profile: Mutex<AntigravityUserProfile>,
    last_matched_token_hash: Mutex<Option<String>>,
    client: AntigravityClient,
    access_token_cache: AccessTokenCache,
    rules: AntigravityRules,
    rules_path: Option<PathBuf>,
    local_usage: Option<LocalUsageContext>,
}

fn parse_record_metadata(
    payload: &str,
) -> (Option<String>, AntigravityUserProfile, Option<String>) {
    let Ok(value) = serde_json::from_str::<Value>(payload) else {
        return (None, AntigravityUserProfile::default(), None);
    };
    let display_name = value
        .get("displayName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned);
    let str_field = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let profile = AntigravityUserProfile {
        sub_hash: str_field("subHash"),
        email_hash: str_field("emailHash"),
        short_email: str_field("shortEmail"),
        email: str_field("email"),
    };
    let last_token_hash = str_field("lastTokenHash");
    (display_name, profile, last_token_hash)
}

fn build_record_payload(
    existing_payload: Option<&str>,
    default_display_name: Option<&str>,
    custom_name: Option<&str>,
    profile: &AntigravityUserProfile,
    last_token_hash: Option<&str>,
) -> String {
    let mut object = existing_payload
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|val| val.as_object().cloned())
        .unwrap_or_default();
    if let Some(display_name) = default_display_name.filter(|s| !s.trim().is_empty()) {
        object
            .entry("displayName".to_owned())
            .or_insert_with(|| Value::String(display_name.to_owned()));
    }
    if let Some(name) = custom_name.filter(|s| !s.trim().is_empty()) {
        object.insert("customName".into(), Value::String(name.to_owned()));
    }
    if let Some(sub_hash) = &profile.sub_hash {
        object.insert("subHash".into(), Value::String(sub_hash.clone()));
    }
    if let Some(email_hash) = &profile.email_hash {
        object.insert("emailHash".into(), Value::String(email_hash.clone()));
    }
    if let Some(short_email) = &profile.short_email {
        object.insert("shortEmail".into(), Value::String(short_email.clone()));
    }
    if let Some(email) = &profile.email {
        object.insert("email".into(), Value::String(email.clone()));
    }
    if let Some(token_hash) = last_token_hash.filter(|s| !s.trim().is_empty()) {
        object.insert("lastTokenHash".into(), Value::String(token_hash.to_owned()));
    }
    serde_json::to_string(&Value::Object(object)).unwrap_or_else(|_| "{}".to_owned())
}

fn record_matches_live_id(record_identity: &str, record_payload: &str, live_id: &str) -> bool {
    if record_identity == live_id {
        return true;
    }
    let (_, record_profile, last_token_hash) = parse_record_metadata(record_payload);
    if last_token_hash.as_deref() == Some(live_id) {
        return true;
    }
    if let Some(live_prof) = cached_live_profile(live_id) {
        if record_profile.matches(&live_prof) {
            return true;
        }
    }
    false
}

fn resolve_token_profile(
    client: &AntigravityClient,
    token: &auth::AntigravityToken,
) -> Option<AntigravityUserProfile> {
    let now = Utc::now();
    let access_usable = token.access_token.as_ref().is_some_and(|_| {
        token
            .expiry
            .is_none_or(|expiry| expiry > now + chrono::Duration::seconds(60))
    });
    if access_usable {
        if let Some(access_token) = token
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            if let Some(profile) = client.fetch_user_profile(access_token) {
                return Some(profile);
            }
        }
    }
    let refresh_token = token
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())?;
    match client.refresh_google_token(refresh_token) {
        RefreshOutcome::Refreshed {
            access_token,
            profile,
            ..
        } => profile.or_else(|| client.fetch_user_profile(&access_token)),
        _ => None,
    }
}

impl AntigravityProvider {
    pub fn new(
        cache_path: PathBuf,
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
    ) -> Result<Self, AntigravityError> {
        let rules_path = cache_path.parent().map(|dir| dir.join("rules.json"));
        let rules = AntigravityRules::load(rules_path.as_deref());
        let mut initial_pinned = None;
        let mut initial_cleared = false;
        let mut initial_profile = AntigravityUserProfile::default();
        let mut initial_last_token_hash = None;
        if let Ok(records) = storage.load_provider_account_records(FAMILY) {
            if let Some((identity, _, payload)) = records
                .into_iter()
                .find(|(_, provider_id, _)| provider_id == FAMILY)
            {
                if identity == PRIMARY_CLEARED_IDENTITY {
                    initial_cleared = true;
                } else {
                    let (_, prof, last_hash) = parse_record_metadata(&payload);
                    initial_pinned = Some(identity);
                    initial_profile = prof;
                    initial_last_token_hash = last_hash;
                }
            }
        }
        let initial_label = initial_profile.short_email.clone();
        let initial_email = initial_profile.email.clone();
        Ok(Self {
            account: AntigravityAccountMode::Default {
                pinned_identity: Mutex::new(initial_pinned),
            },
            slot_lock: Mutex::new(()),
            primary_cleared: AtomicBool::new(initial_cleared),
            slot_epoch: AtomicU64::new(1),
            storage: Some(storage.clone()),
            cached_label: Mutex::new(initial_label),
            cached_email: Mutex::new(initial_email),
            profile: Mutex::new(initial_profile),
            last_matched_token_hash: Mutex::new(initial_last_token_hash),
            client: AntigravityClient::with_rules(&rules)?,
            access_token_cache: AccessTokenCache::new(cache_path),
            rules,
            rules_path,
            local_usage: Some(LocalUsageContext { storage, pricing }),
        })
    }

    fn for_saved_account_with_metadata(
        app_data_dir: &Path,
        storage: Option<Arc<Storage>>,
        provider_id: String,
        display_name: String,
        identity: String,
        initial_profile: AntigravityUserProfile,
        initial_last_token_hash: Option<String>,
    ) -> Result<Self, AntigravityError> {
        let dir = app_data_dir.join(FAMILY);
        let rules_path = dir.join("rules.json");
        let rules = AntigravityRules::load(Some(&rules_path));
        let cache_path = account_cache_path(app_data_dir, &provider_id);
        let initial_label = initial_profile.short_email.clone();
        let initial_email = initial_profile.email.clone();
        Ok(Self {
            account: AntigravityAccountMode::SavedAccount {
                provider_id,
                display_name,
                identity,
            },
            slot_lock: Mutex::new(()),
            primary_cleared: AtomicBool::new(false),
            slot_epoch: AtomicU64::new(1),
            storage,
            cached_label: Mutex::new(initial_label),
            cached_email: Mutex::new(initial_email),
            profile: Mutex::new(initial_profile),
            last_matched_token_hash: Mutex::new(initial_last_token_hash),
            client: AntigravityClient::with_rules(&rules)?,
            access_token_cache: AccessTokenCache::new(cache_path),
            rules,
            rules_path: Some(rules_path),
            local_usage: None,
        })
    }

    fn current_rules(&self) -> AntigravityRules {
        if self.rules_path.as_deref().is_some_and(Path::is_file) {
            AntigravityRules::load(self.rules_path.as_deref())
        } else {
            self.rules.clone()
        }
    }

    fn build_snapshot(
        &self,
        plan: Option<String>,
        quotas: Vec<crate::models::QuotaWindow>,
        value_metrics: Vec<crate::models::ValueMetric>,
    ) -> ProviderSnapshot {
        let mut warnings = Vec::new();
        let usage = if let Some(ctx) = &self.local_usage {
            let now = Utc::now();
            let cache_id = self.cache_identity();
            scan_or_cached_usage(
                &ctx.storage,
                self.provider_id(),
                cache_id.as_borrowed(),
                "Antigravity",
                || {
                    let pricing = ctx.pricing.current();
                    scan_local_usage(&ctx.storage, now, &pricing)
                },
                &mut warnings,
            )
        } else {
            UsageHistory::default()
        };
        ProviderSnapshot {
            provider_id: self.provider_id().into(),
            plan,
            quotas,
            value_metrics,
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage,
            warnings,
            refreshed_at: Utc::now(),
        }
    }

    fn provider_id(&self) -> &str {
        match &self.account {
            AntigravityAccountMode::Default { .. } => FAMILY,
            AntigravityAccountMode::SavedAccount { provider_id, .. } => provider_id.as_str(),
        }
    }

    fn other_saved_records(&self) -> Vec<(String, String, String)> {
        self.storage
            .as_ref()
            .and_then(|storage| storage.load_provider_account_records(FAMILY).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(id, provider_id, _)| provider_id != FAMILY && id != PRIMARY_CLEARED_IDENTITY)
            .collect()
    }

    fn ensure_epoch(&self, expected_epoch: u64) -> Result<(), AntigravityError> {
        (self.slot_epoch.load(Ordering::SeqCst) == expected_epoch)
            .then_some(())
            .ok_or(AntigravityError::AccountChanged)
    }

    fn current_identity(&self) -> Option<String> {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return None;
        }
        match &self.account {
            AntigravityAccountMode::Default { pinned_identity } => {
                pinned_identity.lock().ok().and_then(|guard| guard.clone())
            }
            AntigravityAccountMode::SavedAccount { identity, .. } => Some(identity.clone()),
        }
    }

    fn current_profile(&self) -> AntigravityUserProfile {
        self.profile
            .lock()
            .ok()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    fn matches_live_id(&self, live_id: &str) -> bool {
        if self.current_identity().as_deref() == Some(live_id) {
            return true;
        }
        if self
            .last_matched_token_hash
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .as_deref()
            == Some(live_id)
        {
            return true;
        }
        if let Some(live_prof) = cached_live_profile(live_id) {
            if self.current_profile().matches(&live_prof) {
                return true;
            }
        }
        false
    }

    fn persist_metadata(&self) {
        let Some(storage) = &self.storage else {
            return;
        };
        let Some(identity) = self.current_identity() else {
            return;
        };
        let provider_id = self.provider_id();
        let existing_payload =
            storage
                .load_provider_account_records(FAMILY)
                .ok()
                .and_then(|records| {
                    records
                        .into_iter()
                        .find(|(_, pid, _)| pid == provider_id)
                        .map(|(_, _, payload)| payload)
                });
        let default_display = matches!(self.account, AntigravityAccountMode::SavedAccount { .. })
            .then_some("Antigravity");
        let profile = self.current_profile();
        let last_hash = self
            .last_matched_token_hash
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        let payload = build_record_payload(
            existing_payload.as_deref(),
            default_display,
            None,
            &profile,
            last_hash.as_deref(),
        );
        let _ = storage.update_provider_account_payload(FAMILY, &identity, provider_id, &payload);
    }

    fn record_matched_token_hash(&self, live_id: &str) {
        let mut changed = false;
        if let Ok(mut guard) = self.last_matched_token_hash.lock() {
            if guard.as_deref() != Some(live_id) {
                *guard = Some(live_id.to_owned());
                changed = true;
            }
        }
        if changed {
            self.persist_metadata();
        }
    }

    fn merge_and_persist_profile(
        &self,
        incoming: &AntigravityUserProfile,
        expected_epoch: u64,
    ) -> Result<(), AntigravityError> {
        let live = read_live_default_credential().ok().flatten();
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        self.ensure_epoch(expected_epoch)?;
        let mut changed = false;
        if let Ok(mut guard) = self.profile.lock() {
            changed = guard.merge_from(incoming);
        }
        if let Some(short) = &incoming.short_email {
            if let Ok(mut label) = self.cached_label.lock() {
                if label.as_deref() != Some(short.as_str()) {
                    *label = Some(short.clone());
                }
            }
        }
        if let Some(full_email) = &incoming.email {
            if let Ok(mut email_guard) = self.cached_email.lock() {
                if email_guard.as_deref() != Some(full_email.as_str()) {
                    *email_guard = Some(full_email.clone());
                }
            }
        }
        if let Some((_, live_raw, live_id)) = live {
            if let Some(live_prof) = cached_live_profile(&live_id) {
                if self.current_profile().matches(&live_prof) {
                    let _ = save_account_credential(self.provider_id(), &live_raw);
                    if let Ok(mut guard) = self.last_matched_token_hash.lock() {
                        if guard.as_deref() != Some(live_id.as_str()) {
                            *guard = Some(live_id);
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            self.persist_metadata();
        }
        Ok(())
    }

    fn ensure_live_context_resolved(&self) {
        if let Ok(Some((live_token, _, live_id))) = read_live_default_credential() {
            if cached_live_profile(&live_id).is_none()
                && self.current_identity().as_deref() != Some(live_id.as_str())
            {
                if let Some(live_prof) = resolve_token_profile(&self.client, &live_token) {
                    store_live_profile(live_id, live_prof);
                }
            }
        }
        if matches!(self.account, AntigravityAccountMode::Default { .. }) {
            let ide_email_hash = discover().and_then(|server| {
                let status = self.client.call_language_server(&server, "GetUserStatus")?;
                let raw_email = status
                    .pointer("/userStatus/email")
                    .or_else(|| status.pointer("/userStatus/userEmail"))
                    .or_else(|| status.get("email"))
                    .or_else(|| status.get("userEmail"))
                    .and_then(Value::as_str);
                profile_from_claims(None, raw_email).and_then(|prof| prof.email_hash)
            });
            store_live_ide_email_hash(ide_email_hash);
        }
    }

    fn status_matches_current_slot(&self, status_json: Option<&Value>) -> bool {
        let my_email_hash = self.current_profile().email_hash;
        let Some(expected_hash) = my_email_hash else {
            return true;
        };
        let Some(status) = status_json else {
            return false;
        };
        let raw_email = status
            .pointer("/userStatus/email")
            .or_else(|| status.pointer("/userStatus/userEmail"))
            .or_else(|| status.get("email"))
            .or_else(|| status.get("userEmail"))
            .and_then(Value::as_str);
        profile_from_claims(None, raw_email)
            .and_then(|prof| prof.email_hash)
            .as_deref()
            == Some(expected_hash.as_str())
    }

    fn update_cached_label(
        &self,
        status_json: Option<&Value>,
        expected_epoch: u64,
    ) -> Result<(), AntigravityError> {
        if let Some(status) = status_json {
            let raw_email = status
                .pointer("/userStatus/email")
                .or_else(|| status.pointer("/userStatus/userEmail"))
                .or_else(|| status.get("email"))
                .or_else(|| status.get("userEmail"))
                .and_then(Value::as_str);
            if let Some(prof) = profile_from_claims(None, raw_email) {
                store_live_ide_email_hash(prof.email_hash.clone());
                return self.merge_and_persist_profile(&prof, expected_epoch);
            }
        }
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        self.ensure_epoch(expected_epoch)?;
        if self.current_profile().email_hash.is_none() {
            if let Some(short_email) = status_json.and_then(parse_user_email_short) {
                if let Ok(mut guard) = self.cached_label.lock() {
                    *guard = Some(short_email);
                }
            }
            if let Some(full_email) = status_json.and_then(parse_user_email) {
                if let Ok(mut guard) = self.cached_email.lock() {
                    *guard = Some(full_email);
                }
            }
        }
        Ok(())
    }

    fn resolve_refresh_credentials(
        &self,
        expected_epoch: u64,
    ) -> Result<(bool, Option<auth::AntigravityToken>, bool), AntigravityError> {
        self.ensure_epoch(expected_epoch)?;
        if self.primary_cleared.load(Ordering::SeqCst) {
            return Err(AntigravityError::NotSignedIn);
        }
        let live = read_live_default_credential()?;
        match &self.account {
            AntigravityAccountMode::SavedAccount { provider_id, .. } => {
                if let Some((live_token, live_raw, live_id)) = live {
                    if self.matches_live_id(&live_id) {
                        let _slot_guard =
                            self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                        self.ensure_epoch(expected_epoch)?;
                        let _ = save_account_credential(provider_id, &live_raw);
                        self.record_matched_token_hash(&live_id);
                        return Ok((false, Some(live_token), false));
                    }
                }
                Ok((false, load_account_token(provider_id)?, false))
            }
            AntigravityAccountMode::Default { pinned_identity } => {
                let other_records = self.other_saved_records();
                let current_pinned = pinned_identity.lock().ok().and_then(|guard| guard.clone());

                if current_pinned.is_some() {
                    if let Some((live_token, live_raw, live_id)) = live {
                        if self.matches_live_id(&live_id) {
                            let _slot_guard =
                                self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                            self.ensure_epoch(expected_epoch)?;
                            let _ = save_account_credential(FAMILY, &live_raw);
                            self.record_matched_token_hash(&live_id);
                            return Ok((false, Some(live_token), false));
                        }
                        if let Some((_, sibling_id, _)) = other_records
                            .iter()
                            .find(|(id, _, p)| record_matches_live_id(id, p, &live_id))
                        {
                            let _ = save_account_credential(sibling_id, &live_raw);
                        }
                        let pinned_token = load_account_token(FAMILY)?;
                        let preserve_cached = pinned_token.is_none();
                        return Ok((false, pinned_token, preserve_cached));
                    }
                    let pinned_token = load_account_token(FAMILY)?;
                    let allow_local_ls = pinned_token.is_none() && other_records.is_empty();
                    return Ok((allow_local_ls, pinned_token, false));
                }

                if let Some((live_token, live_raw, live_id)) = live {
                    let belongs_to_sibling = other_records
                        .iter()
                        .any(|(id, _, payload)| record_matches_live_id(id, payload, &live_id));
                    if !belongs_to_sibling {
                        let _slot_guard =
                            self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                        self.ensure_epoch(expected_epoch)?;
                        let _ = save_account_credential(FAMILY, &live_raw);
                        if let Some(storage) = &self.storage {
                            let _ = crate::providers::remember_default_account(
                                storage, FAMILY, &live_id,
                            );
                        }
                        if let Ok(mut guard) = pinned_identity.lock() {
                            *guard = Some(live_id.clone());
                        }
                        self.record_matched_token_hash(&live_id);
                        return Ok((false, Some(live_token), false));
                    }
                    if let Some((_, sibling_id, _)) = other_records
                        .iter()
                        .find(|(id, _, payload)| record_matches_live_id(id, payload, &live_id))
                    {
                        let _ = save_account_credential(sibling_id, &live_raw);
                    }
                    let pinned_token = load_account_token(FAMILY)?;
                    let preserve_cached = pinned_token.is_none();
                    return Ok((false, pinned_token, preserve_cached));
                }

                let pinned_token = load_account_token(FAMILY)?;
                Ok((
                    pinned_token.is_none() && other_records.is_empty(),
                    pinned_token,
                    false,
                ))
            }
        }
    }

    fn refresh_inner(&self) -> Result<ProviderSnapshot, AntigravityError> {
        self.refresh_with_identity().map(|(snapshot, _)| snapshot)
    }

    fn refresh_with_identity(
        &self,
    ) -> Result<(ProviderSnapshot, Option<String>), AntigravityError> {
        let start_epoch = self.slot_epoch.load(Ordering::SeqCst);
        let rules = self.current_rules();
        self.ensure_live_context_resolved();
        let (allow_local_ls, resolved_token, preserve_cached_if_missing) =
            self.resolve_refresh_credentials(start_epoch)?;

        if allow_local_ls {
            if let Some(server) = discover() {
                let status = self.client.call_language_server(&server, "GetUserStatus");
                if self.status_matches_current_slot(status.as_ref()) {
                    let summary_raw = self
                        .client
                        .call_language_server(&server, "RetrieveUserQuotaSummary");
                    let summary_quotas = summary_raw
                        .as_ref()
                        .and_then(|value| parse_quota_summary_with_rules(value, &rules));

                    if let Some(mut quotas) = summary_quotas {
                        let load_assist = self
                            .client
                            .call_language_server(&server, "GetLoadCodeAssist");
                        self.update_cached_label(status.as_ref(), start_epoch)?;
                        let plan = status
                            .as_ref()
                            .and_then(parse_plan)
                            .or_else(|| load_assist.as_ref().and_then(remote_plan));
                        let credit_refs =
                            load_assist.iter().chain(status.iter()).collect::<Vec<_>>();
                        let value_metrics =
                            build_credits_metric(&credit_refs, summary_raw.as_ref())
                                .into_iter()
                                .collect::<Vec<_>>();
                        if let Some((_, configs)) = status.as_ref().and_then(parse_user_status) {
                            quotas = merge_missing_quotas(
                                quotas,
                                build_legacy_quotas_with_rules(configs, &rules),
                            );
                        }
                        if !has_gemini_session(&quotas) || !has_claude_session(&quotas) {
                            if let Some(configs) = self
                                .client
                                .call_language_server(&server, "GetCommandModelConfigs")
                                .as_ref()
                                .and_then(parse_command_model_configs)
                            {
                                quotas = merge_missing_quotas(
                                    quotas,
                                    build_legacy_quotas_with_rules(configs, &rules),
                                );
                            }
                        }
                        let snapshot = self.build_snapshot(plan, quotas, value_metrics);
                        let _slot_guard =
                            self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                        self.ensure_epoch(start_epoch)?;
                        return Ok((snapshot, self.current_identity()));
                    }

                    if let Some(status) = status {
                        let load_assist = self
                            .client
                            .call_language_server(&server, "GetLoadCodeAssist");
                        self.update_cached_label(Some(&status), start_epoch)?;
                        let credit_refs = load_assist
                            .iter()
                            .chain(std::iter::once(&status))
                            .collect::<Vec<_>>();
                        let value_metrics =
                            build_credits_metric(&credit_refs, summary_raw.as_ref())
                                .into_iter()
                                .collect::<Vec<_>>();
                        if let Some((plan, configs)) = parse_user_status(&status) {
                            let quotas = build_legacy_quotas_with_rules(configs, &rules);
                            if !quotas.is_empty() {
                                let snapshot = self.build_snapshot(plan, quotas, value_metrics);
                                let _slot_guard =
                                    self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                                self.ensure_epoch(start_epoch)?;
                                return Ok((snapshot, self.current_identity()));
                            }
                        }
                        if let Some(configs) = self
                            .client
                            .call_language_server(&server, "GetCommandModelConfigs")
                            .as_ref()
                            .and_then(parse_command_model_configs)
                        {
                            let quotas = build_legacy_quotas_with_rules(configs, &rules);
                            if !quotas.is_empty() {
                                let snapshot = self.build_snapshot(None, quotas, value_metrics);
                                let _slot_guard =
                                    self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                                self.ensure_epoch(start_epoch)?;
                                return Ok((snapshot, self.current_identity()));
                            }
                        }
                    }
                }
            }
        }

        let keychain = match resolved_token {
            Some(token) => token,
            None => {
                if preserve_cached_if_missing {
                    let cache_id = self.cache_identity();
                    if let Some(cached) = self.storage.as_ref().and_then(|storage| {
                        storage
                            .load_snapshot_for_identity(self.provider_id(), cache_id.as_borrowed())
                            .ok()
                            .flatten()
                            .or_else(|| {
                                storage
                                    .load_snapshot_for_identity(
                                        self.provider_id(),
                                        CacheIdentity::Unscoped,
                                    )
                                    .ok()
                                    .flatten()
                            })
                    }) {
                        crate::app_info!(
                            "plugin:antigravity",
                            "preserving cached primary snapshot while another account is active locally"
                        );
                        let snapshot =
                            self.build_snapshot(cached.plan, cached.quotas, cached.value_metrics);
                        let _slot_guard =
                            self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                        self.ensure_epoch(start_epoch)?;
                        return Ok((snapshot, self.current_identity()));
                    }
                }
                let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                if self.slot_epoch.load(Ordering::SeqCst) == start_epoch {
                    self.access_token_cache.discard();
                }
                return Err(AntigravityError::NotSignedIn);
            }
        };
        let now = Utc::now();
        let cached = self
            .access_token_cache
            .load(keychain.refresh_token.as_deref(), now);
        let (access_tokens, access_is_expired) = access_token_candidates(&keychain, cached, now);

        let mut saw_auth_failure = access_is_expired;
        let mut saw_unavailable = false;
        for access_token in &access_tokens {
            match self.fetch_remote(access_token, &rules, start_epoch) {
                Ok(snapshot) => {
                    let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                    self.ensure_epoch(start_epoch)?;
                    return Ok((snapshot, self.current_identity()));
                }
                Err(AntigravityError::AuthExpired) => saw_auth_failure = true,
                Err(AntigravityError::Unavailable) => saw_unavailable = true,
                Err(error) => return Err(error),
            }
        }

        let refresh_token = keychain
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty());
        if let Some(refresh_token) = refresh_token.filter(|_| {
            should_refresh_access_token(saw_auth_failure, !access_tokens.is_empty(), true)
        }) {
            match self.client.refresh_google_token(refresh_token) {
                RefreshOutcome::Refreshed {
                    access_token,
                    expires_in_seconds,
                    profile,
                } => {
                    crate::app_info!("auth:antigravity", "token refresh succeeded");
                    if let Some(prof) = profile {
                        self.merge_and_persist_profile(&prof, start_epoch)?;
                    }
                    {
                        let _slot_guard =
                            self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                        self.ensure_epoch(start_epoch)?;
                        self.access_token_cache.store(
                            &access_token,
                            expires_in_seconds,
                            Some(refresh_token),
                            Utc::now(),
                        );
                    }
                    return match self.fetch_remote(&access_token, &rules, start_epoch) {
                        Ok(snapshot) => {
                            let _slot_guard =
                                self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                            self.ensure_epoch(start_epoch)?;
                            Ok((snapshot, self.current_identity()))
                        }
                        Err(AntigravityError::AuthExpired) => {
                            let _slot_guard =
                                self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                            if self.slot_epoch.load(Ordering::SeqCst) == start_epoch {
                                self.access_token_cache.discard();
                            }
                            Err(AntigravityError::AuthExpired)
                        }
                        Err(err) => Err(err),
                    };
                }
                RefreshOutcome::AuthFailed => {
                    let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
                    if self.slot_epoch.load(Ordering::SeqCst) == start_epoch {
                        self.access_token_cache.discard();
                    }
                    return Err(AntigravityError::AuthExpired);
                }
                RefreshOutcome::Unavailable => return Err(AntigravityError::Unavailable),
            }
        }
        Err(credential_failure(
            saw_auth_failure,
            saw_unavailable,
            !access_tokens.is_empty(),
        ))
    }

    fn fetch_remote(
        &self,
        token: &str,
        rules: &AntigravityRules,
        expected_epoch: u64,
    ) -> Result<ProviderSnapshot, AntigravityError> {
        self.ensure_epoch(expected_epoch)?;
        if !self.current_profile().is_identified() {
            if let Some(prof) = self.client.fetch_user_profile(token) {
                self.merge_and_persist_profile(&prof, expected_epoch)?;
            }
        }
        let assist = self.load_code_assist(token)?;
        let plan = assist.plan;
        let project = assist.project.as_deref();
        let mut credit_sources: Vec<Value> = assist.raw.into_iter().collect();
        let mut summary_raw: Option<Value> = None;

        let mut summary_quotas: Option<Vec<crate::models::QuotaWindow>> = None;
        match self.cloud_code_with_project(
            QUOTA_SUMMARY_PATH,
            token,
            project,
            CloudUserAgent::Antigravity,
        ) {
            CloudOutcome::Ok(mut value) => {
                let mut parsed = parse_quota_summary_with_rules(&value, rules);
                if parsed
                    .as_ref()
                    .is_none_or(|quotas| !has_gemini_session(quotas))
                {
                    if let Some(next_ua) = rules.next_major_hub_user_agent() {
                        if let CloudOutcome::Ok(next_val) = self.cloud_code_with_project(
                            QUOTA_SUMMARY_PATH,
                            token,
                            project,
                            CloudUserAgent::AntigravityHub(&next_ua),
                        ) {
                            if let Some(next_quotas) =
                                parse_quota_summary_with_rules(&next_val, rules)
                            {
                                if has_gemini_session(&next_quotas) {
                                    value = next_val;
                                    parsed = Some(next_quotas);
                                }
                            }
                        }
                    }
                }
                crate::app_debug!(
                    "plugin:antigravity",
                    "quota summary shape={}",
                    debug_quota_summary_shape(&value),
                );
                if let Some(quotas) = parsed {
                    if has_gemini_session(&quotas) && has_claude_session(&quotas) {
                        if credit_sources
                            .iter()
                            .find_map(extract_credits_amount)
                            .is_none()
                        {
                            if let CloudOutcome::Ok(quota_val) = self.cloud_code_with_project(
                                RETRIEVE_QUOTA_PATH,
                                token,
                                project,
                                CloudUserAgent::Agy,
                            ) {
                                credit_sources.push(quota_val);
                            }
                        }
                        let refs = credit_sources.iter().collect::<Vec<_>>();
                        crate::app_debug!(
                            "plugin:antigravity",
                            "cloud overage signals summary=[{}] sources=[{}]",
                            debug_overage_signal(&value),
                            refs.iter()
                                .map(|v| debug_overage_signal(v))
                                .collect::<Vec<_>>()
                                .join(" | "),
                        );
                        let value_metrics = build_credits_metric(&refs, Some(&value))
                            .into_iter()
                            .collect();
                        return Ok(self.build_snapshot(plan, quotas, value_metrics));
                    }
                    summary_quotas = Some(quotas);
                }
                summary_raw = Some(value);
            }
            CloudOutcome::AuthFailed => return Err(AntigravityError::AuthExpired),
            CloudOutcome::Unavailable => {}
        }

        match self.cloud_code_with_project(
            FETCH_MODELS_PATH,
            token,
            project,
            CloudUserAgent::Antigravity,
        ) {
            CloudOutcome::Ok(value) => {
                let fallback = build_legacy_quotas_with_rules(parse_cloud_models(&value), rules);
                if !fallback.is_empty() {
                    let merged = match summary_quotas {
                        Some(primary) => merge_missing_quotas(primary, fallback),
                        None => fallback,
                    };
                    let refs = credit_sources.iter().collect::<Vec<_>>();
                    let value_metrics = build_credits_metric(&refs, summary_raw.as_ref())
                        .into_iter()
                        .collect();
                    return Ok(self.build_snapshot(plan, merged, value_metrics));
                }
            }
            CloudOutcome::AuthFailed => return Err(AntigravityError::AuthExpired),
            CloudOutcome::Unavailable => {}
        }

        match self.cloud_code_with_project(RETRIEVE_QUOTA_PATH, token, project, CloudUserAgent::Agy)
        {
            CloudOutcome::Ok(value) => {
                let fallback = build_legacy_quotas_with_rules(parse_quota_buckets(&value), rules);
                credit_sources.push(value);
                if !fallback.is_empty() {
                    let merged = match summary_quotas {
                        Some(primary) => merge_missing_quotas(primary, fallback),
                        None => fallback,
                    };
                    let refs = credit_sources.iter().collect::<Vec<_>>();
                    let value_metrics = build_credits_metric(&refs, summary_raw.as_ref())
                        .into_iter()
                        .collect();
                    return Ok(self.build_snapshot(plan, merged, value_metrics));
                }
            }
            CloudOutcome::AuthFailed => return Err(AntigravityError::AuthExpired),
            CloudOutcome::Unavailable => {}
        }
        if let Some(quotas) = summary_quotas {
            let refs = credit_sources.iter().collect::<Vec<_>>();
            let value_metrics = build_credits_metric(&refs, summary_raw.as_ref())
                .into_iter()
                .collect();
            return Ok(self.build_snapshot(plan, quotas, value_metrics));
        }
        Err(AntigravityError::Unavailable)
    }

    fn cloud_code_with_project(
        &self,
        path: &str,
        token: &str,
        project: Option<&str>,
        user_agent: CloudUserAgent<'_>,
    ) -> CloudOutcome {
        let body = project
            .map(|project| json!({"project": project}))
            .unwrap_or_else(|| json!({}));
        let outcome = self.client.cloud_code(path, token, body, user_agent);
        if matches!(outcome, CloudOutcome::Unavailable) && project.is_some() {
            return self.client.cloud_code(path, token, json!({}), user_agent);
        }
        outcome
    }

    fn load_code_assist(&self, token: &str) -> Result<CodeAssistContext, AntigravityError> {
        let full_body = json!({
            "metadata": {
                "ideType": "ANTIGRAVITY",
                "platform": "PLATFORM_UNSPECIFIED",
                "pluginType": "GEMINI"
            },
            "mode": "FULL_ELIGIBILITY_CHECK"
        });
        let primary = self.client.cloud_code(
            LOAD_CODE_ASSIST_PATH,
            token,
            full_body,
            CloudUserAgent::Antigravity,
        );
        let outcome = match primary {
            CloudOutcome::Unavailable => {
                let fallback_body = json!({
                    "metadata": {
                        "ideType": "ANTIGRAVITY",
                        "platform": "PLATFORM_UNSPECIFIED",
                        "pluginType": "GEMINI"
                    }
                });
                match self.client.cloud_code(
                    LOAD_CODE_ASSIST_PATH,
                    token,
                    fallback_body,
                    CloudUserAgent::Antigravity,
                ) {
                    CloudOutcome::Unavailable => self.client.cloud_code(
                        LOAD_CODE_ASSIST_PATH,
                        token,
                        json!({}),
                        CloudUserAgent::Agy,
                    ),
                    other => other,
                }
            }
            other => other,
        };
        match outcome {
            CloudOutcome::Ok(value) => {
                crate::app_debug!(
                    "plugin:antigravity",
                    "cloud loadCodeAssist g1Tier={:?} paidCredits={:?} currentCredits={:?}",
                    value.get("g1Tier").and_then(Value::as_str),
                    value.pointer("/paidTier/availableCredits"),
                    value.pointer("/currentTier/availableCredits"),
                );
                let plan = remote_plan(&value);
                let project = value
                    .get("cloudaicompanionProject")
                    .and_then(Value::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .map(str::to_owned);
                Ok(CodeAssistContext {
                    plan,
                    project,
                    raw: Some(value),
                })
            }
            CloudOutcome::AuthFailed => Err(AntigravityError::AuthExpired),
            CloudOutcome::Unavailable => Ok(CodeAssistContext {
                plan: None,
                project: None,
                raw: None,
            }),
        }
    }
}

struct CodeAssistContext {
    plan: Option<String>,
    project: Option<String>,
    raw: Option<Value>,
}

fn has_gemini_session(quotas: &[crate::models::QuotaWindow]) -> bool {
    quotas.iter().any(|quota| quota.id == "geminiPro")
}

fn has_claude_session(quotas: &[crate::models::QuotaWindow]) -> bool {
    quotas.iter().any(|quota| quota.id == "claude")
}

fn access_token_candidates(
    source: &auth::AntigravityToken,
    cached: Option<String>,
    now: chrono::DateTime<Utc>,
) -> (Vec<String>, bool) {
    let access_is_expired = source.access_token.as_ref().is_some_and(|_| {
        source
            .expiry
            .is_some_and(|expiry| expiry <= now + chrono::Duration::seconds(60))
    });
    let mut candidates = Vec::new();
    if !access_is_expired {
        if let Some(access_token) = source
            .access_token
            .as_deref()
            .map(str::trim)
            .filter(|token| !token.is_empty())
        {
            candidates.push(access_token.to_owned());
        }
    }
    if let Some(cached) = cached.filter(|token| !token.trim().is_empty()) {
        if !candidates.iter().any(|token| token == &cached) {
            candidates.push(cached);
        }
    }
    (candidates, access_is_expired)
}

fn should_refresh_access_token(
    saw_auth_failure: bool,
    has_access_candidate: bool,
    has_refresh_token: bool,
) -> bool {
    has_refresh_token && (saw_auth_failure || !has_access_candidate)
}

fn credential_failure(
    saw_auth_failure: bool,
    saw_unavailable: bool,
    tried_access_token: bool,
) -> AntigravityError {
    if saw_auth_failure {
        AntigravityError::AuthExpired
    } else if saw_unavailable || tried_access_token {
        AntigravityError::Unavailable
    } else {
        AntigravityError::NotSignedIn
    }
}

fn remote_plan(value: &Value) -> Option<String> {
    let raw = value
        .pointer("/paidTier/name")
        .or_else(|| value.pointer("/currentTier/name"))
        .and_then(Value::as_str)?;
    for tier in ["Ultra", "Pro", "Free"] {
        if raw
            .to_ascii_lowercase()
            .contains(&tier.to_ascii_lowercase())
        {
            return Some(tier.into());
        }
    }
    Some(raw.into())
}

fn account_cache_path(app_data_dir: &Path, provider_id: &str) -> PathBuf {
    let suffix = provider_id
        .split_once('@')
        .map(|(_, suffix)| suffix)
        .unwrap_or(provider_id);
    app_data_dir
        .join(FAMILY)
        .join(format!("auth_{suffix}.json"))
}

fn allocate_account_provider_id(
    records: &[(String, String, String)],
    existing_ids: &HashSet<String>,
    identity: &str,
) -> String {
    let mut occupied = records
        .iter()
        .map(|(_, provider_id, _)| provider_id.as_str())
        .collect::<HashSet<_>>();
    for id in existing_ids {
        occupied.insert(id.as_str());
    }
    for salt in 0_u32.. {
        let suffix = if salt == 0
            && identity.len() >= 8
            && identity.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            identity[..8].to_ascii_lowercase()
        } else {
            sha256_hex(format!("{identity}:{salt}").as_bytes())[..8].to_owned()
        };
        let candidate = format!("{FAMILY}@{suffix}");
        if !occupied.contains(candidate.as_str()) {
            return candidate;
        }
    }
    unreachable!()
}

fn read_live_default_credential(
) -> Result<Option<(auth::AntigravityToken, Vec<u8>, String)>, AntigravityError> {
    let Some(raw) = read_default_raw_credential()? else {
        return Ok(None);
    };
    let token = extract_token(&raw).ok_or(AntigravityError::InvalidCredentialData)?;
    let Some(identity) = token_identity(&token) else {
        return Ok(None);
    };
    Ok(Some((token, raw, identity)))
}

pub fn saved_account_runtimes(
    storage: &Arc<Storage>,
    app_data_dir: &Path,
) -> Result<Vec<Arc<dyn UsageProvider>>, AntigravityError> {
    let records = match storage.load_provider_account_records(FAMILY) {
        Ok(records) => records,
        Err(error) => {
            crate::app_warn!(
                "config",
                "saved Antigravity account records could not be loaded: {error}"
            );
            return Ok(Vec::new());
        }
    };
    let mut runtimes = Vec::new();
    for (identity, provider_id, payload) in records {
        if !provider_id.starts_with("antigravity@") || !is_account_provider_id(&provider_id) {
            continue;
        }
        let (parsed_name, initial_profile, last_token_hash) = parse_record_metadata(&payload);
        let display_name = parsed_name.unwrap_or_else(|| "Antigravity".to_owned());
        let provider = AntigravityProvider::for_saved_account_with_metadata(
            app_data_dir,
            Some(storage.clone()),
            provider_id,
            display_name,
            identity,
            initial_profile,
            last_token_hash,
        )?;
        runtimes.push(Arc::new(provider) as Arc<dyn UsageProvider>);
    }
    Ok(runtimes)
}

pub fn create_account(
    storage: &Storage,
    app_data_dir: &Path,
    existing_ids: &HashSet<String>,
    label: Option<&str>,
    raw_credential: Option<&str>,
) -> Result<crate::providers::AddedAccountRuntime, String> {
    let rules_path = app_data_dir.join(FAMILY).join("rules.json");
    let rules = AntigravityRules::load(Some(&rules_path));
    let profile_client = AntigravityClient::with_rules(&rules).ok();
    create_account_with_store(
        storage,
        app_data_dir,
        existing_ids,
        label,
        raw_credential,
        read_default_raw_credential,
        save_account_credential,
        delete_account_credential,
        |token| {
            profile_client
                .as_ref()
                .and_then(|client| resolve_token_profile(client, token))
        },
    )
}

#[allow(clippy::too_many_arguments)]
fn create_account_with_store<FRead, FSave, FDelete, FProfile>(
    storage: &Storage,
    app_data_dir: &Path,
    existing_ids: &HashSet<String>,
    label: Option<&str>,
    raw_credential: Option<&str>,
    read_default: FRead,
    save_secret: FSave,
    delete_secret: FDelete,
    resolve_profile: FProfile,
) -> Result<crate::providers::AddedAccountRuntime, String>
where
    FRead: FnOnce() -> Result<Option<Vec<u8>>, AntigravityError>,
    FSave: Fn(&str, &[u8]) -> Result<(), String>,
    FDelete: FnOnce(&str) -> Result<(), String>,
    FProfile: FnOnce(&auth::AntigravityToken) -> Option<AntigravityUserProfile>,
{
    let trimmed_input = raw_credential
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let (token, raw_bytes) = if let Some(input) = trimmed_input {
        normalize_manual_credential(input).ok_or_else(|| {
            "The pasted credential is invalid. Paste a Google refresh token (1//...) or valid Antigravity credential JSON.".to_owned()
        })?
    } else {
        let raw = read_default()
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                "No saved Antigravity sign-in was found in secure storage. Run `agy` to sign in, or paste a refresh token / credential JSON.".to_owned()
            })?;
        let token = extract_token(&raw)
            .ok_or_else(|| AntigravityError::InvalidCredentialData.to_string())?;
        (token, raw)
    };

    let identity = token_identity(&token).ok_or_else(|| {
        "The pasted credential is invalid. Paste a Google refresh token (1//...) or valid Antigravity credential JSON.".to_owned()
    })?;
    let resolved_profile = resolve_profile(&token).unwrap_or_default();
    if resolved_profile.is_identified() {
        store_live_profile(identity.clone(), resolved_profile.clone());
    }
    let records = storage
        .load_provider_account_records(FAMILY)
        .map_err(|_| "Account metadata could not be saved.".to_owned())?;
    if let Some((existing_identity, existing_pid, existing_payload)) =
        records.iter().find(|(known_identity, _, payload)| {
            if known_identity == PRIMARY_CLEARED_IDENTITY {
                return false;
            }
            if known_identity == &identity {
                return true;
            }
            let (_, existing_prof, last_hash) = parse_record_metadata(payload);
            last_hash.as_deref() == Some(identity.as_str())
                || (resolved_profile.is_identified() && existing_prof.matches(&resolved_profile))
        })
    {
        let _ = save_secret(existing_pid, &raw_bytes);
        let (_, mut merged_prof, _) = parse_record_metadata(existing_payload);
        merged_prof.merge_from(&resolved_profile);
        let updated_payload = build_record_payload(
            Some(existing_payload),
            None,
            None,
            &merged_prof,
            Some(&identity),
        );
        let _ = storage.save_provider_account_record(
            FAMILY,
            existing_identity,
            existing_pid,
            &updated_payload,
        );
        return Err(
            "That account is already added. Sign in to another account first or paste different credentials.".to_owned(),
        );
    }

    let provider_id = allocate_account_provider_id(&records, existing_ids, &identity);
    let custom_name = label
        .map(|value| value.trim().chars().take(48).collect::<String>())
        .filter(|value| !value.is_empty());
    let default_display_name = "Antigravity".to_owned();
    let payload_text = build_record_payload(
        None,
        Some(&default_display_name),
        custom_name.as_deref(),
        &resolved_profile,
        Some(&identity),
    );

    save_secret(&provider_id, &raw_bytes)?;
    if let Err(error) = storage
        .save_provider_account_record(FAMILY, &identity, &provider_id, &payload_text)
        .map_err(|_| "Account metadata could not be saved.".to_owned())
    {
        let _ = delete_secret(&provider_id);
        return Err(error);
    }

    let runtime = AntigravityProvider::for_saved_account_with_metadata(
        app_data_dir,
        None,
        provider_id.clone(),
        default_display_name,
        identity.clone(),
        resolved_profile,
        Some(identity),
    )
    .map_err(|error| {
        let _ = storage.delete_provider_account_record(FAMILY, &provider_id);
        let _ = delete_secret(&provider_id);
        error.to_string()
    })?;

    Ok(crate::providers::AddedAccountRuntime {
        provider_id,
        custom_name,
        runtime: Arc::new(runtime),
        pending_record: None,
    })
}

pub fn remove_account(
    storage: &Storage,
    app_data_dir: &Path,
    provider_id: &str,
) -> Result<(), String> {
    remove_account_with_store(
        storage,
        app_data_dir,
        provider_id,
        delete_account_credential,
    )
}

fn remove_account_with_store<FDelete>(
    storage: &Storage,
    app_data_dir: &Path,
    provider_id: &str,
    delete_secret: FDelete,
) -> Result<(), String>
where
    FDelete: FnOnce(&str) -> Result<(), String>,
{
    if !provider_id.starts_with("antigravity@") || !is_account_provider_id(provider_id) {
        return Err("That account cannot be removed.".to_owned());
    }
    delete_secret(provider_id)?;
    AccessTokenCache::new(account_cache_path(app_data_dir, provider_id)).discard();
    storage
        .delete_provider_account_record(FAMILY, provider_id)
        .map_err(|_| "Account metadata could not be removed.".to_owned())?;
    let _ = storage.delete_snapshot(provider_id);
    Ok(())
}

fn has_refresh_source(
    has_credentials: bool,
    local_server_available: impl FnOnce() -> bool,
) -> bool {
    has_credentials || local_server_available()
}

pub(crate) fn probe_live_active_for_family(
    runtimes: &[&AntigravityProvider],
) -> Option<(String, String)> {
    let live_default = read_live_default_credential().ok().flatten();
    let has_live_ide =
        live_ide_email_hash().is_some() || live_default.is_some() || auth::has_local_credentials();
    if !has_live_ide {
        return None;
    }
    let live_default_id = live_default.map(|(_, _, id)| id);
    let mut best: Option<(bool, String, String)> = None;
    for rt in runtimes {
        if !crate::providers::UsageProvider::is_active_account(*rt) {
            continue;
        }
        let Some(identity) = rt.current_identity().or_else(|| live_default_id.clone()) else {
            continue;
        };
        let is_primary = rt.provider_id() == FAMILY;
        let should_take = match &best {
            None => true,
            Some((prev_primary, _, _)) => is_primary && !*prev_primary,
        };
        if should_take {
            best = Some((is_primary, rt.provider_id().to_owned(), identity));
        }
    }
    best.map(|(_, pid, id)| (pid, id))
}

impl crate::providers::UsageProvider for AntigravityProvider {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn definition(&self) -> ProviderDefinition {
        match &self.account {
            AntigravityAccountMode::Default { .. } => definition(),
            AntigravityAccountMode::SavedAccount {
                provider_id,
                display_name,
                ..
            } => definition_for(provider_id, display_name),
        }
    }

    fn slot_epoch(&self) -> u64 {
        self.slot_epoch.load(Ordering::SeqCst)
    }

    fn invalidate_slot(&self) {
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn has_local_credentials(&self) -> bool {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return false;
        }
        match &self.account {
            AntigravityAccountMode::Default { .. } => has_refresh_source(
                auth::has_local_credentials() || has_account_credentials(FAMILY),
                || discover().is_some(),
            ),
            AntigravityAccountMode::SavedAccount { provider_id, .. } => {
                has_account_credentials(provider_id)
            }
        }
    }

    fn cache_identity(&self) -> OwnedCacheIdentity {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return OwnedCacheIdentity::Unscoped;
        }
        match &self.account {
            AntigravityAccountMode::Default { pinned_identity } => pinned_identity
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .map(OwnedCacheIdentity::Resolved)
                .unwrap_or(OwnedCacheIdentity::Unscoped),
            AntigravityAccountMode::SavedAccount { identity, .. } => {
                OwnedCacheIdentity::Resolved(identity.clone())
            }
        }
    }

    fn account_identity(&self) -> Option<String> {
        self.current_identity()
    }

    fn account_label(&self) -> Option<String> {
        self.cached_label
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    fn account_email(&self) -> Option<String> {
        self.current_profile().email.or_else(|| {
            self.cached_email
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
        })
    }

    fn is_active_account(&self) -> bool {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return false;
        }
        if let Some(ide_email_hash) = live_ide_email_hash() {
            if let Some(my_email_hash) = self.current_profile().email_hash {
                return my_email_hash == ide_email_hash;
            }
        }
        if let Some((_, _, live_id)) = read_live_default_credential().ok().flatten() {
            if self.matches_live_id(&live_id) {
                return true;
            }
            return match &self.account {
                AntigravityAccountMode::SavedAccount { .. } => false,
                AntigravityAccountMode::Default { pinned_identity } => {
                    let is_pinned = pinned_identity
                        .lock()
                        .ok()
                        .is_some_and(|guard| guard.is_some());
                    if is_pinned {
                        false
                    } else {
                        !self
                            .other_saved_records()
                            .iter()
                            .any(|(id, _, payload)| record_matches_live_id(id, payload, &live_id))
                    }
                }
            };
        }
        matches!(self.account, AntigravityAccountMode::Default { .. })
            && self.has_local_credentials()
    }

    fn supports_account_names(&self) -> bool {
        true
    }

    fn supports_multi_account_management(&self) -> bool {
        matches!(self.account, AntigravityAccountMode::Default { .. })
    }

    fn is_removable_account(&self) -> bool {
        matches!(self.account, AntigravityAccountMode::SavedAccount { .. })
    }

    fn has_removable_primary_account(&self, storage: &Storage, _app_data_dir: &Path) -> bool {
        if !matches!(self.account, AntigravityAccountMode::Default { .. })
            || self.primary_cleared.load(Ordering::SeqCst)
        {
            return false;
        }
        self.current_identity().is_some()
            || has_account_credentials(FAMILY)
            || storage
                .load_provider_account_records(FAMILY)
                .ok()
                .is_some_and(|records| {
                    records
                        .iter()
                        .any(|(id, pid, _)| pid == FAMILY && id != PRIMARY_CLEARED_IDENTITY)
                })
    }

    fn add_account(
        &self,
        storage: &Storage,
        app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        label: Option<&str>,
        credential: Option<&str>,
    ) -> Result<crate::providers::AddedAccountRuntime, String> {
        if !matches!(self.account, AntigravityAccountMode::Default { .. }) {
            return Err("That provider does not support managing additional accounts.".to_owned());
        }
        let mut added = create_account(storage, app_data_dir, existing_ids, label, credential)?;
        if let Some(self_storage) = &self.storage {
            if let Ok(records) = storage.load_provider_account_records(FAMILY) {
                if let Some((identity, _, payload)) = records
                    .into_iter()
                    .find(|(_, pid, _)| pid == &added.provider_id)
                {
                    let (parsed_name, prof, last_hash) = parse_record_metadata(&payload);
                    if let Ok(rebound) = AntigravityProvider::for_saved_account_with_metadata(
                        app_data_dir,
                        Some(self_storage.clone()),
                        added.provider_id.clone(),
                        parsed_name.unwrap_or_else(|| "Antigravity".to_owned()),
                        identity,
                        prof,
                        last_hash,
                    ) {
                        added.runtime = Arc::new(rebound);
                    }
                }
            }
        }
        Ok(added)
    }

    fn promote_account_from(
        &self,
        source_provider_id: &str,
        _source_identity: Option<&str>,
        source_label: Option<&str>,
        _source_active: bool,
        storage: &Storage,
        app_data_dir: &Path,
    ) -> Result<(), String> {
        let AntigravityAccountMode::Default { pinned_identity } = &self.account else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        let raw = read_account_raw_credential(source_provider_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| {
                "Account credentials could not be read from secure storage.".to_owned()
            })?;
        let old_primary_raw = read_account_raw_credential(FAMILY).ok().flatten();

        save_account_credential(FAMILY, &raw)?;
        let (source_identity, source_payload) =
            match storage.promote_provider_account_record(FAMILY, source_provider_id, FAMILY) {
                Ok(promoted) => promoted,
                Err(_) => {
                    if let Some(old_raw) = old_primary_raw {
                        let _ = save_account_credential(FAMILY, &old_raw);
                    } else {
                        let _ = delete_account_credential(FAMILY);
                    }
                    return Err("Account metadata could not be saved.".to_owned());
                }
            };

        let source_cache =
            AccessTokenCache::new(account_cache_path(app_data_dir, source_provider_id));
        self.access_token_cache.move_from(&source_cache);
        let _ = delete_account_credential(source_provider_id);

        let (_, source_prof, source_last_hash) = parse_record_metadata(&source_payload);
        self.primary_cleared.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = pinned_identity.lock() {
            *guard = Some(source_identity);
        }
        if let Ok(mut guard) = self.profile.lock() {
            *guard = source_prof.clone();
        }
        if let Ok(mut guard) = self.last_matched_token_hash.lock() {
            *guard = source_last_hash;
        }
        if let Ok(mut guard) = self.cached_label.lock() {
            *guard = source_label
                .map(str::to_owned)
                .or_else(|| source_prof.short_email.clone());
        }
        if let Ok(mut guard) = self.cached_email.lock() {
            *guard = source_prof.email;
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn clear_primary_account(&self, storage: &Storage, _app_data_dir: &Path) -> Result<(), String> {
        let AntigravityAccountMode::Default { pinned_identity } = &self.account else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        storage
            .mark_primary_account_cleared(FAMILY, FAMILY, &[])
            .map_err(|_| "Account metadata could not be removed.".to_owned())?;
        let _ = delete_account_credential(FAMILY);
        self.access_token_cache.discard();
        self.primary_cleared.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = pinned_identity.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.profile.lock() {
            *guard = AntigravityUserProfile::default();
        }
        if let Ok(mut guard) = self.last_matched_token_hash.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.cached_label.lock() {
            *guard = None;
        }
        if let Ok(mut guard) = self.cached_email.lock() {
            *guard = None;
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn remove_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        let AntigravityAccountMode::SavedAccount { provider_id, .. } = &self.account else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|err| err.into_inner());
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        remove_account(storage, app_data_dir, provider_id)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, crate::providers::ProviderError> {
        self.refresh_inner().map_err(antigravity_provider_error)
    }

    fn refresh_for_service(&self) -> Result<ProviderRefresh, crate::providers::ProviderError> {
        let (snapshot, identity) = self
            .refresh_with_identity()
            .map_err(antigravity_provider_error)?;
        Ok(ProviderRefresh {
            snapshot,
            cache_identity: identity,
            account: None,
        })
    }
}

fn antigravity_provider_error(error: AntigravityError) -> crate::providers::ProviderError {
    use crate::models::ProviderErrorKind as Kind;

    let kind = match error {
        AntigravityError::NotSignedIn
        | AntigravityError::AuthExpired
        | AntigravityError::InvalidCredentialData
        | AntigravityError::AccountChanged => Kind::Authentication,
        AntigravityError::CredentialStoreUnreadable => Kind::CredentialStorage,
        AntigravityError::Unavailable => Kind::Network,
    };
    crate::providers::ProviderError::from_display(kind, error)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::{Duration, TimeZone, Utc};

    use super::{
        access_token_candidates, auth::AntigravityToken, credential_failure, has_refresh_source,
        should_refresh_access_token, AntigravityError,
    };

    #[test]
    fn keychain_access_token_precedes_a_distinct_cached_token() {
        let now = Utc.with_ymd_and_hms(2026, 7, 18, 12, 0, 0).unwrap();
        let source = AntigravityToken {
            access_token: Some("keychain-access".into()),
            refresh_token: Some("refresh".into()),
            expiry: Some(now + Duration::hours(1)),
        };

        let (candidates, expired) =
            access_token_candidates(&source, Some("cached-access".into()), now);
        assert_eq!(candidates, ["keychain-access", "cached-access"]);
        assert!(!expired);

        let (deduplicated, _) =
            access_token_candidates(&source, Some("keychain-access".into()), now);
        assert_eq!(deduplicated, ["keychain-access"]);
    }

    #[test]
    fn expiring_keychain_tokens_are_skipped_but_count_as_auth_evidence() {
        let now = Utc.with_ymd_and_hms(2026, 7, 18, 12, 0, 0).unwrap();
        let source = AntigravityToken {
            access_token: Some("expiring".into()),
            refresh_token: Some("refresh".into()),
            expiry: Some(now + Duration::seconds(30)),
        };

        let (candidates, expired) = access_token_candidates(&source, None, now);
        assert!(candidates.is_empty());
        assert!(expired);
    }

    #[test]
    fn refresh_and_terminal_error_decisions_preserve_auth_network_distinction() {
        assert!(!should_refresh_access_token(false, true, true));
        assert!(should_refresh_access_token(true, true, true));
        assert!(should_refresh_access_token(false, false, true));
        assert!(!should_refresh_access_token(true, true, false));

        assert!(matches!(
            credential_failure(true, false, true),
            AntigravityError::AuthExpired
        ));
        assert!(matches!(
            credential_failure(false, true, true),
            AntigravityError::Unavailable
        ));
        assert!(matches!(
            credential_failure(false, false, false),
            AntigravityError::NotSignedIn
        ));
    }

    #[test]
    fn running_language_server_is_a_refresh_source_without_credentials() {
        assert!(has_refresh_source(false, || true));
        assert!(!has_refresh_source(false, || false));
    }

    #[test]
    fn credentials_skip_language_server_discovery() {
        let discovery_called = Cell::new(false);

        assert!(has_refresh_source(true, || {
            discovery_called.set(true);
            false
        }));
        assert!(!discovery_called.get());
    }

    #[test]
    fn multi_account_lifecycle_creates_loads_rejects_duplicates_and_removes() {
        use std::{
            collections::{HashMap, HashSet},
            sync::{Arc, Mutex},
        };
        use tempfile::tempdir;

        use crate::storage::Storage;

        let dir = tempdir().unwrap();
        let storage = Storage::open(&dir.path().join("openquota.db")).unwrap();
        let secrets = Arc::new(Mutex::new(HashMap::<String, Vec<u8>>::new()));

        let secrets_save = secrets.clone();
        let secrets_delete = secrets.clone();
        let added = super::create_account_with_store(
            &storage,
            dir.path(),
            &HashSet::new(),
            Some("Work Account"),
            Some("1//0gWorkRefreshToken1234567890"),
            || Ok(None),
            move |id, bytes| {
                secrets_save
                    .lock()
                    .unwrap()
                    .insert(id.to_owned(), bytes.to_vec());
                Ok(())
            },
            move |id| {
                secrets_delete.lock().unwrap().remove(id);
                Ok(())
            },
            |_| {
                super::client::profile_from_claims(
                    Some("sub-work-account"),
                    Some("work@example.com"),
                )
            },
        )
        .unwrap();

        assert!(added.provider_id.starts_with("antigravity@"));
        assert_eq!(added.custom_name.as_deref(), Some("Work Account"));
        assert!(added.runtime.is_removable_account());
        assert!(!added.runtime.supports_multi_account_management());
        assert!(added.runtime.supports_account_names());
        assert!(added.runtime.account_identity().is_some());
        assert_eq!(added.runtime.account_label().as_deref(), Some("work"));
        assert!(secrets.lock().unwrap().contains_key(&added.provider_id));

        // Duplicate credential (even with a rotated refresh token for the same Google sub/email)
        // is rejected cleanly and refreshes the stored secret.
        let secrets_dup = secrets.clone();
        let dup = super::create_account_with_store(
            &storage,
            dir.path(),
            &HashSet::from([added.provider_id.clone()]),
            Some("Duplicate"),
            Some("1//0gRotatedWorkRefreshToken999999"),
            || Ok(None),
            move |id, bytes| {
                secrets_dup
                    .lock()
                    .unwrap()
                    .insert(id.to_owned(), bytes.to_vec());
                Ok(())
            },
            |_| Ok(()),
            |_| {
                super::client::profile_from_claims(
                    Some("sub-work-account"),
                    Some("work@example.com"),
                )
            },
        );
        assert!(dup.is_err());

        // Startup loader restores the saved account runtime.
        let storage_arc = Arc::new(storage);
        let loaded = super::saved_account_runtimes(&storage_arc, dir.path()).unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].definition().id, added.provider_id);

        // Removing deletes secret + metadata cleanly.
        let secrets_rm = secrets.clone();
        super::remove_account_with_store(&storage_arc, dir.path(), &added.provider_id, move |id| {
            secrets_rm.lock().unwrap().remove(id);
            Ok(())
        })
        .unwrap();
        assert!(!secrets.lock().unwrap().contains_key(&added.provider_id));
        assert!(super::saved_account_runtimes(&storage_arc, dir.path())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn matches_live_credential_across_rotated_refresh_tokens_by_google_profile() {
        let personal_profile = super::client::profile_from_claims(
            Some("google-sub-personal"),
            Some("personal@gmail.com"),
        )
        .unwrap();
        let family_profile =
            super::client::profile_from_claims(Some("google-sub-family"), Some("family@gmail.com"))
                .unwrap();

        let personal_payload = super::build_record_payload(
            None,
            Some("Antigravity"),
            Some("个人"),
            &personal_profile,
            Some("old-token-hash-8398"),
        );
        let family_payload = super::build_record_payload(
            None,
            None,
            Some("家庭"),
            &family_profile,
            Some("old-token-hash-286b"),
        );

        let rotated_live_hash = "rotated-live-token-3d52";
        super::store_live_profile(rotated_live_hash.to_owned(), personal_profile.clone());

        assert!(super::record_matches_live_id(
            "old-token-hash-8398",
            &personal_payload,
            rotated_live_hash
        ));
        assert!(!super::record_matches_live_id(
            "old-token-hash-286b",
            &family_payload,
            rotated_live_hash
        ));
    }
}
