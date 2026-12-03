pub mod antigravity;
pub mod api_key;
pub mod claude;
pub mod codex;
pub mod copilot;
pub mod credential_store;
pub mod cursor;
mod daily_usage;
mod detection;
pub mod devin;
pub mod grok;
pub mod kimi;
pub(crate) mod log_usage;
pub mod minimax;
pub mod opencode;
pub mod openrouter;
pub(crate) mod pi_usage;
mod registry;
#[cfg(test)]
pub mod test_http;
pub mod zai;

pub use detection::{detect_local_credentials, CredentialProbeResults, CredentialProbeStatus};
pub use registry::ProviderRegistry;

use crate::models::{ApiKeyStatus, ProviderDefinition, ProviderErrorKind, ProviderSnapshot};

pub fn provider_family(provider_id: &str) -> &str {
    provider_id
        .split_once('@')
        .map(|(family, _)| family)
        .unwrap_or(provider_id)
}

pub fn is_account_provider_id(provider_id: &str) -> bool {
    provider_id.split_once('@').is_some_and(|(family, suffix)| {
        !family.is_empty()
            && suffix.len() == 8
            && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(test)]
#[allow(dead_code)]
pub fn is_claude_account_provider_id(provider_id: &str) -> bool {
    provider_id.starts_with("claude@") && is_account_provider_id(provider_id)
}

pub fn allocate_family_account_id(
    family: &str,
    records: &[(String, String, String)],
    existing_ids: &std::collections::HashSet<String>,
    identity: &str,
) -> String {
    let mut occupied = records
        .iter()
        .map(|(_, provider_id, _)| provider_id.as_str())
        .collect::<std::collections::HashSet<_>>();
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
            crate::hashing::sha256_hex(format!("{identity}:{salt}").as_bytes())[..8].to_owned()
        };
        let candidate = format!("{family}@{suffix}");
        if !occupied.contains(candidate.as_str()) {
            return candidate;
        }
    }
    unreachable!()
}

