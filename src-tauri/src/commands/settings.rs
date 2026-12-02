use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::GlobalShortcutExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

use crate::{
    apply_shortcut_change, autostart_is_enabled, child_process,
    desktop_integration::DesktopIntegration,
    models::{AppSettings, PricingStatus, SettingsViewState},
    notifications::{finish_refresh, permission as notification_permission},
    pacing::NotificationEvaluator,
    pricing::PricingStore,
    providers::{detect_local_credentials, ProviderRegistry},
    service::ProviderService,
    set_autostart,
    settings::{CredentialDetectionPlan, SettingsService},
    tray_presentation,
    window::PanelResizeSession,
};

#[derive(Clone, Copy)]
enum SettingsSaveMode {
    Normal,
    ResetAll,
}

#[tauri::command]
pub fn get_app_settings(
    app: AppHandle,
    settings: State<'_, Arc<SettingsService>>,
) -> SettingsViewState {
    settings_view_state(&app, &settings)
}

#[tauri::command]
pub async fn save_app_settings(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings_service: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    settings: AppSettings,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    let (state, _, _) = save_app_settings_inner(
        app,
        service.inner().clone(),
        settings_service.inner().clone(),
        notifications.inner().clone(),
        settings,
        expected_settings_revision,
        expected_account_revision,
        SettingsSaveMode::Normal,
    )
    .await?;
    Ok(state)
}

struct ResetWindowRollback {
    on_minihub_settled: Option<Box<dyn FnOnce() + Send>>,
    panel: Arc<PanelResizeSession>,
    minihub: Arc<crate::minihub::MiniHubSession>,
    panel_reset: Option<crate::window::PanelResetToken>,
    pinned_reset: Option<crate::window::PinnedPositionResetToken>,
    minihub_reset: Option<crate::minihub::MiniHubPositionResetToken>,
}

impl ResetWindowRollback {
    fn commit(mut self) {
        if self.minihub_reset.is_some() {
            self.minihub.commit_position_reset();
            if let Some(settle) = self.on_minihub_settled.take() {
                settle();
            }
        }
    }

