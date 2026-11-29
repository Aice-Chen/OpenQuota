use std::{collections::HashSet, sync::Arc};

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;
use zeroize::Zeroizing;

use crate::{
    commands::{bootstrap::BootstrapState, settings::settings_view_state},
    models::{ApiKeyMutationOutcome, ApiKeyStatus, ProviderApiKeyState, ProviderLink},
    notifications::finish_refresh,
    pacing::NotificationEvaluator,
    popup::PopupDismissGuard,
    providers::{ProviderRegistry, UsageProvider},
    service::ProviderService,
    settings::SettingsService,
    storage::Storage,
    tray_presentation,
    window::MAIN_WINDOW,
    AppDataDir,
};

fn resolve_provider_link(
    registry: &ProviderRegistry,
    provider_id: &str,
    link_index: usize,
) -> Result<ProviderLink, String> {
    registry
        .runtime(provider_id)
        .map(|runtime| runtime.definition())
        .or_else(|| registry.definition(provider_id))
        .and_then(|provider| provider.links.get(link_index).cloned())
        .ok_or_else(|| "That provider link is unavailable.".to_owned())
}

#[tauri::command]
pub fn open_provider_link(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    provider_id: String,
    link_index: usize,
) -> Result<(), String> {
    let link = resolve_provider_link(&registry, &provider_id, link_index)?;
    crate::app_debug!(
        "http",
        "opening {provider_id} provider link {}",
        crate::logging::redact_url(&link.url)
    );
    app.opener()
        .open_url(&link.url, None::<&str>)
        .map_err(|_| "That provider link could not be opened.".to_owned())
}

async fn api_key_state(
    registry: Arc<ProviderRegistry>,
    provider_id: String,
) -> Result<Option<ProviderApiKeyState>, String> {
    let runtime = registry
        .runtime(&provider_id)
        .ok_or_else(|| "Unknown provider.".to_owned())?;
    tauri::async_runtime::spawn_blocking(move || {
        let Some(status) = runtime.api_key_status() else {
            return Ok(None);
        };
        let status = status.map_err(|error| error.to_string())?;
        Ok(Some(ProviderApiKeyState {
            provider_id,
            status,
        }))
    })
    .await
    .map_err(|_| "The API key status could not be read.".to_owned())?
}

enum ApiKeyMutation<'a> {
    Save(&'a str),
    Delete,
}

struct AppliedApiKeyMutation {
    state: ProviderApiKeyState,
    status_uncertain: bool,
}

fn mutate_api_key(
    runtime: &dyn UsageProvider,
    provider_id: String,
    mutation: ApiKeyMutation<'_>,
) -> Result<AppliedApiKeyMutation, String> {
    let initial_status = runtime
        .api_key_status()
        .ok_or_else(|| "That provider does not accept an API key.".to_owned())?
        .ok();
    let fallback_status = match &mutation {
        ApiKeyMutation::Save(_) => {
            if matches!(
                initial_status,
                Some(
                    ApiKeyStatus::FromEnvironment
                        | ApiKeyStatus::FromConfig
                        | ApiKeyStatus::OverrideActive
                )
            ) {
                ApiKeyStatus::OverrideActive
            } else {
                ApiKeyStatus::Saved
            }
        }
        ApiKeyMutation::Delete => ApiKeyStatus::NotSet,
    };

    match mutation {
        ApiKeyMutation::Save(value) => runtime.save_api_key(value),
        ApiKeyMutation::Delete => runtime.delete_api_key(),
    }
    .map_err(|error| error.to_string())?;

    let (status, status_uncertain) = match runtime.api_key_status() {
        Some(Ok(status)) => (status, false),
        Some(Err(_)) | None => (fallback_status, true),
    };
    Ok(AppliedApiKeyMutation {
        state: ProviderApiKeyState {
            provider_id,
            status,
        },
        status_uncertain,
    })
}