pub fn remember_default_account(
    storage: &crate::storage::Storage,
    family: &str,
    identity: &str,
) -> Result<(), crate::storage::StorageError> {
    let records = storage.load_provider_account_records(family)?;
    if records
        .iter()
        .any(|(known_identity, provider_id, _)| known_identity == identity && provider_id == family)
    {
        return Ok(());
    }
    if records
        .iter()
        .any(|(known_identity, provider_id, _)| known_identity == identity || provider_id == family)
    {
        return Ok(());
    }
    storage.save_provider_account_record(family, identity, family, "{}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheIdentity<'a> {
    Unscoped,
    Resolved(&'a str),
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OwnedCacheIdentity {
    Unscoped,
    Resolved(String),
    Unresolved,
}

impl OwnedCacheIdentity {
    pub fn as_borrowed(&self) -> CacheIdentity<'_> {
        match self {
            Self::Unscoped => CacheIdentity::Unscoped,
            Self::Resolved(value) => CacheIdentity::Resolved(value.as_str()),
            Self::Unresolved => CacheIdentity::Unresolved,
        }
    }

    pub fn resolved_value(&self) -> Option<&str> {
        match self {
            Self::Resolved(value) => Some(value.as_str()),
            Self::Unscoped | Self::Unresolved => None,
        }
    }
}

pub struct AccountRefresh {
    pub family: &'static str,
    pub provider_id: &'static str,
    pub identity: String,
}

pub struct ProviderRefresh {
    pub snapshot: ProviderSnapshot,
    pub cache_identity: Option<String>,
    pub account: Option<AccountRefresh>,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    kind: ProviderErrorKind,
    message: String,
}

impl ProviderError {
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn from_display(kind: ProviderErrorKind, error: impl std::fmt::Display) -> Self {
        Self::new(kind, error.to_string())
    }

    pub fn kind(&self) -> ProviderErrorKind {
        self.kind
    }
}

pub struct AddedAccountRuntime {
    pub provider_id: String,
    pub custom_name: Option<String>,
    pub runtime: std::sync::Arc<dyn UsageProvider>,
    pub pending_record: Option<(String, String, String, String)>,
}

pub trait UsageProvider: Send + Sync {
    fn definition(&self) -> ProviderDefinition;
    fn has_local_credentials(&self) -> bool;
    fn refresh(&self) -> Result<ProviderSnapshot, ProviderError>;

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    fn slot_epoch(&self) -> u64 {
        1
    }

    fn invalidate_slot(&self) {}

    fn refresh_for_service(&self) -> Result<ProviderRefresh, ProviderError> {
        let snapshot = self.refresh()?;
        Ok(ProviderRefresh {
            snapshot,
            cache_identity: self.cache_identity().resolved_value().map(str::to_owned),
            account: None,
        })
    }

    fn cache_identity(&self) -> OwnedCacheIdentity {
        OwnedCacheIdentity::Unscoped
    }

    fn supports_account_names(&self) -> bool {
        false
    }

    fn supports_multi_account_management(&self) -> bool {
        false
    }

    fn supports_folder_account_import(&self) -> bool {
        false
    }

    fn is_removable_account(&self) -> bool {
        false
    }

    fn has_removable_primary_account(
        &self,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
    ) -> bool {
        false
    }

    fn supports_api_key_configuration(&self) -> bool {
        false
    }

    fn account_identity(&self) -> Option<String> {
        None
    }

    fn account_label(&self) -> Option<String> {
        None
    }

    fn account_email(&self) -> Option<String> {
        None
    }

    fn is_active_account(&self) -> bool {
        false
    }

    fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
        None
    }

    fn save_api_key(&self, _value: &str) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            ProviderErrorKind::Internal,
            "That provider does not accept an API key.",
        ))
    }

    fn delete_api_key(&self) -> Result<(), ProviderError> {
        Err(ProviderError::new(
            ProviderErrorKind::Internal,
            "That provider does not accept an API key.",
        ))
    }

    fn add_account(
        &self,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
        _existing_ids: &std::collections::HashSet<String>,
        _label: Option<&str>,
        _credential: Option<&str>,
    ) -> Result<AddedAccountRuntime, String> {
        Err("That provider does not support managing additional accounts.".to_owned())
    }

    fn add_accounts(
        &self,
        storage: &crate::storage::Storage,
        app_data_dir: &std::path::Path,
        existing_ids: &std::collections::HashSet<String>,
        label: Option<&str>,
        credential: Option<&str>,
    ) -> Result<Vec<AddedAccountRuntime>, String> {
        self.add_account(storage, app_data_dir, existing_ids, label, credential)
            .map(|added| vec![added])
    }

    fn sync_dynamic_accounts(
        &self,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
        _existing_ids: &std::collections::HashSet<String>,
        _existing_identities: &std::collections::HashSet<String>,
    ) -> Vec<AddedAccountRuntime> {
        Vec::new()
    }

    fn companion_account_ids_on_remove(&self, _storage: &crate::storage::Storage) -> Vec<String> {
        Vec::new()
    }

    fn promote_account_from(
        &self,
        _source_provider_id: &str,
        _source_identity: Option<&str>,
        _source_label: Option<&str>,
        _source_active: bool,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
    ) -> Result<(), String> {
        Err("That account cannot be removed.".to_owned())
    }

    fn clear_primary_account(
        &self,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
    ) -> Result<(), String> {
        Err("That account cannot be removed.".to_owned())
    }

    fn remove_account(
        &self,
        _storage: &crate::storage::Storage,
        _app_data_dir: &std::path::Path,
    ) -> Result<(), String> {
        Err("That account cannot be removed.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        antigravity, claude, codex, copilot, cursor, devin, grok, kimi, minimax, opencode,
        openrouter, remember_default_account, zai, ProviderError,
    };
    use crate::models::ProviderErrorKind;
    use tempfile::tempdir;

    #[test]
    fn remembered_default_account_is_stable_across_identity_changes() {
        let directory = tempdir().unwrap();
        let storage =
            crate::storage::Storage::open(&directory.path().join("openquota.db")).unwrap();

        remember_default_account(&storage, "codex", "identity-a").unwrap();
        remember_default_account(&storage, "codex", "identity-b").unwrap();

        assert_eq!(
            storage.load_provider_account_records("codex").unwrap(),
            [("identity-a".into(), "codex".into(), "{}".into())]
        );
    }

    #[test]
    fn provider_errors_expose_only_the_safe_message() {
        let error = ProviderError::new(
            ProviderErrorKind::Network,
            "Could not connect to the provider.",
        );

        assert_eq!(error.kind(), ProviderErrorKind::Network);
        assert_eq!(error.to_string(), "Could not connect to the provider.");
        assert!(!error.to_string().contains("secret-token"));
    }

    #[test]
    fn provider_quick_links_match_the_declared_browser_destinations() {
        let links = |definition: crate::models::ProviderDefinition| {
            definition
                .links
                .into_iter()
                .map(|link| (link.label, link.url))
                .collect::<Vec<_>>()
        };

        assert_eq!(
            links(claude::definition()),
            [
                ("Status".into(), "https://status.anthropic.com/".into()),
                (
                    "Dashboard".into(),
                    "https://claude.ai/settings/usage".into()
                ),
            ]
        );
        assert_eq!(
            links(codex::definition()),
            [
                ("Status".into(), "https://status.openai.com/".into()),
                (
                    "Dashboard".into(),
                    "https://chatgpt.com/codex/settings/usage".into()
                ),
            ]
        );
        assert_eq!(
            links(cursor::definition()),
            [
                ("Status".into(), "https://status.cursor.com/".into()),
                (
                    "Dashboard".into(),
                    "https://www.cursor.com/dashboard".into()
                ),
            ]
        );
        assert!(links(antigravity::definition()).is_empty());
        assert_eq!(
            links(copilot::definition()),
            [
                ("Status".into(), "https://www.githubstatus.com/".into()),
                (
                    "Dashboard".into(),
                    "https://github.com/settings/billing".into()
                ),
            ]
        );
        assert_eq!(
            links(devin::definition()),
            [(
                "Dashboard".into(),
                "https://app.devin.ai/settings/plans".into()
            )]
        );
        assert_eq!(
            links(grok::definition()),
            [("Usage".into(), "https://grok.com/?_s=usage".into())]
        );
        assert_eq!(
            links(opencode::definition()),
            [("Dashboard".into(), "https://opencode.ai/auth".into())]
        );
        assert_eq!(
            links(openrouter::definition()),
            [
                ("Activity".into(), "https://openrouter.ai/activity".into()),
                (
                    "Credits".into(),
                    "https://openrouter.ai/settings/credits".into()
                ),
            ]
        );
        assert_eq!(
            links(zai::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://z.ai/manage-apikey/coding-plan/personal/my-plan".into()
                ),
                (
                    "API Keys".into(),
                    "https://z.ai/manage-apikey/apikey-list".into()
                ),
            ]
        );
        assert_eq!(
            links(kimi::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://www.kimi.com/code/console".into()
                ),
                (
                    "API Keys".into(),
                    "https://www.kimi.com/code/console".into()
                ),
            ]
        );
        assert_eq!(
            links(minimax::definition()),
            [
                (
                    "Dashboard".into(),
                    "https://platform.minimax.io/console/plan".into()
                ),
                (
                    "API Keys".into(),
                    "https://platform.minimax.io/console/access".into()
                ),
            ]
        );
    }
}