    fn restore(mut self) -> Result<(), String> {
        let mut errors = Vec::new();
        let mut restored_minihub = false;
        if let Some(minihub_reset) = self.minihub_reset {
            match self.minihub.rollback_position_reset(minihub_reset) {
                Ok(restored) => restored_minihub = restored,
                Err(err) => errors.push(err),
            }
        }
        if restored_minihub {
            if let Some(settle) = self.on_minihub_settled.take() {
                settle();
            }
        }
        if let Some(pinned_reset) = self.pinned_reset {
            if let Err(err) = self.panel.rollback_pinned_position_reset(pinned_reset) {
                errors.push(err);
            }
        }
        if let Some(panel_reset) = self.panel_reset {
            if let Err(err) = self.panel.rollback_automatic_reset(panel_reset) {
                errors.push(err);
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join(" "))
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn save_app_settings_inner(
    app: AppHandle,
    service: Arc<ProviderService>,
    settings_service: Arc<SettingsService>,
    notifications: Arc<NotificationEvaluator>,
    mut settings: AppSettings,
    expected_settings_revision: u64,
    expected_account_revision: u64,
    mode: SettingsSaveMode,
) -> Result<(SettingsViewState, Vec<String>, CredentialDetectionPlan), String> {
    let command_guard = settings_service.lock_command_mutation().await;
    if !crate::minihub::minihub_supported() {
        settings.mini_hub_enabled = false;
    }

    let rollback_window_resets = |rb: Option<ResetWindowRollback>, err: String| -> String {
        if let Some(rb) = rb {
            if let Err(rollback_error) = rb.restore() {
                crate::app_error!(
                    "config",
                    "panel state could not be restored after reset failure"
                );
                return format!("{err} {rollback_error}");
            }
        }
        err
    };

    let previous = settings_service.get();
    let window_mode_changed = previous.window_mode != settings.window_mode;

    let make_minihub_settle = || -> Box<dyn FnOnce() + Send> {
        let settle_app = app.clone();
        Box::new(move || crate::minihub::settle_minihub_after_reset(&settle_app))
    };

    let mut reset_rollback = if matches!(mode, SettingsSaveMode::ResetAll) {
        let panel = app.state::<Arc<PanelResizeSession>>().inner().clone();
        let minihub = app
            .state::<Arc<crate::minihub::MiniHubSession>>()
            .inner()
            .clone();
        let panel_reset = panel.begin_automatic_reset()?;
        let pinned_reset = match panel.begin_pinned_position_reset() {
            Ok(token) => token,
            Err(err) => {
                let partial = ResetWindowRollback {
                    on_minihub_settled: None,
                    panel,
                    minihub,
                    panel_reset: Some(panel_reset),
                    pinned_reset: None,
                    minihub_reset: None,
                };
                return Err(rollback_window_resets(Some(partial), err));
            }
        };
        let minihub_reset = match minihub.begin_position_reset() {
            Ok(token) => token,
            Err(err) => {
                let partial = ResetWindowRollback {
                    on_minihub_settled: None,
                    panel,
                    minihub,
                    panel_reset: Some(panel_reset),
                    pinned_reset: Some(pinned_reset),
                    minihub_reset: None,
                };
                return Err(rollback_window_resets(Some(partial), err));
            }
        };
        Some(ResetWindowRollback {
            on_minihub_settled: Some(make_minihub_settle()),
            panel,
            minihub,
            panel_reset: Some(panel_reset),
            pinned_reset: Some(pinned_reset),
            minihub_reset: Some(minihub_reset),
        })
    } else if window_mode_changed && settings.window_mode == crate::models::WindowMode::Popup {
        let panel = app.state::<Arc<PanelResizeSession>>().inner().clone();
        let minihub = app
            .state::<Arc<crate::minihub::MiniHubSession>>()
            .inner()
            .clone();
        let pinned_reset = panel.begin_pinned_position_reset()?;
        Some(ResetWindowRollback {
            on_minihub_settled: None,
            panel,
            minihub,
            panel_reset: None,
            pinned_reset: Some(pinned_reset),
            minihub_reset: None,
        })
    } else {
        None
    };

    let next_shortcut = settings.global_shortcut.clone();
    let autostart_changed = previous.launch_at_login != settings.launch_at_login;
    if let Err(error) = apply_shortcut_change(
        &app,
        previous.global_shortcut.as_deref(),
        settings.global_shortcut.as_deref(),
    ) {
        return Err(rollback_window_resets(reset_rollback.take(), error));
    }
    if autostart_changed {
        if let Err(error) = set_autostart(&app, settings.launch_at_login) {
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err(rollback_window_resets(reset_rollback.take(), error));
        }
    }
    if window_mode_changed {
        let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) else {
            if autostart_changed {
                let _ = set_autostart(&app, previous.launch_at_login);
            }
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err(rollback_window_resets(
                reset_rollback.take(),
                "OpenQuota window is unavailable.".to_owned(),
            ));
        };
        if let Err(error) = crate::window::apply_window_mode_without_position_clear(
            &window,
            settings.window_mode,
            true,
        ) {
            if autostart_changed {
                let _ = set_autostart(&app, previous.launch_at_login);
            }
            let _ = apply_shortcut_change(
                &app,
                settings.global_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            return Err(rollback_window_resets(reset_rollback.take(), error));
        }
    }
    let persisted = match mode {
        SettingsSaveMode::Normal => settings_service.update_from_view(
            settings,
            expected_settings_revision,
            expected_account_revision,
        ),
        SettingsSaveMode::ResetAll => settings_service.reset_all_from_view(
            settings,
            expected_settings_revision,
            expected_account_revision,
        ),
    };
    let updated = match persisted {
        Ok(settings) => settings,
        Err(error) => {
            crate::app_error!("config", "settings could not be persisted");
            if autostart_changed {
                let _ = set_autostart(&app, previous.launch_at_login);
            }
            let _ = apply_shortcut_change(
                &app,
                next_shortcut.as_deref(),
                previous.global_shortcut.as_deref(),
            );
            let final_err = rollback_window_resets(reset_rollback.take(), error);
            if window_mode_changed {
                if let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) {
                    let _ = crate::window::apply_window_mode(&window, previous.window_mode, false);
                }
            }
            return Err(final_err);
        }
    };
    if let Some(rb) = reset_rollback.take() {
        rb.commit();
    }
    if previous.log_level != updated.log_level {
        crate::logging::set_level(updated.log_level);
        crate::app_info!(
            "config",
            "log level changed to {}",
            updated.log_level.log_label()
        );
    }
    if previous.theme != updated.theme {
        if let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) {
            if crate::window::apply_panel_surface(&window, updated.theme).is_err() {
                crate::app_warn!("window", "panel surface theme could not be applied");
            }
        }
        if let Some(dashboard) = app.get_webview_window(crate::window::DASHBOARD_WINDOW) {
            if crate::window::apply_dashboard_surface(&dashboard, updated.theme).is_err() {
                crate::app_warn!("window", "dashboard surface theme could not be applied");
            }
        }
    }
    let minihub_toggled = previous.mini_hub_enabled != updated.mini_hub_enabled;
    let minihub_needs_retry =
        !crate::minihub::minihub_matches_desired_state(&app, updated.mini_hub_enabled);
    if minihub_toggled || minihub_needs_retry {
        if let Err(error) =
            crate::minihub::sync_minihub_enabled(&app, updated.mini_hub_enabled, updated.theme)
                .await
        {
            crate::app_warn!("window", "{error}");
        }
    } else if updated.mini_hub_enabled && previous.theme != updated.theme {
        crate::minihub::sync_minihub_theme(&app, updated.theme);
    }
    if previous.panel_width != updated.panel_width {
        if let Some(window) = app.get_webview_window(crate::window::MAIN_WINDOW) {
            if crate::window::apply_panel_width(&window, updated.panel_width).is_err() {
                crate::app_warn!("window", "panel width could not be applied");
            }
        }
    }
    if previous.language != updated.language
        || previous.mini_hub_enabled != updated.mini_hub_enabled
    {
        crate::update_tray_menu(&app, updated.language, updated.mini_hub_enabled);
    }
    if previous.analytics_retention_days != updated.analytics_retention_days {
        if let Some(analytics) = app.try_state::<Arc<crate::analytics::AnalyticsEngine>>() {
            analytics.on_retention_days_changed(
                previous.analytics_retention_days,
                updated.analytics_retention_days,
            );
        }
    }
    crate::app_debug!("config", "application settings persisted");
    tray_presentation::update(
        &app,
        &service.state(),
        &updated,
        settings_service.registry(),
    );
    let _ = app.emit(
        "settings-state",
        settings_view_state(&app, &settings_service),
    );

    let newly_enabled = newly_enabled_provider_ids(&previous, &updated);
    let credential_detection_plan = settings_service.reset_detection_plan();
    drop(command_guard);
    if matches!(mode, SettingsSaveMode::Normal) && !newly_enabled.is_empty() {
        let progress_app = app.clone();
        service
            .refresh_enabled_with_progress(&newly_enabled, true, move |state| {
                let _ = progress_app.emit("usage-state", state);
            })
            .await;
        let state = service.state();
        let _ = app.emit("usage-state", &state);
        finish_refresh(&app, &state, &settings_service, &notifications);
    }
    Ok((
        settings_view_state(&app, &settings_service),
        newly_enabled,
        credential_detection_plan,
    ))
}

pub(crate) async fn apply_minihub_enabled_from_menu(app: AppHandle, target_enabled: Option<bool>) {
    let Some(settings_service) = app
        .try_state::<Arc<SettingsService>>()
        .map(|s| s.inner().clone())
    else {
        return;
    };
    let Some(service) = app
        .try_state::<Arc<ProviderService>>()
        .map(|s| s.inner().clone())
    else {
        return;
    };
    let _command_guard = settings_service.lock_command_mutation().await;
    let desired = target_enabled.unwrap_or_else(|| !settings_service.get().mini_hub_enabled);
    let updated = match settings_service.set_mini_hub_enabled(desired) {
        Ok((updated, _)) => updated,
        Err(error) => {
            crate::app_error!("config", "minihub setting could not be persisted: {error}");
            let current = settings_service.get();
            crate::update_tray_menu(&app, current.language, current.mini_hub_enabled);
            return;
        }
    };
    if let Err(error) =
        crate::minihub::sync_minihub_enabled(&app, updated.mini_hub_enabled, updated.theme).await
    {
        crate::app_warn!("window", "{error}");
    }
    crate::update_tray_menu(&app, updated.language, updated.mini_hub_enabled);
    tray_presentation::update(
        &app,
        &service.state(),
        &updated,
        settings_service.registry(),
    );
    let _ = app.emit(
        "settings-state",
        settings_view_state(&app, &settings_service),
    );
}

#[tauri::command]
pub async fn reset_customization(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "reset all customization requested");
    let command_guard = settings.lock_command_mutation().await;
    let previous = settings.get();
    let mut next = previous.clone();
    let detected_before_reset = next
        .providers
        .iter()
        .filter(|provider| provider.detected)
        .map(|provider| provider.id.clone())
        .collect::<HashSet<_>>();
    next.providers = settings.default_settings(&detected_before_reset).providers;
    next.detection_notice_dismissed = false;
    let next =
        settings.update_from_view(next, expected_settings_revision, expected_account_revision)?;
    let newly_enabled = newly_enabled_provider_ids(&previous, &next);
    let credential_detection_plan = settings.reset_detection_plan();
    tray_presentation::update(&app, &service.state(), &next, settings.registry());
    let state = settings_view_state(&app, &settings);
    let _ = app.emit("settings-state", &state);
    drop(command_guard);
    spawn_provider_reseed(
        app,
        registry.inner().clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        credential_detection_plan,
        newly_enabled,
    );
    Ok(state)
}