fn reconcile_provider_credential_state(
    app: &AppHandle,
    service: &ProviderService,
    settings: &SettingsService,
    provider_id: &str,
    detected: bool,
    enable: bool,
) -> Result<(), String> {
    let updated = settings.reconcile_provider_credential_state(provider_id, detected, enable)?;
    tray_presentation::update(app, &service.state(), &updated, settings.registry());
    let _ = app.emit("settings-state", settings_view_state(app, settings));
    Ok(())
}

fn incomplete_mutation_warning(action: &str) -> String {
    format!(
        "The API key was {action}, but OpenQuota could not finish updating provider status. Restart OpenQuota or try again."
    )
}

#[tauri::command]
pub async fn get_provider_api_key_state(
    registry: State<'_, Arc<ProviderRegistry>>,
    provider_id: String,
) -> Result<Option<ProviderApiKeyState>, String> {
    api_key_state(registry.inner().clone(), provider_id).await
}

#[tauri::command]
pub async fn save_provider_api_key(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
    api_key: String,
) -> Result<ApiKeyMutationOutcome, String> {
    let api_key = Zeroizing::new(api_key);
    let runtime = registry
        .runtime(&provider_id)
        .ok_or_else(|| "Unknown provider.".to_owned())?;
    let credential_guard = settings.lock_credential_mutation().await;
    settings.record_provider_credential_mutation();
    let provider_for_save = provider_id.clone();
    let applied = tauri::async_runtime::spawn_blocking(move || {
        mutate_api_key(
            runtime.as_ref(),
            provider_for_save,
            ApiKeyMutation::Save(api_key.as_str()),
        )
    })
    .await
    .map_err(|_| "The API key could not be saved.".to_owned())??;

    let command_guard = settings.lock_command_mutation().await;
    let settings_reconciled = match reconcile_provider_credential_state(
        &app,
        &service,
        &settings,
        &provider_id,
        true,
        true,
    ) {
        Ok(()) => true,
        Err(error) => {
            crate::app_warn!(
                "auth",
                "provider state after API key save could not be reconciled for {provider_id}: {error}"
            );
            false
        }
    };
    if applied.status_uncertain {
        crate::app_warn!(
            "auth",
            "API key status could not be confirmed after saving for {provider_id}"
        );
    }
    drop(command_guard);
    drop(credential_guard);
    service.refresh(&provider_id, true).await;
    let usage = service.state();
    let _ = app.emit("usage-state", &usage);
    finish_refresh(&app, &usage, &settings, &notifications);
    crate::app_info!("auth", "API key saved for {provider_id}");
    Ok(ApiKeyMutationOutcome {
        state: applied.state,
        warning: (applied.status_uncertain || !settings_reconciled)
            .then(|| incomplete_mutation_warning("saved securely")),
    })
}

