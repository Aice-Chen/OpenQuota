mod auth;
mod client;
mod discovery;
mod local_usage;
mod mapper;
mod rules;

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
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
        is_account_provider_id, log_usage::scan_or_cached_usage, CacheIdentity, UsageProvider,
    },
    storage::Storage,
};

use self::{
    auth::{
        delete_account_credential, extract_token, has_account_credentials, load_account_token,
        normalize_manual_credential, read_default_raw_credential, save_account_credential,
        token_identity, AccessTokenCache,
    },
    client::{AntigravityClient, CloudOutcome, CloudUserAgent, RefreshOutcome},
    discovery::discover,
    local_usage::scan_local_usage,
    mapper::{
        build_credits_metric, build_legacy_quotas_with_rules, debug_overage_signal,
        extract_credits_amount, merge_missing_quotas, parse_cloud_models,
        parse_command_model_configs, parse_plan, parse_quota_buckets,
        parse_quota_summary_with_rules, parse_user_email_short, parse_user_status,
    },
    rules::AntigravityRules,
};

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
    #[error("Antigravity usage is temporarily unavailable. Try again shortly.")]
    Unavailable,
}

enum AntigravityAccountMode {
    Default {
        pinned_identity: OnceLock<String>,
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
    storage: Option<Arc<Storage>>,
    cached_label: Mutex<Option<String>>,
    client: AntigravityClient,
    access_token_cache: AccessTokenCache,
    rules: AntigravityRules,
    rules_path: Option<PathBuf>,
    local_usage: Option<LocalUsageContext>,
}

impl AntigravityProvider {
    pub fn new(
        cache_path: PathBuf,
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
    ) -> Result<Self, AntigravityError> {
        let rules_path = cache_path.parent().map(|dir| dir.join("rules.json"));
        let rules = AntigravityRules::load(rules_path.as_deref());
        let pinned_identity = OnceLock::new();
        if let Ok(records) = storage.load_provider_account_records(FAMILY) {
            if let Some((identity, _, _)) = records
                .into_iter()
                .find(|(_, provider_id, _)| provider_id == FAMILY)
            {
                let _ = pinned_identity.set(identity);
            }
        }
        Ok(Self {
            account: AntigravityAccountMode::Default { pinned_identity },
            storage: Some(storage.clone()),
            cached_label: Mutex::new(None),
            client: AntigravityClient::with_rules(&rules)?,
            access_token_cache: AccessTokenCache::new(cache_path),
            rules,
            rules_path,
            local_usage: Some(LocalUsageContext { storage, pricing }),
        })
    }

