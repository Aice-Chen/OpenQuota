pub mod auth;
pub mod client;
pub mod local_usage;
pub mod mapper;
pub mod reset_claim;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use chrono::Utc;
use reqwest::StatusCode;
use serde_json::{json, Value};
use thiserror::Error;

use crate::{
    hashing::sha256_hex,
    models::{
        MetricDefinition, MetricSection, ProviderDefinition, ProviderLink, ProviderSnapshot,
        UsageHistory, UsagePeriodSelection,
    },
    pricing::PricingStore,
    providers::{
        allocate_family_account_id, is_account_provider_id, log_usage::scan_or_cached_usage,
        AddedAccountRuntime, CacheIdentity, UsageProvider,
    },
    storage::Storage,
};

use self::{
    auth::CodexAuthState, client::CodexClient, local_usage::scan_local_usage, mapper::map_usage,
};

const FAMILY: &str = "codex";

pub(crate) fn definition() -> ProviderDefinition {
    definition_for(FAMILY, "Codex")
}

pub(crate) fn definition_for(provider_id: &str, display_name: &str) -> ProviderDefinition {
    let is_default = provider_id == FAMILY;
    let mut metrics = vec![
        MetricDefinition::quota(
            &format!("{provider_id}.session"),
            "Codex · 5h",
            "session",
            false,
            true,
            MetricSection::AlwaysVisible,
            is_default,
            "S",
        ),
        MetricDefinition::quota(
            &format!("{provider_id}.weekly"),
            "Codex · Week",
            "weekly",
            false,
            true,
            MetricSection::AlwaysVisible,
            is_default,
            "W",
        ),
    ];
    if is_default {
        metrics.push(MetricDefinition::trend(&format!("{provider_id}.trend")));
    }
    metrics.extend([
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
        MetricDefinition::value(
            &format!("{provider_id}.rateLimitResets"),
            "Rate Limit Resets",
            "rateLimitResets",
            true,
            MetricSection::OnDemand,
            false,
            "R",
            Some("resets"),
        ),
    ]);
    if is_default {
        metrics.extend([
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
        short_name: "Cx".into(),
        fallback_enabled: is_default,
        dynamic_quotas: true,
        local_usage_source_note: is_default.then(|| "From your Codex logs (estimated)".into()),
        links: vec![
            ProviderLink::new("Status", "https://status.openai.com/"),
            ProviderLink::new("Dashboard", "https://chatgpt.com/codex/settings/usage"),
        ],
        metrics,
    }
}

#[derive(Debug, Error)]
pub enum CodexError {
    #[error("Not logged in. Run `codex` to authenticate.")]
    NotLoggedIn,
    #[error(
        "Subscription usage is unavailable for API-key-only logins. Sign in to Codex with ChatGPT."
    )]
    ApiKeyOnly,
    #[error("Your Codex session expired. Run `codex` to sign in again.")]
    SessionExpired,
    #[error("Codex credentials changed while refreshing. Run `codex` to sign in again.")]
    TokenConflict,
    #[error("Your Codex session was revoked. Run `codex` to sign in again.")]
    TokenRevoked,
    #[error("Your Codex access token expired. Run `codex` to sign in again.")]
    TokenExpired,
    #[error("Codex auth data is invalid. Run `codex` to sign in again.")]
    InvalidAuth,
    #[error("The Codex account changed while usage was refreshing. Refresh again.")]
    AccountChanged,
    #[error("Refreshed Codex credentials could not be saved.")]
    AuthWrite,
    #[error("Codex usage request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("Codex returned an invalid usage response.")]
    InvalidResponse,
    #[error("Could not connect to Codex. Check your internet connection.")]
    ConnectionFailed,
    #[error("Local Codex usage logs could not be processed.")]
    LocalUsage,
    #[error("OpenQuota cache is unavailable.")]
    Storage,
}

impl From<crate::storage::StorageError> for CodexError {
    fn from(_: crate::storage::StorageError) -> Self {
        Self::Storage
    }
}

enum CodexAccountMode {
    Default {
        app_data_dir: Option<PathBuf>,
        pinned_identity: OnceLock<String>,
    },
    SavedAccount {
        provider_id: String,
        display_name: String,
        identity: String,
        auth_path: PathBuf,
    },
}

pub struct CodexProvider {
    mode: CodexAccountMode,
    cached_label: Mutex<Option<String>>,
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    client: CodexClient,
}

