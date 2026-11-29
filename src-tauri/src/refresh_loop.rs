use std::sync::{atomic::AtomicU64, Arc};

use tauri::{AppHandle, Emitter};

use crate::{
    analytics::AnalyticsEngine, commands::settings::emit_settings_if_account_changed,
    notifications::finish_refresh, pacing::NotificationEvaluator, service::ProviderService,
    settings::SettingsService,
};

pub fn spawn(
    app: AppHandle,
    service: Arc<ProviderService>,
    settings: Arc<SettingsService>,
    notifications: Arc<NotificationEvaluator>,
    analytics: Arc<AnalyticsEngine>,
) {
    tauri::async_runtime::spawn(async move {
        loop {
            let analytics_for_prune = analytics.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                analytics_for_prune.maybe_run_periodic_prune();
            })
            .await;

            crate::commands::provider::sync_dynamic_provider_accounts(&app).await;
            let provider_ids = settings.enabled_provider_ids();
            if !provider_ids.is_empty() {
                let progress_app = app.clone();
                let progress_settings = settings.clone();
                let observed_account_revision =
                    Arc::new(AtomicU64::new(settings.account_revision()));
                let progress_account_revision = observed_account_revision.clone();
                let state = service
                    .refresh_all_with_progress(&provider_ids, false, move |state| {
                        emit_settings_if_account_changed(
                            &progress_app,
                            &progress_settings,
                            &progress_account_revision,
                        );
                        let _ = progress_app.emit("usage-state", state);
                    })
                    .await;
                emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
                let _ = app.emit("usage-state", &state);
                finish_refresh(&app, &state, &settings, &notifications);
            }
            let interval = settings.refresh_interval();
            let _ = tokio::time::timeout(interval, settings.wait_refresh_interval_changed()).await;
        }
    });
}