#[tauri::command]
pub async fn reset_all_settings(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "reset all settings requested");
    let defaults = settings.reset_defaults();

    let (state, newly_enabled, credential_detection_plan) = save_app_settings_inner(
        app.clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        defaults,
        expected_settings_revision,
        expected_account_revision,
        SettingsSaveMode::ResetAll,
    )
    .await?;

    spawn_provider_reseed(
        app,
        registry.inner().clone(),
        service.inner().clone(),
        settings.inner().clone(),
        notifications.inner().clone(),
        credential_detection_plan,
        newly_enabled,
    );
    Ok(state)
}

fn spawn_provider_reseed(
    app: AppHandle,
    registry: Arc<ProviderRegistry>,
    service: Arc<ProviderService>,
    settings: Arc<SettingsService>,
    notifications: Arc<NotificationEvaluator>,
    plan: CredentialDetectionPlan,
    mut refresh_provider_ids: Vec<String>,
) {
    tauri::async_runtime::spawn(async move {
        let detected = detect_local_credentials(registry, plan.provider_ids()).await;
        let command_guard = settings.lock_command_mutation().await;
        let outcome = match settings.apply_credential_detection(&plan, &detected) {
            Ok(outcome) => Some(outcome),
            Err(_) => {
                crate::app_warn!(
                    "config",
                    "provider detection after reset could not be saved"
                );
                None
            }
        };
        if let Some(outcome) = outcome {
            tray_presentation::update(
                &app,
                &service.state(),
                &outcome.settings,
                settings.registry(),
            );
            let _ = app.emit("settings-state", settings_view_state(&app, &settings));
            for provider_id in outcome.newly_enabled_provider_ids {
                if !refresh_provider_ids.contains(&provider_id) {
                    refresh_provider_ids.push(provider_id);
                }
            }
        }
        drop(command_guard);
        let enabled = settings
            .enabled_provider_ids()
            .into_iter()
            .collect::<HashSet<_>>();
        refresh_provider_ids.retain(|provider_id| enabled.contains(provider_id));
        if refresh_provider_ids.is_empty() {
            return;
        }
        let progress_app = app.clone();
        let usage_state = service
            .refresh_enabled_with_progress(&refresh_provider_ids, true, move |state| {
                let _ = progress_app.emit("usage-state", state);
            })
            .await;
        let _ = app.emit("usage-state", &usage_state);
        finish_refresh(&app, &usage_state, &settings, &notifications);
        let _ = app.emit("settings-state", settings_view_state(&app, &settings));
    });
}