impl CodexProvider {
    pub fn new(
        app_data_dir: PathBuf,
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
    ) -> Result<Self, CodexError> {
        let records = storage
            .load_provider_account_records(FAMILY)
            .unwrap_or_default();
        let other_ids = records
            .iter()
            .filter(|(_, provider_id, _)| provider_id != FAMILY)
            .map(|(id, _, _)| id.as_str())
            .collect::<HashSet<_>>();
        let existing_primary = records
            .iter()
            .find(|(_, provider_id, _)| provider_id == FAMILY)
            .map(|(id, _, _)| id.clone());

        let candidates = CodexAuthState::load_candidates().ok();
        let primary_path = primary_auth_path(&app_data_dir);
        let pinned_identity = OnceLock::new();
        let mut initial_label = None;

        if let Some(primary_id) = existing_primary {
            if let Some(live) = candidates.as_ref().and_then(|list| {
                list.iter().find(|s| {
                    s.account_identity()
                        .map(|id| account_identity_key(&id))
                        .as_deref()
                        == Some(primary_id.as_str())
                })
            }) {
                let _ = CodexAuthState::save_saved_file(&primary_path, &live.document);
                initial_label = live.short_email_label();
            } else if let Ok(saved) = CodexAuthState::load_saved_file(&primary_path) {
                initial_label = saved.short_email_label();
            }
            let _ = pinned_identity.set(primary_id);
        } else if let Some(first_valid) = candidates.as_ref().and_then(|list| {
            list.iter().find(|s| {
                s.account_identity()
                    .map(|id| account_identity_key(&id))
                    .is_some_and(|key| !other_ids.contains(key.as_str()))
            })
        }) {
            if let Some(identity) = first_valid
                .account_identity()
                .map(|id| account_identity_key(&id))
            {
                let _ = crate::providers::remember_default_account(&storage, FAMILY, &identity);
                let _ = CodexAuthState::save_saved_file(&primary_path, &first_valid.document);
                initial_label = first_valid.short_email_label();
                let _ = pinned_identity.set(identity);
            }
        }

        Ok(Self {
            mode: CodexAccountMode::Default {
                app_data_dir: Some(app_data_dir),
                pinned_identity,
            },
            cached_label: Mutex::new(initial_label),
            storage,
            pricing,
            client: CodexClient::new()?,
        })
    }

    pub fn for_saved_account(
        app_data_dir: &Path,
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        provider_id: String,
        display_name: String,
        identity: String,
    ) -> Result<Self, CodexError> {
        let auth_path = saved_auth_path(app_data_dir, &provider_id);
        let initial_label = CodexAuthState::load_saved_file(&auth_path)
            .ok()
            .and_then(|state| state.short_email_label());
        Ok(Self {
            mode: CodexAccountMode::SavedAccount {
                provider_id,
                display_name,
                identity,
                auth_path,
            },
            cached_label: Mutex::new(initial_label),
            storage,
            pricing,
            client: CodexClient::new()?,
        })
    }

    fn provider_id(&self) -> &str {
        match &self.mode {
            CodexAccountMode::Default { .. } => FAMILY,
            CodexAccountMode::SavedAccount { provider_id, .. } => provider_id.as_str(),
        }
    }

    pub fn refresh(&self) -> Result<ProviderSnapshot, CodexError> {
        self.refresh_with_identity().map(|(snapshot, _)| snapshot)
    }

