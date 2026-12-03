pub mod auth;
pub mod client;
pub mod local_usage;
pub mod mapper;
pub mod reset_claim;

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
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
        AddedAccountRuntime, CacheIdentity, OwnedCacheIdentity, UsageProvider,
    },
    storage::{Storage, PRIMARY_CLEARED_IDENTITY},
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
        pinned_identity: Mutex<Option<String>>,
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
    slot_lock: Mutex<()>,
    primary_cleared: AtomicBool,
    slot_epoch: AtomicU64,
    cached_label: Mutex<Option<String>>,
    cached_email: Mutex<Option<String>>,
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
            .filter(|(id, provider_id, _)| provider_id != FAMILY && id != PRIMARY_CLEARED_IDENTITY)
            .map(|(id, _, _)| id.as_str())
            .collect::<HashSet<_>>();
        let existing_primary = records
            .iter()
            .find(|(_, provider_id, _)| provider_id == FAMILY)
            .map(|(id, _, _)| id.clone());

        let candidates = CodexAuthState::load_candidates().ok();
        let primary_path = primary_auth_path(&app_data_dir);
        let mut initial_pinned = None;
        let mut initial_cleared = false;
        let mut initial_label = None;
        let mut initial_email = None;

        if let Some(primary_id) = existing_primary {
            if primary_id == PRIMARY_CLEARED_IDENTITY {
                initial_cleared = true;
            } else {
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
                    initial_email = live.full_email();
                } else if let Ok(saved) = CodexAuthState::load_saved_file(&primary_path) {
                    initial_label = saved.short_email_label();
                    initial_email = saved.full_email();
                }
                initial_pinned = Some(primary_id);
            }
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
                initial_email = first_valid.full_email();
                initial_pinned = Some(identity);
            }
        }

        Ok(Self {
            mode: CodexAccountMode::Default {
                app_data_dir: Some(app_data_dir),
                pinned_identity: Mutex::new(initial_pinned),
            },
            slot_lock: Mutex::new(()),
            primary_cleared: AtomicBool::new(initial_cleared),
            slot_epoch: AtomicU64::new(1),
            cached_label: Mutex::new(initial_label),
            cached_email: Mutex::new(initial_email),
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
        let saved_state = CodexAuthState::load_saved_file(&auth_path).ok();
        let initial_label = saved_state
            .as_ref()
            .and_then(|state| state.short_email_label());
        let initial_email = saved_state.as_ref().and_then(|state| state.full_email());
        Ok(Self {
            mode: CodexAccountMode::SavedAccount {
                provider_id,
                display_name,
                identity,
                auth_path,
            },
            slot_lock: Mutex::new(()),
            primary_cleared: AtomicBool::new(false),
            slot_epoch: AtomicU64::new(1),
            cached_label: Mutex::new(initial_label),
            cached_email: Mutex::new(initial_email),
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
            .filter(|(id, provider_id, _)| provider_id != FAMILY && id != PRIMARY_CLEARED_IDENTITY)
            .map(|(identity, provider_id, _)| (identity, provider_id))
            .collect()
    }

    fn ensure_epoch(&self, expected_epoch: u64) -> Result<(), CodexError> {
        (self.slot_epoch.load(Ordering::SeqCst) == expected_epoch)
            .then_some(())
            .ok_or(CodexError::AccountChanged)
    }

    fn refresh_with_identity(&self) -> Result<(ProviderSnapshot, Option<String>), CodexError> {
        let start_epoch = self.slot_epoch.load(Ordering::SeqCst);
        if self.primary_cleared.load(Ordering::SeqCst) {
            return Err(CodexError::NotLoggedIn);
        }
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

                let current_pinned = pinned_identity.lock().ok().and_then(|g| g.clone());
                if let Some(expected_id) = current_pinned.as_deref() {
                    if let Some(mut live_match) = candidates.into_iter().find(|s| {
                        s.account_identity()
                            .map(|id| account_identity_key(&id))
                            .as_deref()
                            == Some(expected_id)
                    }) {
                        let snapshot =
                            self.refresh_candidate(&mut live_match, now, Some(expected_id), true)?;
                        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                        self.ensure_epoch(start_epoch)?;
                        if let Some(dir) = app_data_dir {
                            let _ = CodexAuthState::save_saved_file(
                                &primary_auth_path(dir),
                                &live_match.document,
                            );
                        }
                        if let Ok(mut label) = self.cached_label.lock() {
                            *label = live_match.short_email_label();
                        }
                        if let Ok(mut email) = self.cached_email.lock() {
                            *email = live_match.full_email();
                        }
                        return Ok((snapshot, Some(expected_id.to_owned())));
                    }

                    if let Some(dir) = app_data_dir {
                        let primary_path = primary_auth_path(dir);
                        if primary_path.is_file() {
                            let mut saved_auth = CodexAuthState::load_saved_file(&primary_path)?;
                            let candidate_expected = saved_auth
                                .account_identity()
                                .is_some()
                                .then_some(expected_id);
                            let snapshot = self.refresh_candidate(
                                &mut saved_auth,
                                now,
                                candidate_expected,
                                true,
                            )?;
                            let _slot_guard =
                                self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                            self.ensure_epoch(start_epoch)?;
                            if let Ok(mut label) = self.cached_label.lock() {
                                if let Some(email_label) = saved_auth.short_email_label() {
                                    *label = Some(email_label);
                                }
                            }
                            if let Ok(mut email) = self.cached_email.lock() {
                                if let Some(full_email) = saved_auth.full_email() {
                                    *email = Some(full_email);
                                }
                            }
                            return Ok((snapshot, Some(expected_id.to_owned())));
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
                        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                        self.ensure_epoch(start_epoch)?;
                        return Ok((cached, Some(expected_id.to_owned())));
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
                            let _slot_guard =
                                self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                            self.ensure_epoch(start_epoch)?;
                            if let Some(id) = &identity {
                                let _ = crate::providers::remember_default_account(
                                    &self.storage,
                                    FAMILY,
                                    id,
                                );
                                if let Ok(mut guard) = pinned_identity.lock() {
                                    *guard = Some(id.clone());
                                }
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
                            if let Ok(mut email) = self.cached_email.lock() {
                                *email = auth.full_email();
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
                    let snapshot =
                        self.refresh_candidate(&mut live_match, now, Some(identity), false)?;
                    let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                    self.ensure_epoch(start_epoch)?;
                    let _ = CodexAuthState::save_saved_file(auth_path, &live_match.document);
                    if let Ok(mut label) = self.cached_label.lock() {
                        if let Some(email_label) = live_match.short_email_label() {
                            *label = Some(email_label);
                        }
                    }
                    if let Ok(mut email) = self.cached_email.lock() {
                        if let Some(full_email) = live_match.full_email() {
                            *email = Some(full_email);
                        }
                    }
                    return Ok((snapshot, Some(identity.clone())));
                }
                let mut auth = CodexAuthState::load_saved_file(auth_path)?;
                let candidate_expected = auth
                    .account_identity()
                    .is_some()
                    .then_some(identity.as_str());
                let snapshot = self.refresh_candidate(&mut auth, now, candidate_expected, false)?;
                let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
                self.ensure_epoch(start_epoch)?;
                if let Ok(mut label) = self.cached_label.lock() {
                    if let Some(email_label) = auth.short_email_label() {
                        *label = Some(email_label);
                    }
                }
                if let Ok(mut email) = self.cached_email.lock() {
                    if let Some(full_email) = auth.full_email() {
                        *email = Some(full_email);
                    }
                }
                Ok((snapshot, Some(identity.clone())))
            }
        }
    }

    pub(crate) fn load_reset_claim_candidates(&self) -> Result<Vec<CodexAuthState>, CodexError> {
        let live_candidates = CodexAuthState::load_candidates().ok().unwrap_or_default();
        self.load_reset_claim_candidates_with(live_candidates)
    }

    fn load_reset_claim_candidates_with(
        &self,
        live_candidates: Vec<CodexAuthState>,
    ) -> Result<Vec<CodexAuthState>, CodexError> {
        let start_epoch = self.slot_epoch.load(Ordering::SeqCst);
        if self.primary_cleared.load(Ordering::SeqCst) {
            return Err(CodexError::NotLoggedIn);
        }
        let now = Utc::now();
        let mut out = Vec::new();
        let mut last_error: Option<CodexError> = None;
        match &self.mode {
            CodexAccountMode::Default {
                app_data_dir,
                pinned_identity,
            } => {
                let current_pinned = pinned_identity.lock().ok().and_then(|g| g.clone());
                if let Some(expected_id) = current_pinned.as_deref() {
                    for mut candidate in live_candidates {
                        if candidate
                            .account_identity()
                            .map(|id| account_identity_key(&id))
                            .as_deref()
                            == Some(expected_id)
                        {
                            if candidate.needs_refresh(now) {
                                match self.refresh_access_token(
                                    &mut candidate,
                                    now,
                                    &mut Vec::new(),
                                ) {
                                    Ok(()) => {
                                        self.ensure_epoch(start_epoch)?;
                                        Self::ensure_candidate_identity(
                                            &candidate,
                                            Some(expected_id),
                                        )?;
                                    }
                                    Err(CodexError::AccountChanged) => {
                                        return Err(CodexError::AccountChanged);
                                    }
                                    Err(err) => {
                                        self.ensure_epoch(start_epoch)?;
                                        last_error = Some(err);
                                        continue;
                                    }
                                }
                            }
                            if !candidate.access_token.trim().is_empty() {
                                out.push(candidate);
                            }
                        }
                    }
                    if let Some(dir) = app_data_dir {
                        let primary_path = primary_auth_path(dir);
                        if primary_path.is_file() {
                            if let Ok(mut saved) = CodexAuthState::load_saved_file(&primary_path) {
                                let candidate_expected =
                                    saved.account_identity().is_some().then_some(expected_id);
                                Self::ensure_candidate_identity(&saved, candidate_expected)?;
                                if saved.needs_refresh(now) {
                                    if out.is_empty() {
                                        match self.refresh_access_token(
                                            &mut saved,
                                            now,
                                            &mut Vec::new(),
                                        ) {
                                            Ok(()) => {
                                                self.ensure_epoch(start_epoch)?;
                                                if !primary_path.is_file() {
                                                    return Err(CodexError::AccountChanged);
                                                }
                                                Self::ensure_candidate_identity(
                                                    &saved,
                                                    candidate_expected,
                                                )?;
                                                if !saved.access_token.trim().is_empty() {
                                                    out.push(saved);
                                                }
                                            }
                                            Err(CodexError::AccountChanged) => {
                                                return Err(CodexError::AccountChanged);
                                            }
                                            Err(err) => {
                                                self.ensure_epoch(start_epoch)?;
                                                last_error = Some(err);
                                            }
                                        }
                                    }
                                } else if !saved.access_token.trim().is_empty() {
                                    out.push(saved);
                                }
                            }
                        }
                    }
                } else {
                    let other_records = self.other_saved_records();
                    let other_ids = other_records
                        .iter()
                        .map(|(id, _)| id.as_str())
                        .collect::<HashSet<_>>();
                    for mut candidate in live_candidates {
                        let key = candidate
                            .account_identity()
                            .map(|id| account_identity_key(&id));
                        if key.as_deref().is_some_and(|id| other_ids.contains(id)) {
                            continue;
                        }
                        if candidate.needs_refresh(now) {
                            match self.refresh_access_token(&mut candidate, now, &mut Vec::new()) {
                                Ok(()) => {
                                    self.ensure_epoch(start_epoch)?;
                                    Self::ensure_candidate_identity(&candidate, key.as_deref())?;
                                }
                                Err(CodexError::AccountChanged) => {
                                    return Err(CodexError::AccountChanged);
                                }
                                Err(err) => {
                                    self.ensure_epoch(start_epoch)?;
                                    last_error = Some(err);
                                    continue;
                                }
                            }
                        }
                        if !candidate.access_token.trim().is_empty() {
                            out.push(candidate);
                        }
                    }
                }
            }
            CodexAccountMode::SavedAccount {
                identity,
                auth_path,
                ..
            } => {
                if !auth_path.is_file() {
                    return Err(CodexError::AccountChanged);
                }
                for mut candidate in live_candidates {
                    if candidate
                        .account_identity()
                        .map(|id| account_identity_key(&id))
                        .as_deref()
                        == Some(identity.as_str())
                    {
                        if candidate.needs_refresh(now) {
                            match self.refresh_access_token(&mut candidate, now, &mut Vec::new()) {
                                Ok(()) => {
                                    self.ensure_epoch(start_epoch)?;
                                    Self::ensure_candidate_identity(&candidate, Some(identity))?;
                                }
                                Err(CodexError::AccountChanged) => {
                                    return Err(CodexError::AccountChanged);
                                }
                                Err(err) => {
                                    self.ensure_epoch(start_epoch)?;
                                    last_error = Some(err);
                                    continue;
                                }
                            }
                        }
                        if !candidate.access_token.trim().is_empty() {
                            out.push(candidate);
                        }
                    }
                }
                if let Ok(mut saved) = CodexAuthState::load_saved_file(auth_path) {
                    let candidate_expected = saved
                        .account_identity()
                        .is_some()
                        .then_some(identity.as_str());
                    Self::ensure_candidate_identity(&saved, candidate_expected)?;
                    if saved.needs_refresh(now) {
                        if out.is_empty() {
                            match self.refresh_access_token(&mut saved, now, &mut Vec::new()) {
                                Ok(()) => {
                                    self.ensure_epoch(start_epoch)?;
                                    if !auth_path.is_file() {
                                        return Err(CodexError::AccountChanged);
                                    }
                                    Self::ensure_candidate_identity(&saved, candidate_expected)?;
                                    Self::ensure_candidate_source_current(
                                        &saved,
                                        candidate_expected,
                                    )?;
                                    if !saved.access_token.trim().is_empty() {
                                        out.push(saved);
                                    }
                                }
                                Err(CodexError::AccountChanged) => {
                                    return Err(CodexError::AccountChanged);
                                }
                                Err(err) => {
                                    self.ensure_epoch(start_epoch)?;
                                    last_error = Some(err);
                                }
                            }
                        }
                    } else if !saved.access_token.trim().is_empty() {
                        out.push(saved);
                    }
                }
            }
        }
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.ensure_epoch(start_epoch)?;
        if self.primary_cleared.load(Ordering::SeqCst) {
            return Err(CodexError::NotLoggedIn);
        }
        if out.is_empty() {
            Err(last_error.unwrap_or(CodexError::NotLoggedIn))
        } else {
            Ok(out)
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

pub(crate) fn probe_live_active_for_family(
    runtimes: &[&CodexProvider],
) -> Option<(String, String)> {
    let live_id = live_codex_identity()?;
    let mut best: Option<(bool, String, String)> = None;
    for rt in runtimes {
        if rt.primary_cleared.load(Ordering::SeqCst) {
            continue;
        }
        let matches = match &rt.mode {
            CodexAccountMode::SavedAccount { identity, .. } => live_id == *identity,
            CodexAccountMode::Default {
                pinned_identity, ..
            } => {
                let current_pinned = pinned_identity.lock().ok().and_then(|g| g.clone());
                if let Some(pinned_id) = current_pinned {
                    live_id == pinned_id
                } else {
                    !rt.other_saved_records()
                        .iter()
                        .any(|(other_id, _)| other_id == &live_id)
                }
            }
        };
        if matches {
            let is_primary = rt.provider_id() == FAMILY;
            let should_take = match &best {
                None => true,
                Some((prev_primary, _, _)) => is_primary && !*prev_primary,
            };
            if should_take {
                best = Some((is_primary, rt.provider_id().to_owned(), live_id.clone()));
            }
        }
    }
    best.map(|(_, pid, id)| (pid, id))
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
        known_identity != PRIMARY_CLEARED_IDENTITY
            && known_identity == &identity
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
        pending_record: None,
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
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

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

    fn cache_identity(&self) -> OwnedCacheIdentity {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return OwnedCacheIdentity::Unresolved;
        }
        match &self.mode {
            CodexAccountMode::Default {
                pinned_identity, ..
            } => pinned_identity
                .lock()
                .ok()
                .and_then(|guard| guard.clone())
                .map(OwnedCacheIdentity::Resolved)
                .unwrap_or(OwnedCacheIdentity::Unresolved),
            CodexAccountMode::SavedAccount { identity, .. } => {
                OwnedCacheIdentity::Resolved(identity.clone())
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

    fn has_removable_primary_account(&self, storage: &Storage, app_data_dir: &Path) -> bool {
        if !matches!(self.mode, CodexAccountMode::Default { .. })
            || self.primary_cleared.load(Ordering::SeqCst)
        {
            return false;
        }
        self.account_identity().is_some()
            || primary_auth_path(app_data_dir).is_file()
            || storage
                .load_provider_account_records(FAMILY)
                .ok()
                .is_some_and(|records| {
                    records
                        .iter()
                        .any(|(id, pid, _)| pid == FAMILY && id != PRIMARY_CLEARED_IDENTITY)
                })
    }

    fn account_identity(&self) -> Option<String> {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return None;
        }
        match &self.mode {
            CodexAccountMode::Default {
                pinned_identity, ..
            } => pinned_identity.lock().ok().and_then(|guard| guard.clone()),
            CodexAccountMode::SavedAccount { identity, .. } => Some(identity.clone()),
        }
    }

    fn account_label(&self) -> Option<String> {
        self.cached_label.lock().ok().and_then(|g| g.clone())
    }

    fn account_email(&self) -> Option<String> {
        self.cached_email.lock().ok().and_then(|g| g.clone())
    }

    fn is_active_account(&self) -> bool {
        if self.primary_cleared.load(Ordering::SeqCst) {
            return false;
        }
        if let Some(live_id) = live_codex_identity() {
            return match &self.mode {
                CodexAccountMode::SavedAccount { identity, .. } => live_id == *identity,
                CodexAccountMode::Default {
                    pinned_identity, ..
                } => {
                    let current_pinned = pinned_identity.lock().ok().and_then(|g| g.clone());
                    if let Some(pinned_id) = current_pinned {
                        live_id == pinned_id
                    } else {
                        !self
                            .other_saved_records()
                            .iter()
                            .any(|(other_id, _)| other_id == &live_id)
                    }
                }
            };
        }
        matches!(self.mode, CodexAccountMode::Default { .. }) && self.has_local_credentials()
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

    fn promote_account_from(
        &self,
        source_provider_id: &str,
        _source_identity: Option<&str>,
        source_label: Option<&str>,
        _source_active: bool,
        storage: &Storage,
        app_data_dir: &Path,
    ) -> Result<(), String> {
        let CodexAccountMode::Default {
            pinned_identity, ..
        } = &self.mode
        else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        let source_path = saved_auth_path(app_data_dir, source_provider_id);
        let saved = CodexAuthState::load_saved_file(&source_path)
            .map_err(|_| "Account credentials could not be read.".to_owned())?;
        let primary_path = primary_auth_path(app_data_dir);
        let old_primary_doc = CodexAuthState::load_saved_file(&primary_path)
            .ok()
            .map(|state| state.document);
        CodexAuthState::save_saved_file(&primary_path, &saved.document)
            .map_err(|_| "Account credentials could not be saved.".to_owned())?;
        let (source_identity, _) =
            match storage.promote_provider_account_record(FAMILY, source_provider_id, FAMILY) {
                Ok(promoted) => promoted,
                Err(_) => {
                    if let Some(old_doc) = old_primary_doc {
                        let _ = CodexAuthState::save_saved_file(&primary_path, &old_doc);
                    } else {
                        let _ = fs::remove_file(&primary_path);
                    }
                    return Err("Account metadata could not be saved.".to_owned());
                }
            };
        let _ = fs::remove_file(&source_path);

        self.primary_cleared.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = pinned_identity.lock() {
            *guard = Some(source_identity);
        }
        if let Ok(mut guard) = self.cached_label.lock() {
            *guard = source_label
                .map(str::to_owned)
                .or_else(|| saved.short_email_label());
        }
        if let Ok(mut guard) = self.cached_email.lock() {
            *guard = saved.full_email();
        }
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn clear_primary_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        let CodexAccountMode::Default {
            pinned_identity, ..
        } = &self.mode
        else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        storage
            .mark_primary_account_cleared(FAMILY, FAMILY, &[])
            .map_err(|_| "Account metadata could not be removed.".to_owned())?;
        let _ = fs::remove_file(primary_auth_path(app_data_dir));
        self.primary_cleared.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = pinned_identity.lock() {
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
        let CodexAccountMode::SavedAccount { provider_id, .. } = &self.mode else {
            return Err("That account cannot be removed.".to_owned());
        };
        let _slot_guard = self.slot_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.slot_epoch.fetch_add(1, Ordering::SeqCst);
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
        providers::{OwnedCacheIdentity, UsageProvider},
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
        let provider = CodexProvider {
            mode: CodexAccountMode::Default {
                app_data_dir: None,
                pinned_identity: Mutex::new(Some("account-a".into())),
            },
            slot_lock: Mutex::new(()),
            primary_cleared: std::sync::atomic::AtomicBool::new(false),
            slot_epoch: std::sync::atomic::AtomicU64::new(1),
            cached_label: Mutex::new(None),
            cached_email: Mutex::new(None),
            storage: storage.clone(),
            pricing: pricing.clone(),
            client: CodexClient::new().unwrap(),
        };
        let unresolved = CodexProvider {
            mode: CodexAccountMode::Default {
                app_data_dir: None,
                pinned_identity: Mutex::new(None),
            },
            slot_lock: Mutex::new(()),
            primary_cleared: std::sync::atomic::AtomicBool::new(false),
            slot_epoch: std::sync::atomic::AtomicU64::new(1),
            cached_label: Mutex::new(None),
            cached_email: Mutex::new(None),
            storage,
            pricing,
            client: CodexClient::new().unwrap(),
        };

        assert_eq!(
            UsageProvider::cache_identity(&provider),
            OwnedCacheIdentity::Resolved("account-a".into())
        );
        assert_eq!(
            UsageProvider::cache_identity(&unresolved),
            OwnedCacheIdentity::Unresolved
        );
    }

    #[test]
    fn clear_primary_persists_sentinel_across_restart_and_promote_restores_primary_slot() {
        let directory = tempdir().unwrap();
        let app_data_dir = directory.path().join("app-data");
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());

        let primary =
            CodexProvider::new(app_data_dir.clone(), storage.clone(), pricing.clone()).unwrap();
        let initial_epoch = primary.slot_epoch();
        primary
            .clear_primary_account(&storage, &app_data_dir)
            .unwrap();
        assert!(!primary.has_local_credentials());
        assert_eq!(primary.account_identity(), None);
        assert_eq!(
            UsageProvider::cache_identity(&primary),
            OwnedCacheIdentity::Unresolved
        );
        assert!(primary.slot_epoch() > initial_epoch);

        let restarted =
            CodexProvider::new(app_data_dir.clone(), storage.clone(), pricing.clone()).unwrap();
        assert!(!restarted.has_local_credentials());
        assert_eq!(restarted.account_identity(), None);
        assert!(!restarted.has_removable_primary_account(&storage, &app_data_dir));

        let added = super::create_account(
            storage.clone(),
            pricing,
            &app_data_dir,
            &std::collections::HashSet::new(),
            Some("Backup"),
            Some(
                r#"{"tokens":{"access_token":"tok-backup","refresh_token":"ref-backup","account_id":"acct-backup-unique-test"}}"#,
            ),
        )
        .unwrap();
        let expected_identity = added.runtime.account_identity().unwrap();
        let before_promote_epoch = restarted.slot_epoch();
        restarted
            .promote_account_from(
                &added.provider_id,
                Some(&expected_identity),
                Some("Backup"),
                false,
                &storage,
                &app_data_dir,
            )
            .unwrap();

        assert!(restarted.has_local_credentials());
        assert_eq!(
            restarted.account_identity().as_deref(),
            Some(expected_identity.as_str())
        );
        assert!(super::primary_auth_path(&app_data_dir).is_file());
        assert!(!super::saved_auth_path(&app_data_dir, &added.provider_id).is_file());
        assert!(restarted.has_removable_primary_account(&storage, &app_data_dir));
        assert!(restarted.slot_epoch() > before_promote_epoch);

        // Conditional payload update from a stale secondary runtime cannot steal ownership back.
        assert!(!storage
            .update_provider_account_payload(
                "codex",
                &expected_identity,
                &added.provider_id,
                r#"{"stale":true}"#,
            )
            .unwrap());
        assert!(storage
            .update_provider_account_payload(
                "codex",
                &expected_identity,
                "codex",
                r#"{"fresh":true}"#,
            )
            .unwrap());

        // If DB record is missing when promote_account_from runs, primary_auth_path is rolled back
        // to the previous primary credentials instead of leaving mismatched credentials on disk.
        let orphan_id = "codex@deadbeef";
        let orphan_path = super::saved_auth_path(&app_data_dir, orphan_id);
        super::auth::CodexAuthState::save_saved_file(
            &orphan_path,
            &serde_json::json!({
                "tokens": {
                    "access_token": "tok-orphan",
                    "refresh_token": "ref-orphan",
                    "account_id": "acct-orphan"
                }
            }),
        )
        .unwrap();
        let failed = restarted.promote_account_from(
            orphan_id,
            Some("orphan-id"),
            Some("Orphan"),
            false,
            &storage,
            &app_data_dir,
        );
        assert!(failed.is_err());
        let restored =
            super::auth::CodexAuthState::load_saved_file(&super::primary_auth_path(&app_data_dir))
                .unwrap();
        assert_eq!(
            restored.account_id.as_deref(),
            Some("acct-backup-unique-test")
        );
    }

    #[test]
    fn reset_claim_candidates_keep_fresh_live_token_when_saved_backup_is_expired() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

        let directory = tempdir().unwrap();
        let app_data_dir = directory.path().join("app-data");
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let pricing = Arc::new(PricingStore::new(directory.path().join("pricing")).unwrap());

        let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none","typ":"JWT"}"#);
        let future_exp = (chrono::Utc::now() + chrono::Duration::hours(2)).timestamp();
        let past_exp = (chrono::Utc::now() - chrono::Duration::hours(2)).timestamp();
        let fresh_payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{future_exp}}}"#));
        let expired_payload = URL_SAFE_NO_PAD.encode(format!(r#"{{"exp":{past_exp}}}"#));
        let fresh_jwt = format!("{header}.{fresh_payload}.sig");
        let expired_jwt = format!("{header}.{expired_payload}.sig");

        let acct = "acct-claim-live";
        let expected_id = super::account_identity_key(acct);

        // Write fresh live-equivalent file and expired/unrefreshable saved backup files
        let live_path = directory.path().join("live_auth.json");
        super::auth::CodexAuthState::save_saved_file(
            &live_path,
            &serde_json::json!({
                "tokens": {
                    "access_token": fresh_jwt,
                    "account_id": acct
                }
            }),
        )
        .unwrap();
        let live_state = super::auth::CodexAuthState::load_saved_file(&live_path).unwrap();

        let primary_path = super::primary_auth_path(&app_data_dir);
        super::auth::CodexAuthState::save_saved_file(
            &primary_path,
            &serde_json::json!({
                "tokens": {
                    "access_token": expired_jwt,
                    "account_id": acct
                }
            }),
        )
        .unwrap();

        let primary_provider = CodexProvider {
            mode: CodexAccountMode::Default {
                app_data_dir: Some(app_data_dir.clone()),
                pinned_identity: Mutex::new(Some(expected_id.clone())),
            },
            slot_lock: Mutex::new(()),
            primary_cleared: std::sync::atomic::AtomicBool::new(false),
            slot_epoch: std::sync::atomic::AtomicU64::new(1),
            cached_label: Mutex::new(None),
            cached_email: Mutex::new(None),
            storage: storage.clone(),
            pricing: pricing.clone(),
            client: CodexClient::new().unwrap(),
        };
        let primary_candidates = primary_provider
            .load_reset_claim_candidates_with(vec![live_state.clone()])
            .unwrap();
        assert_eq!(primary_candidates.len(), 1);
        assert_eq!(primary_candidates[0].access_token, fresh_jwt);

        let sec_id = "codex@11223344";
        let sec_path = super::saved_auth_path(&app_data_dir, sec_id);
        super::auth::CodexAuthState::save_saved_file(
            &sec_path,
            &serde_json::json!({
                "tokens": {
                    "access_token": expired_jwt,
                    "account_id": acct
                }
            }),
        )
        .unwrap();
        let saved_provider = CodexProvider::for_saved_account(
            &app_data_dir,
            storage,
            pricing,
            sec_id.into(),
            "Codex".into(),
            expected_id,
        )
        .unwrap();
        let saved_candidates = saved_provider
            .load_reset_claim_candidates_with(vec![live_state])
            .unwrap();
        assert_eq!(saved_candidates.len(), 1);
        assert_eq!(saved_candidates[0].access_token, fresh_jwt);
    }
}