fn newly_enabled_provider_ids(previous: &AppSettings, next: &AppSettings) -> Vec<String> {
    next.providers
        .iter()
        .filter(|provider| {
            provider.enabled
                && !previous
                    .providers
                    .iter()
                    .any(|old| old.id == provider.id && old.enabled)
        })
        .map(|provider| provider.id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::newly_enabled_provider_ids;
    use crate::models::{AppSettings, ProviderLayout};

    fn provider(id: &str, enabled: bool) -> ProviderLayout {
        ProviderLayout {
            id: id.to_owned(),
            enabled,
            detected: true,
            expanded: false,
            metrics: Vec::new(),
        }
    }

    #[test]
    fn newly_enabled_providers_exclude_unchanged_and_disabled_entries() {
        let previous = AppSettings {
            providers: vec![provider("codex", true), provider("cursor", false)],
            ..AppSettings::default()
        };
        let next = AppSettings {
            providers: vec![
                provider("codex", true),
                provider("cursor", true),
                provider("claude", true),
                provider("disabled", false),
            ],
            ..AppSettings::default()
        };

        assert_eq!(
            newly_enabled_provider_ids(&previous, &next),
            vec!["cursor".to_owned(), "claude".to_owned()]
        );
    }

    #[test]
    fn reset_window_rollback_attempts_all_targets_and_aggregates_errors() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = std::sync::Arc::new(crate::storage::Storage::open(&db_path).unwrap());
        storage.save_pinned_position(1600, 80).unwrap();
        storage.save_minihub_position(1400, 64).unwrap();

        let panel = std::sync::Arc::new(crate::window::PanelResizeSession::new(storage.clone()));
        panel.set_manual(580).unwrap();
        let minihub = std::sync::Arc::new(crate::minihub::MiniHubSession::new(storage.clone()));

        let panel_reset = panel.begin_automatic_reset().unwrap();
        let pinned_reset = panel.begin_pinned_position_reset().unwrap();
        let minihub_reset = minihub.begin_position_reset().unwrap();

        // Inject SQLite failure ONLY on minihub_window_position; sibling rollbacks MUST still complete!
        let raw = rusqlite::Connection::open(&db_path).unwrap();
        raw.execute("DROP TABLE minihub_window_position", [])
            .unwrap();
        drop(raw);

        let settled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let settled_flag = settled.clone();
        let rollback = super::ResetWindowRollback {
            on_minihub_settled: Some(Box::new(move || {
                settled_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            })),
            panel: panel.clone(),
            minihub: minihub.clone(),
            panel_reset: Some(panel_reset),
            pinned_reset: Some(pinned_reset),
            minihub_reset: Some(minihub_reset),
        };
        let err = rollback.restore().unwrap_err();
        assert!(err.contains("MiniHub state could not be restored"));
        assert_eq!(minihub.saved_position(), None);
        assert_eq!(panel.pinned_position(), Some((1600, 80)));
        assert_eq!(storage.load_pinned_position().unwrap(), Some((1600, 80)));
        assert_eq!(panel.mode(), crate::window::PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(580));
    }

    #[test]
    fn floating_to_popup_reset_failure_restores_pinned_position_in_memory_and_storage() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = std::sync::Arc::new(crate::storage::Storage::open(&db_path).unwrap());
        storage.save_pinned_position(1720, 96).unwrap();
        storage.save_minihub_position(1380, 58).unwrap();

        let panel = std::sync::Arc::new(crate::window::PanelResizeSession::new(storage.clone()));
        panel.set_locked_resize_edge(Some(crate::window::PanelResizeEdge::Bottom));
        panel.set_manual(600).unwrap();
        let minihub = std::sync::Arc::new(crate::minihub::MiniHubSession::new(storage.clone()));

        let panel_reset = panel.begin_automatic_reset().unwrap();
        let pinned_reset = panel.begin_pinned_position_reset().unwrap();
        let minihub_reset = minihub.begin_position_reset().unwrap();

        assert_eq!(panel.pinned_position(), None);
        assert_eq!(storage.load_pinned_position().unwrap(), None);

        // Because `apply_window_mode_without_position_clear` does NOT call `clear_pinned_position`
        // during the mode switch, a subsequent show/focus or DB persistence failure restores
        // pinned_position, locked_resize_edge, panel_height, and minihub_position in full!
        let settled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let settled_flag = settled.clone();
        let rollback = super::ResetWindowRollback {
            on_minihub_settled: Some(Box::new(move || {
                settled_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            })),
            panel: panel.clone(),
            minihub: minihub.clone(),
            panel_reset: Some(panel_reset),
            pinned_reset: Some(pinned_reset),
            minihub_reset: Some(minihub_reset),
        };
        rollback.restore().unwrap();
        assert_eq!(panel.pinned_position(), Some((1720, 96)));
        assert_eq!(
            panel.locked_resize_edge(),
            Some(crate::window::PanelResizeEdge::Bottom)
        );
        assert_eq!(storage.load_pinned_position().unwrap(), Some((1720, 96)));
        assert_eq!(minihub.saved_position(), Some((1380, 58)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((1380, 58)));
        assert_eq!(panel.mode(), crate::window::PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(600));
        assert!(settled.load(std::sync::atomic::Ordering::SeqCst));
    }
}