    pub fn for_saved_account(
        app_data_dir: &Path,
        storage: Option<Arc<Storage>>,
        provider_id: String,
        display_name: String,
        identity: String,
    ) -> Result<Self, AntigravityError> {
        let dir = app_data_dir.join(FAMILY);
        let rules_path = dir.join("rules.json");
        let rules = AntigravityRules::load(Some(&rules_path));
        let cache_path = account_cache_path(app_data_dir, &provider_id);
        Ok(Self {
            account: AntigravityAccountMode::SavedAccount {
                provider_id,
                display_name,
                identity,
            },
            storage,
            cached_label: Mutex::new(None),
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
            scan_or_cached_usage(
                &ctx.storage,
                self.provider_id(),
                self.cache_identity(),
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

    fn other_saved_records(&self) -> Vec<(String, String)> {
        self.storage
            .as_ref()
            .and_then(|storage| storage.load_provider_account_records(FAMILY).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, provider_id, _)| provider_id != FAMILY)
            .map(|(identity, provider_id, _)| (identity, provider_id))
            .collect()
    }

    fn update_cached_label(&self, status_json: Option<&Value>) {
        if let Some(short_email) = status_json.and_then(parse_user_email_short) {
            if let Ok(mut guard) = self.cached_label.lock() {
                *guard = Some(short_email);
            }
        }
    }

    fn resolve_refresh_credentials(
        &self,
    ) -> Result<(bool, Option<auth::AntigravityToken>, bool), AntigravityError> {
        let live = read_live_default_credential()?;
        match &self.account {
            AntigravityAccountMode::SavedAccount {
                provider_id,
                identity,
                ..
            } => {
                if let Some((live_token, live_raw, live_id)) = live {
                    if &live_id == identity {
                        let _ = save_account_credential(provider_id, &live_raw);
                        return Ok((true, Some(live_token), false));
                    }
                }
                Ok((false, load_account_token(provider_id)?, false))
            }
            AntigravityAccountMode::Default { pinned_identity } => {
                let other_records = self.other_saved_records();
                let other_ids = other_records
                    .iter()
                    .map(|(id, _)| id.as_str())
                    .collect::<HashSet<_>>();

                if let Some(pinned_id) = pinned_identity.get() {
                    if let Some((live_token, live_raw, live_id)) = live {
                        if &live_id == pinned_id {
                            let _ = save_account_credential(FAMILY, &live_raw);
                            return Ok((true, Some(live_token), false));
                        }
                        if let Some((_, sibling_id)) =
                            other_records.iter().find(|(id, _)| id == &live_id)
                        {
                            let _ = save_account_credential(sibling_id, &live_raw);
                        }
                        let pinned_token = load_account_token(FAMILY)?;
                        let preserve_cached = pinned_token.is_none();
                        return Ok((false, pinned_token, preserve_cached));
                    }
                    let pinned_token = load_account_token(FAMILY)?;
                    let allow_local_ls = pinned_token.is_none() && other_ids.is_empty();
                    return Ok((allow_local_ls, pinned_token, false));
                }

                if let Some((live_token, live_raw, live_id)) = live {
                    if !other_ids.contains(live_id.as_str()) {
                        let _ = save_account_credential(FAMILY, &live_raw);
                        if let Some(storage) = &self.storage {
                            let _ = crate::providers::remember_default_account(
                                storage, FAMILY, &live_id,
                            );
                        }
                        let _ = pinned_identity.set(live_id);
                        return Ok((true, Some(live_token), false));
                    }
                    if let Some((_, sibling_id)) =
                        other_records.iter().find(|(id, _)| id == &live_id)
                    {
                        let _ = save_account_credential(sibling_id, &live_raw);
                    }
                    let pinned_token = load_account_token(FAMILY)?;
                    let preserve_cached = pinned_token.is_none();
                    return Ok((false, pinned_token, preserve_cached));
                }

                let pinned_token = load_account_token(FAMILY)?;
                Ok((
                    pinned_token.is_none() && other_ids.is_empty(),
                    pinned_token,
                    false,
                ))
            }
        }
    }

    fn refresh_inner(&self) -> Result<ProviderSnapshot, AntigravityError> {
        let rules = self.current_rules();
        let (allow_local_ls, resolved_token, preserve_cached_if_missing) =
            self.resolve_refresh_credentials()?;

        if allow_local_ls {
            if let Some(server) = discover() {
                let summary_raw = self
                    .client
                    .call_language_server(&server, "RetrieveUserQuotaSummary");
                let summary_quotas = summary_raw
                    .as_ref()
                    .and_then(|value| parse_quota_summary_with_rules(value, &rules));

                if let Some(mut quotas) = summary_quotas {
                    let status = self.client.call_language_server(&server, "GetUserStatus");
                    let load_assist = self
                        .client
                        .call_language_server(&server, "GetLoadCodeAssist");
                    if let Some(la) = &load_assist {
                        crate::app_debug!(
                            "plugin:antigravity",
                            "local GetLoadCodeAssist g1Tier={:?} paidCredits={:?} currentCredits={:?}",
                            la.pointer("/response/g1Tier").and_then(Value::as_str),
                            la.pointer("/response/paidTier/availableCredits"),
                            la.pointer("/response/currentTier/availableCredits"),
                        );
                    }
                    self.update_cached_label(status.as_ref());
                    let plan = status
                        .as_ref()
                        .and_then(parse_plan)
                        .or_else(|| load_assist.as_ref().and_then(remote_plan));
                    let credit_refs = load_assist.iter().chain(status.iter()).collect::<Vec<_>>();
                    crate::app_debug!(
                        "plugin:antigravity",
                        "local overage signals summary=[{}] status=[{}] assist=[{}]",
                        summary_raw
                            .as_ref()
                            .map(debug_overage_signal)
                            .unwrap_or_default(),
                        status
                            .as_ref()
                            .map(debug_overage_signal)
                            .unwrap_or_default(),
                        load_assist
                            .as_ref()
                            .map(debug_overage_signal)
                            .unwrap_or_default(),
                    );
                    let value_metrics = build_credits_metric(&credit_refs, summary_raw.as_ref())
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
                    crate::app_debug!(
                        "plugin:antigravity",
                        "local summary resolved {} quota(s): {}",
                        quotas.len(),
                        quotas
                            .iter()
                            .map(|q| format!("{}={}%", q.id, q.used_percent as u64))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                    return Ok(self.build_snapshot(plan, quotas, value_metrics));
                }

                if let Some(status) = self.client.call_language_server(&server, "GetUserStatus") {
                    let load_assist = self
                        .client
                        .call_language_server(&server, "GetLoadCodeAssist");
                    self.update_cached_label(Some(&status));
                    let credit_refs = load_assist
                        .iter()
                        .chain(std::iter::once(&status))
                        .collect::<Vec<_>>();
                    let value_metrics = build_credits_metric(&credit_refs, summary_raw.as_ref())
                        .into_iter()
                        .collect::<Vec<_>>();
                    if let Some((plan, configs)) = parse_user_status(&status) {
                        let quotas = build_legacy_quotas_with_rules(configs, &rules);
                        if !quotas.is_empty() {
                            return Ok(self.build_snapshot(plan, quotas, value_metrics));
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
                            return Ok(self.build_snapshot(None, quotas, value_metrics));
                        }
                    }
                }
            }
        }

        let keychain = match resolved_token {
            Some(token) => token,
            None => {
                if preserve_cached_if_missing {
                    if let Some(cached) = self.storage.as_ref().and_then(|storage| {
                        storage
                            .load_snapshot_for_identity(self.provider_id(), self.cache_identity())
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
                        return Ok(self.build_snapshot(
                            cached.plan,
                            cached.quotas,
                            cached.value_metrics,
                        ));
                    }
                }
                self.access_token_cache.discard();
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
            match self.fetch_remote(access_token, &rules) {
                Ok(snapshot) => return Ok(snapshot),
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
                } => {
                    crate::app_info!("auth:antigravity", "token refresh succeeded");
                    self.access_token_cache.store(
                        &access_token,
                        expires_in_seconds,
                        Some(refresh_token),
                        Utc::now(),
                    );
                    return match self.fetch_remote(&access_token, &rules) {
                        Err(AntigravityError::AuthExpired) => {
                            self.access_token_cache.discard();
                            Err(AntigravityError::AuthExpired)
                        }
                        result => result,
                    };
                }
                RefreshOutcome::AuthFailed => {
                    self.access_token_cache.discard();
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
    ) -> Result<ProviderSnapshot, AntigravityError> {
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
            CloudOutcome::Ok(value) => {
                if let Some(quotas) = parse_quota_summary_with_rules(&value, rules) {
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
        user_agent: CloudUserAgent,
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
            .unwrap_or_else(|| "Antigravity".to_owned());
        let provider = AntigravityProvider::for_saved_account(
            app_data_dir,
            Some(storage.clone()),
            provider_id,
            display_name,
            identity,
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
    create_account_with_store(
        storage,
        app_data_dir,
        existing_ids,
        label,
        raw_credential,
        read_default_raw_credential,
        save_account_credential,
        delete_account_credential,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_account_with_store<FRead, FSave, FDelete>(
    storage: &Storage,
    app_data_dir: &Path,
    existing_ids: &HashSet<String>,
    label: Option<&str>,
    raw_credential: Option<&str>,
    read_default: FRead,
    save_secret: FSave,
    delete_secret: FDelete,
) -> Result<crate::providers::AddedAccountRuntime, String>
where
    FRead: FnOnce() -> Result<Option<Vec<u8>>, AntigravityError>,
    FSave: FnOnce(&str, &[u8]) -> Result<(), String>,
    FDelete: FnOnce(&str) -> Result<(), String>,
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
    let records = storage
        .load_provider_account_records(FAMILY)
        .map_err(|_| "Account metadata could not be saved.".to_owned())?;
    if records
        .iter()
        .any(|(known_identity, _, _)| known_identity == &identity)
    {
        return Err(
            "That account is already added. Sign in to another account first or paste different credentials.".to_owned(),
        );
    }

    let provider_id = allocate_account_provider_id(&records, existing_ids, &identity);
    let custom_name = label
        .map(|value| value.trim().chars().take(48).collect::<String>())
        .filter(|value| !value.is_empty());
    let default_display_name = "Antigravity".to_owned();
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

    save_secret(&provider_id, &raw_bytes)?;
    if let Err(error) = storage
        .save_provider_account_record(FAMILY, &identity, &provider_id, &payload_text)
        .map_err(|_| "Account metadata could not be saved.".to_owned())
    {
        let _ = delete_secret(&provider_id);
        return Err(error);
    }

    let runtime = AntigravityProvider::for_saved_account(
        app_data_dir,
        None,
        provider_id.clone(),
        default_display_name,
        identity,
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

impl crate::providers::UsageProvider for AntigravityProvider {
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

    fn has_local_credentials(&self) -> bool {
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

    fn cache_identity(&self) -> CacheIdentity<'_> {
        match &self.account {
            AntigravityAccountMode::Default { pinned_identity } => pinned_identity
                .get()
                .map(|id| CacheIdentity::Resolved(id.as_str()))
                .unwrap_or(CacheIdentity::Unscoped),
            AntigravityAccountMode::SavedAccount { identity, .. } => {
                CacheIdentity::Resolved(identity.as_str())
            }
        }
    }

    fn account_identity(&self) -> Option<&str> {
        match &self.account {
            AntigravityAccountMode::Default { pinned_identity } => {
                pinned_identity.get().map(String::as_str)
            }
            AntigravityAccountMode::SavedAccount { identity, .. } => Some(identity.as_str()),
        }
    }

    fn account_label(&self) -> Option<String> {
        self.cached_label
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }

    fn is_active_account(&self) -> bool {
        if let Some((_, _, live_id)) = read_live_default_credential().ok().flatten() {
            return match &self.account {
                AntigravityAccountMode::SavedAccount { identity, .. } => live_id == *identity,
                AntigravityAccountMode::Default { pinned_identity } => {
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
        matches!(self.account, AntigravityAccountMode::Default { .. })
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
        create_account(storage, app_data_dir, existing_ids, label, credential)
    }

    fn remove_account(&self, storage: &Storage, app_data_dir: &Path) -> Result<(), String> {
        let AntigravityAccountMode::SavedAccount { provider_id, .. } = &self.account else {
            return Err("That account cannot be removed.".to_owned());
        };
        remove_account(storage, app_data_dir, provider_id)
    }

    fn refresh(&self) -> Result<ProviderSnapshot, crate::providers::ProviderError> {
        self.refresh_inner().map_err(|error| {
            use crate::models::ProviderErrorKind as Kind;

            let kind = match error {
                AntigravityError::NotSignedIn
                | AntigravityError::AuthExpired
                | AntigravityError::InvalidCredentialData => Kind::Authentication,
                AntigravityError::CredentialStoreUnreadable => Kind::CredentialStorage,
                AntigravityError::Unavailable => Kind::Network,
            };
            crate::providers::ProviderError::from_display(kind, error)
        })
    }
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
        )
        .unwrap();

        assert!(added.provider_id.starts_with("antigravity@"));
        assert_eq!(added.custom_name.as_deref(), Some("Work Account"));
        assert!(added.runtime.is_removable_account());
        assert!(!added.runtime.supports_multi_account_management());
        assert!(added.runtime.supports_account_names());
        assert!(added.runtime.account_identity().is_some());
        assert!(secrets.lock().unwrap().contains_key(&added.provider_id));

        // Duplicate credential is rejected cleanly.
        let dup = super::create_account_with_store(
            &storage,
            dir.path(),
            &HashSet::from([added.provider_id.clone()]),
            Some("Duplicate"),
            Some("1//0gWorkRefreshToken1234567890"),
            || Ok(None),
            |_, _| Ok(()),
            |_| Ok(()),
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
}
