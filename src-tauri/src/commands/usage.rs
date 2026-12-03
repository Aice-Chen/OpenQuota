use std::sync::{atomic::AtomicU64, Arc};

use tauri::{AppHandle, Emitter, State};

use crate::{
    commands::settings::emit_settings_if_account_changed,
    notifications::finish_refresh,
    pacing::NotificationEvaluator,
    providers::{
        codex::{
            reset_claim::{CodexResetClaimService, ResetClaimOutcome},
            CodexProvider,
        },
        provider_family, ProviderRegistry,
    },
    service::{ProviderService, UsageViewState},
    settings::SettingsService,
};

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn claim_codex_reset_credit(
    app: AppHandle,
    claims: State<'_, Arc<CodexResetClaimService>>,
    registry: State<'_, Arc<ProviderRegistry>>,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    expires_at: chrono::DateTime<chrono::Utc>,
    redeem_request_id: String,
    provider_id: Option<String>,
) -> Result<ResetClaimOutcome, String> {
    let target_id = provider_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("codex")
        .to_owned();
    if provider_family(&target_id) != "codex" {
        return Err("Codex is not enabled.".to_owned());
    }
    let credential_guard = settings.lock_credential_mutation().await;
    if !settings
        .enabled_provider_ids()
        .iter()
        .any(|id| id == &target_id)
    {
        return Err("Codex is not enabled.".to_owned());
    }
    let runtime = registry
        .runtime(&target_id)
        .ok_or_else(|| "Codex is not enabled.".to_owned())?;
    let start_epoch = runtime.slot_epoch();
    let claims = claims.inner().clone();
    let scope_id = target_id.clone();
    let outcome = tauri::async_runtime::spawn_blocking(move || {
        let Some(codex_rt) = runtime
            .as_any()
            .and_then(|any| any.downcast_ref::<CodexProvider>())
        else {
            return ResetClaimOutcome::Failed;
        };
        if runtime.slot_epoch() != start_epoch {
            return ResetClaimOutcome::Failed;
        }
        let Ok(candidates) = codex_rt.load_reset_claim_candidates() else {
            return ResetClaimOutcome::Failed;
        };
        if runtime.slot_epoch() != start_epoch {
            return ResetClaimOutcome::Failed;
        }
        claims.claim_with_candidates(&scope_id, candidates, expires_at, &redeem_request_id)
    })
    .await
    .map_err(|_| "The reset claim could not be completed.".to_owned())?;
    drop(credential_guard);

    if outcome != ResetClaimOutcome::Failed {
        let observed_account_revision = AtomicU64::new(settings.account_revision());
        service.refresh(&target_id, true).await;
        let state = service.state();
        emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
        let _ = app.emit("usage-state", &state);
        finish_refresh(&app, &state, &settings, &notifications);
    }
    Ok(outcome)
}

#[tauri::command]
pub async fn refresh_usage(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
) -> Result<UsageViewState, ()> {
    crate::commands::provider::sync_dynamic_provider_accounts(&app).await;
    let progress_app = app.clone();
    let progress_settings = settings.inner().clone();
    let observed_account_revision = Arc::new(AtomicU64::new(settings.account_revision()));
    let progress_account_revision = observed_account_revision.clone();
    let state = service
        .refresh_all_with_progress(&settings.enabled_provider_ids(), true, move |state| {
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
    Ok(state)
}

#[tauri::command]
pub async fn refresh_provider_usage(
    app: AppHandle,
    service: State<'_, Arc<ProviderService>>,
    settings: State<'_, Arc<SettingsService>>,
    notifications: State<'_, Arc<NotificationEvaluator>>,
    provider_id: String,
) -> Result<UsageViewState, String> {
    crate::commands::provider::sync_dynamic_provider_accounts(&app).await;
    if !settings.enabled_provider_ids().contains(&provider_id) {
        return Err("Provider is not enabled.".to_owned());
    }

    let observed_account_revision = AtomicU64::new(settings.account_revision());
    service.refresh(&provider_id, true).await;
    let state = service.state();
    emit_settings_if_account_changed(&app, &settings, &observed_account_revision);
    let _ = app.emit("usage-state", &state);
    finish_refresh(&app, &state, &settings, &notifications);
    Ok(state)
}