#[tauri::command]
pub async fn reset_provider_customization(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    provider_id: String,
    expected_settings_revision: u64,
    expected_account_revision: u64,
) -> Result<SettingsViewState, String> {
    crate::app_info!("config", "provider customization reset for {provider_id}");
    let command_guard = settings.lock_command_mutation().await;
    let updated = settings.reset_provider(
        &provider_id,
        expected_settings_revision,
        expected_account_revision,
    )?;
    tray_presentation::update(&app, &service.state(), &updated, settings.registry());
    let state = settings_view_state(&app, &settings);
    let _ = app.emit("settings-state", &state);
    drop(command_guard);
    Ok(state)
}

#[tauri::command]
pub fn request_notification_permission(
    app: AppHandle,
    settings: State<'_, Arc<SettingsService>>,
) -> SettingsViewState {
    crate::app_info!("notifications", "notification permission requested");
    let error = app
        .notification()
        .request_permission()
        .err()
        .map(|_| "Notification permission could not be requested.".to_owned());
    if error.is_some() {
        crate::app_error!("notifications", "notification permission request failed");
    }
    settings.view_state(
        notification_permission(&app),
        error,
        app.state::<DesktopIntegration>().tray_available(),
        app.state::<DesktopIntegration>().platform_summary(),
    )
}