#[tauri::command]
pub async fn delete_provider_api_key(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
) -> Result<ApiKeyMutationOutcome, String> {
    let runtime = registry
        .runtime(&provider_id)
        .ok_or_else(|| "Unknown provider.".to_owned())?;
    let credential_guard = settings.lock_credential_mutation().await;
    settings.record_provider_credential_mutation();
    let provider_for_delete = provider_id.clone();
    let applied = tauri::async_runtime::spawn_blocking(move || {
        mutate_api_key(
            runtime.as_ref(),
            provider_for_delete,
            ApiKeyMutation::Delete,
        )
    })
    .await
    .map_err(|_| "The API key could not be removed.".to_owned())??;

    let command_guard = settings.lock_command_mutation().await;
    let detected = applied.state.status != ApiKeyStatus::NotSet;
    let settings_reconciled = match reconcile_provider_credential_state(
        &app,
        &service,
        &settings,
        &provider_id,
        detected,
        false,
    ) {
        Ok(()) => true,
        Err(error) => {
            crate::app_warn!(
                "auth",
                "provider state after API key removal could not be reconciled for {provider_id}: {error}"
            );
            false
        }
    };
    if applied.status_uncertain {
        crate::app_warn!(
            "auth",
            "API key status could not be confirmed after removal for {provider_id}"
        );
    }
    let should_refresh = settings
        .get()
        .providers
        .iter()
        .any(|provider| provider.id == provider_id && provider.enabled);
    drop(command_guard);
    drop(credential_guard);
    if should_refresh {
        service.refresh(&provider_id, true).await;
        let usage = service.state();
        let _ = app.emit("usage-state", &usage);
        finish_refresh(&app, &usage, &settings, &notifications);
    }
    crate::app_info!("auth", "saved API key removed for {provider_id}");
    Ok(ApiKeyMutationOutcome {
        state: applied.state,
        warning: (applied.status_uncertain || !settings_reconciled)
            .then(|| incomplete_mutation_warning("removed")),
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn add_provider_account(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    storage: State<'_, Arc<Storage>>,
    app_data_dir: State<'_, AppDataDir>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
    label: Option<String>,
    credential: Option<String>,
) -> Result<BootstrapState, String> {
    let runtime = registry
        .runtime(&provider_id)
        .ok_or_else(|| "Unknown provider.".to_owned())?;
    if !runtime.supports_multi_account_management() {
        return Err("That provider does not support managing additional accounts.".to_owned());
    }

    let credential = credential.map(Zeroizing::new);
    let credential_guard = settings.lock_credential_mutation().await;
    let command_guard = settings.lock_command_mutation().await;
    settings.record_provider_credential_mutation();

    let current_settings = settings.get();
    let family = crate::providers::provider_family(&provider_id).to_owned();
    let has_siblings = current_settings
        .providers
        .iter()
        .any(|p| p.id != provider_id && crate::providers::provider_family(&p.id) == family);
    let primary_slot_empty = !has_siblings
        && !current_settings
            .providers
            .iter()
            .find(|p| p.id == provider_id)
            .is_some_and(|p| p.detected)
        && !runtime.has_removable_primary_account(&storage, &app_data_dir.0);

    let existing_ids = registry
        .catalog()
        .providers
        .into_iter()
        .map(|provider| provider.id)
        .collect::<HashSet<_>>();
    let storage_for_add = storage.inner().clone();
    let data_dir_for_add = app_data_dir.0.clone();
    let runtime_for_add = runtime.clone();
    let mut added_list = tauri::async_runtime::spawn_blocking(move || {
        runtime_for_add.add_accounts(
            &storage_for_add,
            &data_dir_for_add,
            &existing_ids,
            label.as_deref(),
            credential.as_ref().map(|value| value.as_str()),
        )
    })
    .await
    .map_err(|_| "Account metadata could not be saved.".to_owned())??;

    let mut registered_ids = Vec::<String>::with_capacity(added_list.len() + 1);
    let mut registered_runtimes = Vec::<Arc<dyn UsageProvider>>::with_capacity(added_list.len());
    let mut catalog = registry.catalog();
    let mut updated_settings = settings.get();

    if primary_slot_empty && !added_list.is_empty() {
        let first = added_list.remove(0);
        first.runtime.invalidate_slot();
        let first_id = first.provider_id.clone();
        let first_identity = first.runtime.account_identity();
        let first_label = first.runtime.account_label();
        let first_active = first.runtime.is_active_account();
        let first_custom_name = first.custom_name.clone();
        let storage_for_promote = storage.inner().clone();
        let data_dir_for_promote = app_data_dir.0.clone();
        let runtime_for_promote = runtime.clone();
        let first_id_for_promote = first_id.clone();
        if let Err(err) = tauri::async_runtime::spawn_blocking(move || {
            runtime_for_promote.promote_account_from(
                &first_id,
                first_identity.as_deref(),
                first_label.as_deref(),
                first_active,
                &storage_for_promote,
                &data_dir_for_promote,
            )
        })
        .await
        .map_err(|_| "Account metadata could not be saved.".to_owned())
        .and_then(|res| res)
        {
            let _ = first.runtime.remove_account(&storage, &app_data_dir.0);
            for rest in added_list {
                let _ = rest.runtime.remove_account(&storage, &app_data_dir.0);
            }
            return Err(err);
        }
        if let Err(err) = crate::analytics::timeline::promote_account_history(
            &storage,
            Some(&registry),
            &first_id_for_promote,
            &provider_id,
        ) {
            crate::app_warn!(
                "analytics",
                "failed to promote account history from {first_id_for_promote} to {provider_id}: {err}"
            );
        }
        updated_settings =
            settings.bind_primary_account_provider(&provider_id, first_custom_name.as_deref())?;
        registered_ids.push(provider_id.clone());
    }

    for added in added_list {
        let added_provider_id = added.provider_id.clone();
        let added_runtime = added.runtime.clone();
        catalog = match registry.register(added.runtime) {
            Ok(next_catalog) => next_catalog,
            Err(error) => {
                let _ = added_runtime.remove_account(&storage, &app_data_dir.0);
                for (prev_id, prev_rt) in registered_ids.iter().zip(registered_runtimes.iter()) {
                    let _ = registry.unregister(prev_id);
                    service.unregister_provider(prev_id);
                    let _ = settings.unregister_account_provider(prev_id);
                    let _ = prev_rt.remove_account(&storage, &app_data_dir.0);
                }
                return Err(error.to_string());
            }
        };
        service.register_provider(&added_provider_id);
        updated_settings = match settings.register_account_provider(
            &added_provider_id,
            added.custom_name.as_deref(),
            true,
        ) {
            Ok(updated) => updated,
            Err(error) => {
                let _ = registry.unregister(&added_provider_id);
                service.unregister_provider(&added_provider_id);
                let _ = added_runtime.remove_account(&storage, &app_data_dir.0);
                for (prev_id, prev_rt) in registered_ids.iter().zip(registered_runtimes.iter()) {
                    let _ = registry.unregister(prev_id);
                    service.unregister_provider(prev_id);
                    let _ = settings.unregister_account_provider(prev_id);
                    let _ = prev_rt.remove_account(&storage, &app_data_dir.0);
                }
                return Err(error);
            }
        };
        crate::app_info!("config", "added account provider {added_provider_id}");
        registered_ids.push(added_provider_id);
        registered_runtimes.push(added_runtime);
    }

    let _ = crate::analytics::timeline::reconcile_active_accounts(
        &storage,
        &registry,
        chrono::Utc::now().timestamp_millis(),
    );
    let usage = service.state();
    let settings_view = settings_view_state(&app, &settings);
    tray_presentation::update(&app, &usage, &updated_settings, settings.registry());
    let _ = app.emit("catalog-state", &catalog);
    let _ = app.emit("settings-state", &settings_view);
    let _ = app.emit("usage-state", &usage);
    drop(command_guard);
    drop(credential_guard);

    let refresh_app = app.clone();
    let refresh_service = service.inner().clone();
    let refresh_settings = settings.inner().clone();
    let refresh_notifications = notifications.inner().clone();
    tauri::async_runtime::spawn(async move {
        for refresh_provider_id in registered_ids {
            refresh_service.refresh(&refresh_provider_id, true).await;
        }
        let next_usage = refresh_service.state();
        let _ = refresh_app.emit("usage-state", &next_usage);
        finish_refresh(
            &refresh_app,
            &next_usage,
            &refresh_settings,
            &refresh_notifications,
        );
    });

    Ok(BootstrapState {
        usage,
        settings: settings_view,
        catalog,
    })
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn remove_provider_account(
    app: AppHandle,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    storage: State<'_, Arc<Storage>>,
    app_data_dir: State<'_, AppDataDir>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
) -> Result<BootstrapState, String> {
    let runtime = registry
        .runtime(&provider_id)
        .ok_or_else(|| "That account cannot be removed.".to_owned())?;
    let is_secondary = runtime.is_removable_account();
    let is_primary_manager = !is_secondary && runtime.supports_multi_account_management();
    if !is_secondary && !is_primary_manager {
        return Err("That account cannot be removed.".to_owned());
    }

    let credential_guard = settings.lock_credential_mutation().await;
    let command_guard = settings.lock_command_mutation().await;
    settings.record_provider_credential_mutation();

    if is_primary_manager {
        let companion_ids = runtime.companion_account_ids_on_remove(&storage);
        let companion_set = companion_ids.iter().cloned().collect::<HashSet<_>>();
        let current_settings = settings.get();
        let next_sibling_id = current_settings
            .providers
            .iter()
            .filter(|item| {
                item.id != provider_id
                    && crate::providers::provider_family(&item.id) == provider_id
                    && !companion_set.contains(&item.id)
            })
            .map(|item| item.id.clone())
            .find(|candidate_id| {
                registry
                    .runtime(candidate_id)
                    .is_some_and(|rt| rt.is_removable_account())
            });

        let mut catalog = registry.catalog();
        let mut updated_settings = if let Some(source_id) = next_sibling_id {
            let source_runtime = registry
                .runtime(&source_id)
                .ok_or_else(|| "That account cannot be removed.".to_owned())?;
            let source_identity = source_runtime.account_identity();
            let source_label = source_runtime.account_label();
            let source_active = source_runtime.is_active_account();
            source_runtime.invalidate_slot();
            let storage_for_promote = storage.inner().clone();
            let data_dir_for_promote = app_data_dir.0.clone();
            let primary_for_promote = runtime.clone();
            let source_id_for_promote = source_id.clone();
            tauri::async_runtime::spawn_blocking(move || {
                primary_for_promote.promote_account_from(
                    &source_id_for_promote,
                    source_identity.as_deref(),
                    source_label.as_deref(),
                    source_active,
                    &storage_for_promote,
                    &data_dir_for_promote,
                )
            })
            .await
            .map_err(|_| "Account metadata could not be removed.".to_owned())??;

            service.promote_provider_state(&source_id, &provider_id);
            catalog = registry
                .unregister(&source_id)
                .map_err(|error| error.to_string())?;
            let promoted_settings = settings.promote_account_provider(&source_id, &provider_id)?;
            crate::app_info!(
                "config",
                "removed primary account on {provider_id} by promoting {source_id}"
            );
            promoted_settings
        } else {
            let storage_for_clear = storage.inner().clone();
            let data_dir_for_clear = app_data_dir.0.clone();
            let primary_for_clear = runtime.clone();
            tauri::async_runtime::spawn_blocking(move || {
                primary_for_clear.clear_primary_account(&storage_for_clear, &data_dir_for_clear)
            })
            .await
            .map_err(|_| "Account metadata could not be removed.".to_owned())??;

            service.clear_provider_state(&provider_id);
            let cleared_settings = settings.clear_primary_account_provider(&provider_id)?;
            crate::app_info!("config", "cleared primary account on {provider_id}");
            cleared_settings
        };

        for companion_id in companion_ids {
            if let Some(companion_runtime) = registry.runtime(&companion_id) {
                if companion_runtime.is_removable_account() {
                    let _ = companion_runtime.remove_account(&storage, &app_data_dir.0);
                    if let Ok(next_catalog) = registry.unregister(&companion_id) {
                        catalog = next_catalog;
                    }
                    service.unregister_provider(&companion_id);
                    if let Ok(next_settings) = settings.unregister_account_provider(&companion_id) {
                        updated_settings = next_settings;
                    }
                }
            }
        }
        notifications.prune(&updated_settings);
        let _ = crate::analytics::timeline::reconcile_active_accounts(
            &storage,
            &registry,
            chrono::Utc::now().timestamp_millis(),
        );

        let usage = service.state();
        let settings_view = settings_view_state(&app, &settings);
        tray_presentation::update(&app, &usage, &updated_settings, settings.registry());
        let _ = app.emit("catalog-state", &catalog);
        let _ = app.emit("settings-state", &settings_view);
        let _ = app.emit("usage-state", &usage);
        drop(command_guard);
        drop(credential_guard);

        return Ok(BootstrapState {
            usage,
            settings: settings_view,
            catalog,
        });
    }

    let companion_ids = runtime.companion_account_ids_on_remove(&storage);
    let storage_for_remove = storage.inner().clone();
    let data_dir_for_remove = app_data_dir.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        runtime.remove_account(&storage_for_remove, &data_dir_for_remove)
    })
    .await
    .map_err(|_| "Account metadata could not be removed.".to_owned())??;

    let mut catalog = registry
        .unregister(&provider_id)
        .map_err(|error| error.to_string())?;
    service.unregister_provider(&provider_id);
    let mut updated_settings = settings.unregister_account_provider(&provider_id)?;

    for companion_id in companion_ids {
        if let Some(companion_runtime) = registry.runtime(&companion_id) {
            if companion_runtime.is_removable_account() {
                let _ = companion_runtime.remove_account(&storage, &app_data_dir.0);
                if let Ok(next_catalog) = registry.unregister(&companion_id) {
                    catalog = next_catalog;
                }
                service.unregister_provider(&companion_id);
                if let Ok(next_settings) = settings.unregister_account_provider(&companion_id) {
                    updated_settings = next_settings;
                }
            }
        }
    }
    notifications.prune(&updated_settings);

    let usage = service.state();
    let settings_view = settings_view_state(&app, &settings);
    tray_presentation::update(&app, &usage, &updated_settings, settings.registry());
    let _ = app.emit("catalog-state", &catalog);
    let _ = app.emit("settings-state", &settings_view);
    let _ = app.emit("usage-state", &usage);
    drop(command_guard);
    drop(credential_guard);

    crate::app_info!("config", "removed account provider {provider_id}");
    Ok(BootstrapState {
        usage,
        settings: settings_view,
        catalog,
    })
}

pub async fn sync_dynamic_provider_accounts(app: &AppHandle) {
    let Some(registry) = app.try_state::<Arc<ProviderRegistry>>() else {
        return;
    };
    let Some(service) = app.try_state::<Arc<ProviderService>>() else {
        return;
    };
    let Some(settings) = app.try_state::<Arc<SettingsService>>() else {
        return;
    };
    let Some(storage) = app.try_state::<Arc<Storage>>() else {
        return;
    };
    let Some(app_data_dir) = app.try_state::<AppDataDir>() else {
        return;
    };

    let multi_ids = registry.catalog().multi_account_provider_ids;
    if multi_ids.is_empty() {
        return;
    }

    let _credential_guard = settings.lock_credential_mutation().await;
    let _command_guard = settings.lock_command_mutation().await;

    let mut existing_ids = registry
        .catalog()
        .providers
        .into_iter()
        .map(|provider| provider.id)
        .collect::<HashSet<_>>();
    let mut existing_identities = registry.all_account_identities();
    let mut discovered = Vec::new();

    for manager_id in multi_ids {
        let Some(runtime) = registry.runtime(&manager_id) else {
            continue;
        };
        let storage_clone = storage.inner().clone();
        let data_dir_clone = app_data_dir.0.clone();
        let ids_snapshot = existing_ids.clone();
        let identities_snapshot = existing_identities.clone();
        if let Ok(batch) = tauri::async_runtime::spawn_blocking(move || {
            runtime.sync_dynamic_accounts(
                &storage_clone,
                &data_dir_clone,
                &ids_snapshot,
                &identities_snapshot,
            )
        })
        .await
        {
            for item in batch {
                existing_ids.insert(item.provider_id.clone());
                if let Some(id_key) = item.runtime.account_identity() {
                    existing_identities.insert(id_key);
                }
                discovered.push(item);
            }
        }
    }

    if discovered.is_empty() {
        return;
    }

    let mut any_registered = false;
    let mut latest_catalog = None;
    let mut latest_settings = None;

    for added in discovered {
        let added_id = added.provider_id.clone();
        if let Some((fam, id_key, pid, payload)) = &added.pending_record {
            if storage
                .save_provider_account_record(fam, id_key, pid, payload)
                .is_err()
            {
                continue;
            }
        }
        if let Ok(next_catalog) = registry.register(added.runtime) {
            service.register_provider(&added_id);
            if let Ok(updated) =
                settings.register_account_provider(&added_id, added.custom_name.as_deref(), true)
            {
                any_registered = true;
                latest_catalog = Some(next_catalog);
                latest_settings = Some(updated);
                crate::app_info!("config", "dynamically synced account provider {added_id}");
            } else {
                let _ = registry.unregister(&added_id);
                service.unregister_provider(&added_id);
                if let Some((fam, _, pid, _)) = &added.pending_record {
                    let _ = storage.delete_provider_account_record(fam, pid);
                }
            }
        } else if let Some((fam, _, pid, _)) = &added.pending_record {
            let _ = storage.delete_provider_account_record(fam, pid);
        }
    }

    if any_registered {
        let _ = crate::analytics::timeline::reconcile_active_accounts(
            &storage,
            &registry,
            chrono::Utc::now().timestamp_millis(),
        );
        if let Some(catalog) = latest_catalog {
            let _ = app.emit("catalog-state", &catalog);
        }
        let settings_view = settings_view_state(app, &settings);
        let _ = app.emit("settings-state", &settings_view);
        if let Some(updated) = latest_settings {
            tray_presentation::update(app, &service.state(), &updated, settings.registry());
        }
    }
}

struct ModalDismissScope<'a> {
    guard: &'a PopupDismissGuard,
}

impl<'a> ModalDismissScope<'a> {
    fn enter(guard: &'a PopupDismissGuard) -> Self {
        guard.begin_modal();
        Self { guard }
    }
}

impl Drop for ModalDismissScope<'_> {
    fn drop(&mut self) {
        self.guard.end_modal();
    }
}

