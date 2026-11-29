pub mod capacity;
pub mod collector;
pub mod export;
pub mod ledger;
pub mod models;
pub mod schema;
pub mod timeline;

use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc, Mutex,
    },
};

use chrono::{DateTime, Utc};

use crate::{
    pricing::PricingStore, providers::ProviderRegistry, service::ProviderService,
    settings::SettingsService, storage::Storage,
};

#[allow(unused_imports)]
pub use models::{
    AccountTokenAnalyticsRow, AnalyticsExportFormat, AnalyticsExportPayload, AnalyticsFilterOption,
    AnalyticsStorageStats, AnalyticsTimePreset, CapacityAnalyticsQuery, CapacityAnalyticsResult,
    CapacityConfidence, CapacityEstimateSample, CapacityPoolSummary, ModelTokenAnalyticsRow,
    TokenAnalyticsFilterCatalog, TokenAnalyticsQuery, TokenAnalyticsResult, TokenAnalyticsSummary,
    TokenTrendPoint,
};

const PERIODIC_PRUNE_INTERVAL_MS: i64 = 12 * 3_600 * 1_000;

enum SourceDiscoveryMode {
    System,
    #[cfg(test)]
    Fixed(Box<collector::CollectorSources>),
}

pub struct AnalyticsEngine {
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    registry: Arc<ProviderRegistry>,
    settings: Arc<SettingsService>,
    service: Arc<ProviderService>,
    app_data_dir: PathBuf,
    source_mode: SourceDiscoveryMode,
    maintenance_lock: Mutex<()>,
    last_pruned_at_ms: AtomicI64,
}

impl AnalyticsEngine {
    pub fn new(
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        registry: Arc<ProviderRegistry>,
        settings: Arc<SettingsService>,
        service: Arc<ProviderService>,
        app_data_dir: PathBuf,
    ) -> Self {
        Self {
            storage,
            pricing,
            registry,
            settings,
            service,
            app_data_dir,
            source_mode: SourceDiscoveryMode::System,
            maintenance_lock: Mutex::new(()),
            last_pruned_at_ms: AtomicI64::new(0),
        }
    }

    #[cfg(test)]
    pub fn with_test_sources(
        storage: Arc<Storage>,
        pricing: Arc<PricingStore>,
        registry: Arc<ProviderRegistry>,
        settings: Arc<SettingsService>,
        service: Arc<ProviderService>,
        app_data_dir: PathBuf,
        sources: collector::CollectorSources,
    ) -> Self {
        Self {
            storage,
            pricing,
            registry,
            settings,
            service,
            app_data_dir,
            source_mode: SourceDiscoveryMode::Fixed(Box::new(sources)),
            maintenance_lock: Mutex::new(()),
            last_pruned_at_ms: AtomicI64::new(0),
        }
    }

    fn resolve_sources(&self) -> collector::CollectorSources {
        match &self.source_mode {
            SourceDiscoveryMode::System => {
                collector::CollectorSources::discover(&self.registry, &self.app_data_dir)
            }
            #[cfg(test)]
            SourceDiscoveryMode::Fixed(sources) => (**sources).clone(),
        }
    }

    fn maybe_prune_locked(&self, now_ms: i64, force: bool) {
        let last = self.last_pruned_at_ms.load(Ordering::Relaxed);
        if !force && last > 0 && now_ms.saturating_sub(last) < PERIODIC_PRUNE_INTERVAL_MS {
            return;
        }
        let retention_days = self.settings.get().analytics_retention_days;
        if retention_days > 0 {
            if let Err(err) = schema::prune_retention(&self.storage, retention_days, now_ms) {
                crate::app_warn!("cache", "analytics retention prune failed: {err}");
                return;
            }
        }
        self.last_pruned_at_ms.store(now_ms, Ordering::Relaxed);
    }

    fn ingest_latest_locked(&self, now: DateTime<Utc>) -> Result<(), String> {
        let now_ms = now.timestamp_millis();
        self.maybe_prune_locked(now_ms, false);
        if let Err(err) = timeline::reconcile_active_accounts(&self.storage, &self.registry, now_ms)
        {
            crate::app_warn!(
                "analytics",
                "active timeline reconciliation before ingest failed: {err}"
            );
        }
        let retention_days = self.settings.get().analytics_retention_days;
        let pricing = self.pricing.current();
        collector::collect_into_storage_with_resolver(
            &self.storage,
            &pricing,
            &self.registry,
            retention_days,
            now,
            || self.resolve_sources(),
        )
        .map_err(|err| err.to_string())
    }

    pub fn prune_to_configured_retention(&self) {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.maybe_prune_locked(Utc::now().timestamp_millis(), true);
    }

    pub fn maybe_run_periodic_prune(&self) {
        let last = self.last_pruned_at_ms.load(Ordering::Relaxed);
        let peek_ms = Utc::now().timestamp_millis();
        if last > 0 && peek_ms.saturating_sub(last) < PERIODIC_PRUNE_INTERVAL_MS {
            return;
        }
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.maybe_prune_locked(Utc::now().timestamp_millis(), false);
    }