#[tauri::command]
pub fn open_notification_settings() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    let result = child_process::background_command("explorer.exe")
        .arg("ms-settings:notifications")
        .spawn();
    #[cfg(target_os = "macos")]
    let result = child_process::background_command("open")
        .arg("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        .spawn();
    #[cfg(target_os = "linux")]
    let result = [
        ("gnome-control-center", "notifications"),
        ("systemsettings", "kcm_notifications"),
        ("systemsettings5", "kcm_notifications"),
    ]
    .into_iter()
    .find_map(|(program, argument)| {
        child_process::background_command(program)
            .arg(argument)
            .spawn()
            .ok()
    })
    .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "settings unavailable"));

    result
        .map(|_| ())
        .map_err(|_| "Notification settings could not be opened on this system.".to_owned())
}

#[tauri::command]
pub fn get_log_path() -> String {
    crate::logging::log_path().to_string_lossy().into_owned()
}

#[tauri::command]
pub fn get_pricing_status(pricing: State<'_, Arc<PricingStore>>) -> PricingStatus {
    pricing.status()
}

#[tauri::command]
pub async fn refresh_pricing(
    app: AppHandle,
    pricing: State<'_, Arc<PricingStore>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
) -> Result<PricingStatus, String> {
    let pricing = pricing.inner().clone();
    let status = tauri::async_runtime::spawn_blocking(move || pricing.force_refresh())
        .await
        .map_err(|_| {
            "Could not refresh pricing catalogs. Check your internet connection.".to_owned()
        })??;
    let enabled = settings.enabled_provider_ids();
    if !enabled.is_empty() {
        let progress_app = app.clone();
        let usage = service
            .refresh_enabled_with_progress(&enabled, true, move |state| {
                let _ = progress_app.emit("usage-state", state);
            })
            .await;
        let _ = app.emit("usage-state", &usage);
        finish_refresh(&app, &usage, &settings, &notifications);
    }
    Ok(status)
}