#[tauri::command]
pub async fn pick_account_folder(app: AppHandle) -> Result<Option<String>, String> {
    let guard = app.state::<PopupDismissGuard>();
    let _modal_scope = ModalDismissScope::enter(guard.inner());
    #[cfg(target_os = "windows")]
    let parent_hwnd = app
        .get_webview_window(MAIN_WINDOW)
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or(0);
    #[cfg(not(target_os = "windows"))]
    let parent_hwnd = 0_isize;

    let selected = pick_folder_native(parent_hwnd).await;
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        let _ = window.set_focus();
    }
    selected
}

#[cfg(target_os = "windows")]
async fn pick_folder_native(parent_hwnd: isize) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use windows::{
            core::PWSTR,
            Win32::{
                Foundation::{ERROR_CANCELLED, HWND},
                System::Com::{
                    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize,
                    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
                },
                UI::Shell::{
                    FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST,
                    FOS_PICKFOLDERS, SIGDN_FILESYSPATH,
                },
            },
        };

        std::thread::spawn(move || unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let should_uninit = hr.is_ok();
            let result = (|| -> Result<Option<String>, String> {
                let dialog: IFileOpenDialog =
                    CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)
                        .map_err(|_| "Folder picker is unavailable.".to_owned())?;
                let options = dialog
                    .GetOptions()
                    .map_err(|_| "Folder picker is unavailable.".to_owned())?;
                dialog
                    .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)
                    .map_err(|_| "Folder picker is unavailable.".to_owned())?;
                let owner = HWND(parent_hwnd as *mut core::ffi::c_void);
                if let Err(err) = dialog.Show(Some(owner)) {
                    if err.code() == ERROR_CANCELLED.to_hresult() {
                        return Ok(None);
                    }
                    return Ok(None);
                }
                let item = dialog
                    .GetResult()
                    .map_err(|_| "Selected folder could not be read.".to_owned())?;
                let raw_path: PWSTR = item
                    .GetDisplayName(SIGDN_FILESYSPATH)
                    .map_err(|_| "Selected folder could not be read.".to_owned())?;
                let path_string = raw_path.to_string().ok();
                CoTaskMemFree(Some(raw_path.0 as *const core::ffi::c_void));
                Ok(path_string)
            })();
            if should_uninit {
                CoUninitialize();
            }
            result
        })
        .join()
        .map_err(|_| "Folder picker stopped unexpectedly.".to_owned())?
    })
    .await
    .map_err(|_| "Folder picker stopped unexpectedly.".to_owned())?
}