    #[cfg(test)]
    pub fn maybe_run_periodic_prune_at(&self, now_ms: i64) {
        let last = self.last_pruned_at_ms.load(Ordering::Relaxed);
        if last > 0 && now_ms.saturating_sub(last) < PERIODIC_PRUNE_INTERVAL_MS {
            return;
        }
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.maybe_prune_locked(now_ms, false);
    }

    pub fn on_retention_days_changed(&self, previous_days: u32, updated_days: u32) {
        if previous_days == updated_days {
            return;
        }
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now_ms = Utc::now().timestamp_millis();
        if updated_days > 0 {
            if let Err(err) = schema::prune_retention(&self.storage, updated_days, now_ms) {
                crate::app_warn!("cache", "analytics retention prune failed: {err}");
            } else {
                self.last_pruned_at_ms.store(now_ms, Ordering::Relaxed);
            }
        }
        let retention_expanded =
            updated_days == 0 || (previous_days > 0 && updated_days > previous_days);
        if retention_expanded {
            if let Err(err) = schema::clear_ingested_file_watermarks(&self.storage) {
                crate::app_warn!(
                    "cache",
                    "analytics watermark reset on retention expansion failed: {err}"
                );
            }
        }
    }

    pub fn query_token_analytics(
        &self,
        query: &TokenAnalyticsQuery,
    ) -> Result<TokenAnalyticsResult, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Utc::now();
        self.query_token_analytics_locked(query, now)
    }

    #[cfg(test)]
    pub fn query_token_analytics_at(
        &self,
        query: &TokenAnalyticsQuery,
        now: DateTime<Utc>,
    ) -> Result<TokenAnalyticsResult, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.query_token_analytics_locked(query, now)
    }

    fn query_token_analytics_locked(
        &self,
        query: &TokenAnalyticsQuery,
        now: DateTime<Utc>,
    ) -> Result<TokenAnalyticsResult, String> {
        self.ingest_latest_locked(now)?;
        let current_settings = self.settings.get();
        ledger::execute_token_analytics_query(
            query,
            &self.storage,
            &self.registry,
            &self.service,
            &current_settings,
            now,
        )
        .map_err(|err| err.to_string())
    }

    pub fn export_token_analytics(
        &self,
        query: &TokenAnalyticsQuery,
        format: AnalyticsExportFormat,
    ) -> Result<AnalyticsExportPayload, String> {
        let result = self.query_token_analytics(query)?;
        export::format_export(&result, format)
    }

    #[cfg(test)]
    pub fn export_token_analytics_at(
        &self,
        query: &TokenAnalyticsQuery,
        format: AnalyticsExportFormat,
        now: DateTime<Utc>,
    ) -> Result<AnalyticsExportPayload, String> {
        let result = self.query_token_analytics_at(query, now)?;
        export::format_export(&result, format)
    }

    pub fn query_capacity_analytics(
        &self,
        query: &CapacityAnalyticsQuery,
    ) -> Result<CapacityAnalyticsResult, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now = Utc::now();
        self.query_capacity_analytics_locked(query, now)
    }

    #[cfg(test)]
    pub fn query_capacity_analytics_at(
        &self,
        query: &CapacityAnalyticsQuery,
        now: DateTime<Utc>,
    ) -> Result<CapacityAnalyticsResult, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.query_capacity_analytics_locked(query, now)
    }

    fn query_capacity_analytics_locked(
        &self,
        query: &CapacityAnalyticsQuery,
        now: DateTime<Utc>,
    ) -> Result<CapacityAnalyticsResult, String> {
        self.ingest_latest_locked(now)?;
        let current_settings = self.settings.get();
        capacity::execute_capacity_analytics_query(
            query,
            &self.storage,
            &self.registry,
            &self.service,
            &current_settings,
            now,
        )
        .map_err(|err| err.to_string())
    }

    pub fn storage_stats(&self) -> Result<AnalyticsStorageStats, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let retention_days = self.settings.get().analytics_retention_days;
        schema::storage_stats(&self.storage, retention_days).map_err(|err| err.to_string())
    }

    pub fn clear_historical_data(&self) -> Result<AnalyticsStorageStats, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let now_ms = Utc::now().timestamp_millis();
        self.clear_historical_data_locked(now_ms)
    }

    #[cfg(test)]
    pub fn clear_historical_data_at(&self, now_ms: i64) -> Result<AnalyticsStorageStats, String> {
        let _guard = self
            .maintenance_lock
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        self.clear_historical_data_locked(now_ms)
    }

    fn clear_historical_data_locked(&self, now_ms: i64) -> Result<AnalyticsStorageStats, String> {
        let retention_days = self.settings.get().analytics_retention_days;
        let sources = self.resolve_sources();
        let pricing = self.pricing.current();
        let live_day_snapshots =
            collector::snapshot_live_cage_day_baselines(&sources, &pricing, now_ms);
        let stats = schema::clear_historical_data(
            &self.storage,
            retention_days,
            now_ms,
            &live_day_snapshots,
        )
        .map_err(|err| err.to_string())?;
        let _ = std::fs::remove_dir_all(self.app_data_dir.join("claude").join("analytics-archive"));
        Ok(stats)
    }
}

#[cfg(test)]
mod tests;
