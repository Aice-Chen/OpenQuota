use std::sync::Arc;

use tauri::State;

use crate::analytics::{
    AnalyticsEngine, AnalyticsExportFormat, AnalyticsExportPayload, AnalyticsStorageStats,
    CapacityAnalyticsQuery, CapacityAnalyticsResult, TokenAnalyticsQuery, TokenAnalyticsResult,
};

#[tauri::command]
pub async fn get_token_analytics(
    analytics: State<'_, Arc<AnalyticsEngine>>,
    query: TokenAnalyticsQuery,
) -> Result<TokenAnalyticsResult, String> {
    let engine = analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.query_token_analytics(&query))
        .await
        .map_err(|_| "Analytics worker stopped unexpectedly.".to_owned())?
}

#[tauri::command]
pub async fn export_token_analytics(
    analytics: State<'_, Arc<AnalyticsEngine>>,
    query: TokenAnalyticsQuery,
    format: AnalyticsExportFormat,
) -> Result<AnalyticsExportPayload, String> {
    let engine = analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.export_token_analytics(&query, format))
        .await
        .map_err(|_| "Analytics export worker stopped unexpectedly.".to_owned())?
}

#[tauri::command]
pub async fn get_capacity_analytics(
    analytics: State<'_, Arc<AnalyticsEngine>>,
    query: CapacityAnalyticsQuery,
) -> Result<CapacityAnalyticsResult, String> {
    let engine = analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.query_capacity_analytics(&query))
        .await
        .map_err(|_| "Capacity analytics worker stopped unexpectedly.".to_owned())?
}

#[tauri::command]
pub async fn get_analytics_storage_stats(
    analytics: State<'_, Arc<AnalyticsEngine>>,
) -> Result<AnalyticsStorageStats, String> {
    let engine = analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.storage_stats())
        .await
        .map_err(|_| "Analytics storage worker stopped unexpectedly.".to_owned())?
}

#[tauri::command]
pub async fn clear_analytics_data(
    analytics: State<'_, Arc<AnalyticsEngine>>,
) -> Result<AnalyticsStorageStats, String> {
    let engine = analytics.inner().clone();
    tauri::async_runtime::spawn_blocking(move || engine.clear_historical_data())
        .await
        .map_err(|_| "Analytics cleanup worker stopped unexpectedly.".to_owned())?
}