#[tauri::command]
pub fn open_log_folder(app: AppHandle) -> Result<(), String> {
    let path = crate::logging::log_path();
    let result = if path.is_file() {
        app.opener().reveal_item_in_dir(&path)
    } else if let Some(parent) = path.parent() {
        app.opener()
            .open_path(parent.to_string_lossy(), None::<&str>)
    } else {
        return Err("The OpenQuota log folder is unavailable.".to_owned());
    };
    result
        .inspect(|_| crate::app_debug!("config", "log folder opened"))
        .map_err(|_| {
            crate::app_warn!("config", "log folder could not be opened");
            "The OpenQuota log folder could not be opened.".to_owned()
        })
}

pub(crate) fn settings_view_state(app: &AppHandle, service: &SettingsService) -> SettingsViewState {
    let (autostart, mut integration_error) = match autostart_is_enabled(app) {
        Ok(enabled) => (Some(enabled), None),
        Err(_) => (
            None,
            Some("Launch at login status could not be read.".to_owned()),
        ),
    };
    let current_settings = service.get();
    if let Some(shortcut) = current_settings.global_shortcut.as_deref() {
        if !app.global_shortcut().is_registered(shortcut) {
            integration_error =
                Some("The saved global shortcut is currently unavailable.".to_owned());
        }
    }
    if integration_error.is_none() {
        integration_error =
            crate::minihub::minihub_integration_error(app, current_settings.mini_hub_enabled);
    }
    let mut state = service.view_state(
        notification_permission(app),
        integration_error,
        app.state::<DesktopIntegration>().tray_available(),
        app.state::<DesktopIntegration>().platform_summary(),
    );
    if let Some(enabled) = autostart {
        state.settings.launch_at_login = enabled;
    }
    state
}

pub(crate) fn emit_settings_if_account_changed(
    app: &AppHandle,
    service: &SettingsService,
    observed_revision: &AtomicU64,
) {
    let revision = service.account_revision();
    if observed_revision.swap(revision, Ordering::SeqCst) != revision {
        let _ = app.emit("settings-state", settings_view_state(app, service));
    }
}