    fn other_saved_records(&self) -> Vec<(String, String)> {
        self.storage
            .load_provider_account_records(FAMILY)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, provider_id, _)| provider_id != FAMILY)
            .map(|(identity, provider_id, _)| (identity, provider_id))
            .collect()
    }

    fn refresh_with_identity(&self) -> Result<(ProviderSnapshot, Option<String>), CodexError> {
        let now = Utc::now();
        match &self.mode {
            CodexAccountMode::Default {
                app_data_dir,
                pinned_identity,
            } => {
                let other_records = self.other_saved_records();
                let other_ids = other_records
                    .iter()
                    .map(|(id, _)| id.as_str())
                    .collect::<HashSet<_>>();
                let candidates = CodexAuthState::load_candidates().ok().unwrap_or_default();
                crate::app_debug!(
                    "auth:codex",
                    "credential candidates loaded ({})",
                    candidates.len()
                );

                if let Some(expected_id) = pinned_identity.get() {
                    if let Some(mut live_match) = candidates.into_iter().find(|s| {
                        s.account_identity()
                            .map(|id| account_identity_key(&id))
                            .as_deref()
                            == Some(expected_id.as_str())
                    }) {
                        let snapshot =
                            self.refresh_candidate(&mut live_match, now, Some(expected_id), true)?;
                        if let Some(dir) = app_data_dir {
                            let _ = CodexAuthState::save_saved_file(
                                &primary_auth_path(dir),
                                &live_match.document,
                            );
                        }
                        if let Ok(mut label) = self.cached_label.lock() {
                            *label = live_match.short_email_label();
                        }
                        return Ok((snapshot, Some(expected_id.clone())));
                    }

                    if let Some(dir) = app_data_dir {
                        let primary_path = primary_auth_path(dir);
                        if primary_path.is_file() {
                            let mut saved_auth = CodexAuthState::load_saved_file(&primary_path)?;
                            let snapshot =
                                self.refresh_candidate(&mut saved_auth, now, None, true)?;
                            if let Ok(mut label) = self.cached_label.lock() {
                                if let Some(email_label) = saved_auth.short_email_label() {
                                    *label = Some(email_label);
                                }
                            }
                            return Ok((snapshot, Some(expected_id.clone())));
                        }
                    }

                    if let Some(cached) = self
                        .storage
                        .load_snapshot_for_identity(FAMILY, CacheIdentity::Resolved(expected_id))
                        .ok()
                        .flatten()
                        .or_else(|| {
                            self.storage
                                .load_snapshot_for_identity(FAMILY, CacheIdentity::Unscoped)
                                .ok()
                                .flatten()
                        })
                    {
                        return Ok((cached, Some(expected_id.clone())));
                    }
                    return Err(CodexError::NotLoggedIn);
                }

                let mut last_auth_error = None;
                let mut saw_sibling_only = false;
                for mut auth in candidates {
                    let identity = auth
                        .account_identity()
                        .map(|identity| account_identity_key(&identity));
                    if identity.as_deref().is_some_and(|id| other_ids.contains(id)) {
                        saw_sibling_only = true;
                        continue;
                    }
                    match self.refresh_candidate(&mut auth, now, identity.as_deref(), true) {
                        Ok(snapshot) => {
                            if let Some(id) = &identity {
                                let _ = crate::providers::remember_default_account(
                                    &self.storage,
                                    FAMILY,
                                    id,
                                );
                                let _ = pinned_identity.set(id.clone());
                            }
                            if let Some(dir) = app_data_dir {
                                let _ = CodexAuthState::save_saved_file(
                                    &primary_auth_path(dir),
                                    &auth.document,
                                );
                            }
                            if let Ok(mut label) = self.cached_label.lock() {
                                *label = auth.short_email_label();
                            }
                            return Ok((snapshot, identity));
                        }
                        Err(
                            error @ (CodexError::SessionExpired
                            | CodexError::TokenConflict
                            | CodexError::TokenRevoked
                            | CodexError::TokenExpired),
                        ) => last_auth_error = Some(error),
                        Err(error) => return Err(error),
                    }
                }
                if saw_sibling_only {
                    if let Ok(Some(cached)) = self
                        .storage
                        .load_snapshot_for_identity(FAMILY, CacheIdentity::Unscoped)
                    {
                        return Ok((cached, None));
                    }
                }
                Err(last_auth_error.unwrap_or(CodexError::NotLoggedIn))
            }
            CodexAccountMode::SavedAccount {
                identity,
                auth_path,
                ..
            } => {
                if let Some(mut live_match) = CodexAuthState::load_candidates()
                    .ok()
                    .into_iter()
                    .flatten()
                    .find(|s| {
                        s.account_identity()
                            .map(|id| account_identity_key(&id))
                            .as_deref()
                            == Some(identity.as_str())
                    })
                {
                    let _ = CodexAuthState::save_saved_file(auth_path, &live_match.document);
                    let snapshot =
                        self.refresh_candidate(&mut live_match, now, Some(identity), false)?;
                    if let Ok(mut label) = self.cached_label.lock() {
                        if let Some(email_label) = live_match.short_email_label() {
                            *label = Some(email_label);
                        }
                    }
                    return Ok((snapshot, Some(identity.clone())));
                }
                let mut auth = CodexAuthState::load_saved_file(auth_path)?;
                let snapshot = self.refresh_candidate(&mut auth, now, None, false)?;
                if let Ok(mut label) = self.cached_label.lock() {
                    if let Some(email_label) = auth.short_email_label() {
                        *label = Some(email_label);
                    }
                }
                Ok((snapshot, Some(identity.clone())))
            }
        }
    }

    fn ensure_candidate_identity(
        auth: &CodexAuthState,
        expected: Option<&str>,
    ) -> Result<(), CodexError> {
        let Some(expected) = expected else {
            return Ok(());
        };
        let observed = auth
            .account_identity()
            .map(|identity| account_identity_key(&identity));
        validate_account_identity(Some(expected), observed.as_deref())
    }

    fn ensure_candidate_source_current(
        auth: &CodexAuthState,
        expected: Option<&str>,
    ) -> Result<(), CodexError> {
        let Some(expected) = expected else {
            return Ok(());
        };
        let current = auth.reload().map_err(|_| CodexError::AccountChanged)?;
        Self::ensure_candidate_identity(&current, Some(expected))
    }

    fn refresh_candidate(
        &self,
        auth: &mut CodexAuthState,
        now: chrono::DateTime<Utc>,
        account_identity: Option<&str>,
        include_local_usage: bool,
    ) -> Result<ProviderSnapshot, CodexError> {
        let mut warnings = Vec::new();

        Self::ensure_candidate_identity(auth, account_identity)?;

        if auth.needs_refresh(now) {
            if let Ok(live) = auth.reload() {
                Self::ensure_candidate_identity(&live, account_identity)?;
                *auth = live;
            }
        }
        if auth.needs_refresh(now) {
            self.refresh_access_token(auth, now, &mut warnings)?;
            Self::ensure_candidate_identity(auth, account_identity)?;
        }

        let mut response = self
            .client
            .fetch_usage(&auth.access_token, auth.account_id.as_deref())?;
        if matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            self.refresh_access_token(auth, now, &mut warnings)?;
            Self::ensure_candidate_identity(auth, account_identity)?;
            response = self
                .client
                .fetch_usage(&auth.access_token, auth.account_id.as_deref())?;
        }
        let reset_credits = if response.status.is_success() {
            self.client
                .fetch_reset_credits(&auth.access_token, auth.account_id.as_deref())
                .ok()
        } else {
            None
        };
        let mapped = map_usage(&response, reset_credits.as_ref(), now)?;
        let usage = if include_local_usage {
            let pricing = self.pricing.current();
            scan_or_cached_usage(
                &self.storage,
                self.provider_id(),
                account_identity
                    .map(CacheIdentity::Resolved)
                    .unwrap_or(CacheIdentity::Unresolved),
                "Codex",
                || scan_local_usage(&self.storage, now, &pricing),
                &mut warnings,
            )
        } else {
            UsageHistory::default()
        };
        Self::ensure_candidate_source_current(auth, account_identity)?;
        Ok(ProviderSnapshot {
            provider_id: self.provider_id().into(),
            plan: mapped.plan,
            quotas: mapped.quotas,
            value_metrics: mapped.value_metrics,
            status_metrics: Vec::new(),
            notices: Vec::new(),
            usage,
            warnings,
            refreshed_at: now,
        })
    }

    fn refresh_access_token(
        &self,
        auth: &mut CodexAuthState,
        now: chrono::DateTime<Utc>,
        warnings: &mut Vec<String>,
    ) -> Result<(), CodexError> {
        let refresh_token = auth
            .refresh_token
            .as_deref()
            .filter(|value| !value.is_empty())
            .ok_or(CodexError::TokenExpired)?;
        let refreshed = self.client.refresh_token(refresh_token)?;
        if let Err(error) = auth.update_and_save_if_current(
            refreshed.access_token,
            refreshed.refresh_token,
            refreshed.id_token,
            now,
        ) {
            if matches!(error, CodexError::AccountChanged)
                && matches!(self.mode, CodexAccountMode::Default { .. })
            {
                return Err(error);
            }
            crate::app_error!(
                "auth:codex",
                "failed to persist rotated credentials; using them for this session only"
            );
            warnings.push(
                "The refreshed Codex login is active for this session but could not be saved."
                    .into(),
            );
        }
        Ok(())
    }
}