#[cfg(not(target_os = "windows"))]
async fn pick_folder_native(_parent_hwnd: isize) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::VecDeque,
        sync::{
            atomic::{AtomicBool, Ordering},
            Mutex,
        },
    };

    use crate::{
        models::{
            ApiKeyStatus, MetricDefinition, MetricSection, MetricSource, ProviderDefinition,
            ProviderErrorKind, ProviderLink, ProviderSnapshot,
        },
        providers::{ProviderError, ProviderRegistry, UsageProvider},
    };

    use super::{mutate_api_key, resolve_provider_link, ApiKeyMutation};

    struct MutatingProvider {
        statuses: Mutex<VecDeque<Result<ApiKeyStatus, ProviderError>>>,
        saved_value: Mutex<Option<String>>,
        deleted: AtomicBool,
    }

    impl MutatingProvider {
        fn new(statuses: Vec<Result<ApiKeyStatus, ProviderError>>) -> Self {
            Self {
                statuses: Mutex::new(statuses.into()),
                saved_value: Mutex::new(None),
                deleted: AtomicBool::new(false),
            }
        }
    }

    impl UsageProvider for MutatingProvider {
        fn definition(&self) -> ProviderDefinition {
            registry().definition("provider").unwrap()
        }

        fn has_local_credentials(&self) -> bool {
            false
        }

        fn refresh(&self) -> Result<ProviderSnapshot, ProviderError> {
            unreachable!()
        }

        fn api_key_status(&self) -> Option<Result<ApiKeyStatus, ProviderError>> {
            Some(
                self.statuses
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap_or(Ok(ApiKeyStatus::NotSet)),
            )
        }

        fn save_api_key(&self, value: &str) -> Result<(), ProviderError> {
            *self.saved_value.lock().unwrap() = Some(value.to_owned());
            Ok(())
        }

        fn delete_api_key(&self) -> Result<(), ProviderError> {
            self.deleted.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    fn registry() -> ProviderRegistry {
        ProviderRegistry::from_definitions(vec![ProviderDefinition {
            id: "provider".into(),
            display_name: "Provider".into(),
            short_name: "P".into(),
            fallback_enabled: true,
            dynamic_quotas: false,
            local_usage_source_note: None,
            links: vec![ProviderLink::new("Status", "https://status.example.com/")],
            metrics: vec![MetricDefinition::new(
                "provider.session",
                "Session",
                MetricSource::Quota {
                    source_id: "session".into(),
                    session_window: true,
                },
                true,
                true,
                MetricSection::AlwaysVisible,
                true,
                Some("S"),
                None,
            )],
        }])
        .unwrap()
    }

    #[test]
    fn resolves_only_links_declared_by_the_provider_registry() {
        let registry = registry();

        assert_eq!(
            resolve_provider_link(&registry, "provider", 0).unwrap().url,
            "https://status.example.com/"
        );
        assert!(resolve_provider_link(&registry, "provider", 1).is_err());
        assert!(resolve_provider_link(&registry, "unknown", 0).is_err());
    }

    #[test]
    fn applied_api_key_save_is_not_reported_as_failed_when_status_refresh_fails() {
        let provider = MutatingProvider::new(vec![
            Ok(ApiKeyStatus::FromEnvironment),
            Err(ProviderError::new(
                ProviderErrorKind::CredentialStorage,
                "status unavailable",
            )),
        ]);

        let applied =
            mutate_api_key(&provider, "provider".into(), ApiKeyMutation::Save("secret")).unwrap();

        assert_eq!(applied.state.status, ApiKeyStatus::OverrideActive);
        assert!(applied.status_uncertain);
        assert_eq!(
            provider.saved_value.lock().unwrap().as_deref(),
            Some("secret")
        );
    }

    #[test]
    fn applied_api_key_delete_is_not_reported_as_failed_when_status_refresh_fails() {
        let provider = MutatingProvider::new(vec![
            Ok(ApiKeyStatus::Saved),
            Err(ProviderError::new(
                ProviderErrorKind::CredentialStorage,
                "status unavailable",
            )),
        ]);

        let applied = mutate_api_key(&provider, "provider".into(), ApiKeyMutation::Delete).unwrap();

        assert_eq!(applied.state.status, ApiKeyStatus::NotSet);
        assert!(applied.status_uncertain);
        assert!(provider.deleted.load(Ordering::SeqCst));
    }
}