fn primary_auth_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir
        .join(FAMILY)
        .join("accounts")
        .join("auth_primary.json")
}

fn live_codex_identity() -> Option<String> {
    CodexAuthState::load_candidates()
        .ok()?
        .into_iter()
        .find_map(|state| state.account_identity())
        .map(|id| account_identity_key(&id))
}

fn saved_auth_path(app_data_dir: &Path, provider_id: &str) -> PathBuf {
    let suffix = provider_id
        .split_once('@')
        .map(|(_, suffix)| suffix)
        .unwrap_or(provider_id);
    app_data_dir
        .join(FAMILY)
        .join("accounts")
        .join(format!("auth_{suffix}.json"))
}

fn document_identity(document: &Value) -> Option<String> {
    let temp_state = CodexAuthState::parse_manual_credential(&document.to_string())?;
    let raw = temp_state
        .pointer("/tokens/account_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .or_else(|| {
            temp_state
                .pointer("/tokens/refresh_token")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .or_else(|| {
            temp_state
                .pointer("/tokens/access_token")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })?;
    Some(account_identity_key(&raw))
}

pub fn saved_account_runtimes(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    app_data_dir: &Path,
) -> Result<Vec<Arc<dyn UsageProvider>>, CodexError> {
    let records = match storage.load_provider_account_records(FAMILY) {
        Ok(records) => records,
        Err(error) => {
            crate::app_warn!(
                "config",
                "saved Codex account records could not be loaded: {error}"
            );
            return Ok(Vec::new());
        }
    };
    let mut runtimes = Vec::new();
    for (identity, provider_id, payload) in records {
        if !provider_id.starts_with("codex@") || !is_account_provider_id(&provider_id) {
            continue;
        }
        let auth_path = saved_auth_path(app_data_dir, &provider_id);
        if !auth_path.is_file() {
            continue;
        }
        let display_name = serde_json::from_str::<Value>(&payload)
            .ok()
            .and_then(|value| {
                value
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| "Codex".to_owned());
        let provider = CodexProvider::for_saved_account(
            app_data_dir,
            storage.clone(),
            pricing.clone(),
            provider_id,
            display_name,
            identity,
        )?;
        runtimes.push(Arc::new(provider) as Arc<dyn UsageProvider>);
    }
    Ok(runtimes)
}

fn create_account(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    app_data_dir: &Path,
    existing_ids: &HashSet<String>,
    label: Option<&str>,
    raw_credential: Option<&str>,
) -> Result<AddedAccountRuntime, String> {
    let trimmed_input = raw_credential.map(str::trim).filter(|s| !s.is_empty());
    let document = if let Some(input) = trimmed_input {
        CodexAuthState::parse_manual_credential(input).ok_or_else(|| {
            "The pasted credential is invalid. Paste a Codex auth.json payload or OAuth refresh token.".to_owned()
        })?
    } else {
        let candidates = CodexAuthState::load_candidates().map_err(|e| e.to_string())?;
        candidates
            .into_iter()
            .next()
            .map(|c| c.document)
            .ok_or_else(|| CodexError::NotLoggedIn.to_string())?
    };

    let identity = document_identity(&document).ok_or_else(|| {
        "The pasted credential is invalid. Paste a Codex auth.json payload or OAuth refresh token."
            .to_owned()
    })?;
    let records = storage
        .load_provider_account_records(FAMILY)
        .map_err(|_| "Account metadata could not be saved.".to_owned())?;
    if records.iter().any(|(known_identity, provider_id, _)| {
        known_identity == &identity
            && (is_account_provider_id(provider_id)
                || (provider_id == FAMILY && primary_auth_path(app_data_dir).is_file()))
    }) {
        return Err(
            "That account is already added. Sign in to another account first or paste different credentials."
                .to_owned(),
        );
    }

    let provider_id = allocate_family_account_id(FAMILY, &records, existing_ids, &identity);
    let custom_name = label
        .map(|value| value.trim().chars().take(48).collect::<String>())
        .filter(|value| !value.is_empty());
    let default_display_name = "Codex".to_owned();
    let payload = match &custom_name {
        Some(name) => json!({
            "displayName": default_display_name,
            "customName": name,
        }),
        None => json!({
            "displayName": default_display_name,
        }),
    };
    let payload_text = serde_json::to_string(&payload)
        .map_err(|_| "Account metadata could not be saved.".to_owned())?;

    let auth_path = saved_auth_path(app_data_dir, &provider_id);
    CodexAuthState::save_saved_file(&auth_path, &document)
        .map_err(|_| "Account credentials could not be saved.".to_owned())?;

    if let Err(error) = storage
        .save_provider_account_record(FAMILY, &identity, &provider_id, &payload_text)
        .map_err(|_| "Account metadata could not be saved.".to_owned())
    {
        let _ = fs::remove_file(&auth_path);
        return Err(error);
    }

    let runtime = CodexProvider::for_saved_account(
        app_data_dir,
        storage.clone(),
        pricing,
        provider_id.clone(),
        default_display_name,
        identity,
    )
    .map_err(|error| {
        let _ = storage.delete_provider_account_record(FAMILY, &provider_id);
        let _ = fs::remove_file(&auth_path);
        error.to_string()
    })?;

    Ok(AddedAccountRuntime {
        provider_id,
        custom_name,
        runtime: Arc::new(runtime),
    })
}

fn remove_saved_account(
    storage: &Storage,
    app_data_dir: &Path,
    provider_id: &str,
) -> Result<(), String> {
    if !provider_id.starts_with("codex@") || !is_account_provider_id(provider_id) {
        return Err("That account cannot be removed.".to_owned());
    }
    let _ = fs::remove_file(saved_auth_path(app_data_dir, provider_id));
    storage
        .delete_provider_account_record(FAMILY, provider_id)
        .map_err(|_| "Account metadata could not be removed.".to_owned())?;
    let _ = storage.delete_snapshot(provider_id);
    Ok(())
}

fn account_identity_key(identity: &str) -> String {
    sha256_hex(identity.as_bytes())
}

fn validate_account_identity(
    expected: Option<&str>,
    observed: Option<&str>,
) -> Result<(), CodexError> {
    (expected == observed)
        .then_some(())
        .ok_or(CodexError::AccountChanged)
}

fn provider_error(error: CodexError) -> crate::providers::ProviderError {
    use crate::models::ProviderErrorKind as Kind;

    let kind = match error {
        CodexError::NotLoggedIn
        | CodexError::SessionExpired
        | CodexError::TokenConflict
        | CodexError::TokenRevoked
        | CodexError::TokenExpired
        | CodexError::InvalidAuth
        | CodexError::AccountChanged => Kind::Authentication,
        CodexError::ApiKeyOnly => Kind::Permission,
        CodexError::AuthWrite => Kind::CredentialStorage,
        CodexError::RequestFailed(429) => Kind::RateLimited,
        CodexError::RequestFailed(_) | CodexError::ConnectionFailed => Kind::Network,
        CodexError::InvalidResponse => Kind::InvalidResponse,
        CodexError::LocalUsage => Kind::LocalData,
        CodexError::Storage => Kind::Storage,
    };
    crate::providers::ProviderError::from_display(kind, error)
}

impl UsageProvider for CodexProvider {
    fn definition(&self) -> ProviderDefinition {
        match &self.mode {
            CodexAccountMode::Default { .. } => definition(),
            CodexAccountMode::SavedAccount {
                provider_id,
                display_name,
                ..
            } => definition_for(provider_id, display_name),
        }
    }

    fn has_local_credentials(&self) -> bool {
        match &self.mode {
            CodexAccountMode::Default { app_data_dir, .. } => {
                CodexAuthState::has_local_credentials()
                    || app_data_dir.as_deref().is_some_and(|dir| {
                        CodexAuthState::has_saved_file_credentials(&primary_auth_path(dir))
                    })
            }
            CodexAccountMode::SavedAccount { auth_path, .. } => {
                CodexAuthState::has_saved_file_credentials(auth_path)
            }
        }
    }

    fn cache_identity(&self) -> CacheIdentity<'_> {
        match &self.mode {
            CodexAccountMode::Default {
                pinned_identity, ..
            } => pinned_identity
                .get()
                .map(|id| CacheIdentity::Resolved(id.as_str()))
                .unwrap_or(CacheIdentity::Unresolved),
            CodexAccountMode::SavedAccount { identity, .. } => {
                CacheIdentity::Resolved(identity.as_str())
            }
        }
    }

    fn supports_account_names(&self) -> bool {
        true
    }

    fn supports_multi_account_management(&self) -> bool {
        matches!(self.mode, CodexAccountMode::Default { .. })
    }

    fn is_removable_account(&self) -> bool {
        matches!(self.mode, CodexAccountMode::SavedAccount { .. })
    }

    fn account_identity(&self) -> Option<&str> {
        match &self.mode {
            CodexAccountMode::Default {
                pinned_identity, ..
            } => pinned_identity.get().map(String::as_str),
            CodexAccountMode::SavedAccount { identity, .. } => Some(identity.as_str()),
        }
    }

    fn account_label(&self) -> Option<String> {
        self.cached_label.lock().ok().and_then(|g| g.clone())
    }

    fn is_active_account(&self) -> bool {
        if let Some(live_id) = live_codex_identity() {
            return match &self.mode {
                CodexAccountMode::SavedAccount { identity, .. } => live_id == *identity,
                CodexAccountMode::Default {
                    pinned_identity, ..
                } => {
                    if let Some(pinned_id) = pinned_identity.get() {
                        live_id == *pinned_id
                    } else {
                        !self
                            .other_saved_records()
                            .iter()
                            .any(|(other_id, _)| other_id == &live_id)
                    }
                }
            };
        }
        matches!(self.mode, CodexAccountMode::Default { .. })
    }

    fn add_account(
        &self,
        _storage: &Storage,
        app_data_dir: &Path,
        existing_ids: &HashSet<String>,
        label: Option<&str>,
        credential: Option<&str>,
    ) -> Result<AddedAccountRuntime, String> {
        if !matches!(self.mode, CodexAccountMode::Default { .. }) {
            return Err("That provider does not support managing additional accounts.".to_owned());
        }
        create_account(
            self.storage.clone(),
            self.pricing.clone(),
            app_data_dir,
            existing_ids,
            label,
            credential,
        )
    }

    fn remove_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        let CodexAccountMode::SavedAccount { provider_id, .. } = &self.mode else {
            return Err("That account cannot be removed.".to_owned());
        };
        remove_saved_account(storage, app_data_dir, provider_id)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, crate::providers::ProviderError> {
        CodexProvider::refresh(self).map_err(provider_error)
    }

    fn refresh_for_service(
        &self,
    ) -> Result<crate::providers::ProviderRefresh, crate::providers::ProviderError> {
        let (snapshot, identity) = self.refresh_with_identity().map_err(provider_error)?;
        Ok(crate::providers::ProviderRefresh {
            snapshot,
            cache_identity: identity,
            account: None,
        })
    }
}

#[cfg(test)]
mod account_tests {
    use std::sync::{Arc, Mutex};

    use tempfile::tempdir;

    use super::{
        validate_account_identity, CodexAccountMode, CodexClient, CodexError, CodexProvider,
    };
    use crate::{
        pricing::PricingStore,
        providers::{CacheIdentity, UsageProvider},
        storage::Storage,
    };

    #[test]
    fn pinned_account_rejects_a_different_or_unreadable_login() {
        assert!(validate_account_identity(Some("account-a"), Some("account-a")).is_ok());
        assert!(matches!(
            validate_account_identity(Some("account-a"), Some("account-b")),
            Err(CodexError::AccountChanged)
        ));
        assert!(matches!(
            validate_account_identity(Some("account-a"), None),
            Err(CodexError::AccountChanged)
        ));
        assert!(matches!(
            validate_account_identity(None, Some("account-b")),
            Err(CodexError::AccountChanged)
        ));
        assert!(validate_account_identity(None, None).is_ok());
    }

    #[test]
    fn cache_identity_tracks_the_launch_resolved_account() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());
        let pinned = std::sync::OnceLock::new();
        let _ = pinned.set("account-a".into());
        let provider = CodexProvider {
            mode: CodexAccountMode::Default {
                app_data_dir: None,
                pinned_identity: pinned,
            },
            cached_label: Mutex::new(None),
            storage: storage.clone(),
            pricing: pricing.clone(),
            client: CodexClient::new().unwrap(),
        };
        let unresolved = CodexProvider {
            mode: CodexAccountMode::Default {
                app_data_dir: None,
                pinned_identity: std::sync::OnceLock::new(),
            },
            cached_label: Mutex::new(None),
            storage,
            pricing,
            client: CodexClient::new().unwrap(),
        };

        assert_eq!(
            UsageProvider::cache_identity(&provider),
            CacheIdentity::Resolved("account-a")
        );
        assert_eq!(
            UsageProvider::cache_identity(&unresolved),
            CacheIdentity::Unresolved
        );
    }
}
