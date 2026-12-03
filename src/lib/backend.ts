import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  AnalyticsExportFormat,
  AnalyticsExportPayload,
  AnalyticsStorageStats,
  ApiKeyMutationOutcome,
  AppSettings,
  BootstrapState,
  CapacityAnalyticsQuery,
  CapacityAnalyticsResult,
  DashboardSection,
  PricingStatus,
  ProviderApiKeyState,
  ProviderCatalog,
  ResetClaimOutcome,
  SettingsViewState,
  TokenAnalyticsQuery,
  TokenAnalyticsResult,
  UpdateProgress,
  UpdateStatus,
  UsageViewState,
} from './types';

type StopListening = () => void;
type PayloadHandler<T> = (payload: T) => void;
export type PanelResizeEdge = 'top' | 'bottom';
export type PanelHeightMode = 'automatic' | 'manual';
export type MiniHubAnchorEdge = 'left' | 'right';

export interface MiniHubLayoutState {
  anchor: MiniHubAnchorEdge;
  maxWorkWidth: number;
}

function onEvent<T>(name: string, handler: PayloadHandler<T>): Promise<StopListening> {
  return listen<T>(name, (event) => handler(event.payload));
}

export function getBootstrapState() {
  return invoke<BootstrapState>('get_bootstrap_state');
}

export function refreshUsage() {
  return invoke<UsageViewState>('refresh_usage');
}

export function refreshProviderUsage(providerId: string) {
  return invoke<UsageViewState>('refresh_provider_usage', { providerId });
}

export function claimCodexResetCredit(
  expiresAt: string,
  redeemRequestId: string,
  providerId?: string,
) {
  return invoke<ResetClaimOutcome>('claim_codex_reset_credit', {
    expiresAt,
    redeemRequestId,
    ...(providerId ? { providerId } : {}),
  });
}

export function openProviderLink(providerId: string, linkIndex: number) {
  return invoke<void>('open_provider_link', { providerId, linkIndex });
}

export function getProviderApiKeyState(providerId: string) {
  return invoke<ProviderApiKeyState | null>('get_provider_api_key_state', { providerId });
}

export function saveProviderApiKey(providerId: string, apiKey: string) {
  return invoke<ApiKeyMutationOutcome>('save_provider_api_key', { providerId, apiKey });
}

export function deleteProviderApiKey(providerId: string) {
  return invoke<ApiKeyMutationOutcome>('delete_provider_api_key', { providerId });
}

export function addProviderAccount(
  providerId: string,
  label: string | null,
  credential: string | null,
) {
  return invoke<BootstrapState>('add_provider_account', { providerId, label, credential });
}

export function removeProviderAccount(providerId: string) {
  return invoke<BootstrapState>('remove_provider_account', { providerId });
}

export function pickAccountFolder() {
  return invoke<string | null>('pick_account_folder');
}

export function getAppSettings() {
  return invoke<SettingsViewState>('get_app_settings');
}

export function saveAppSettings(
  settings: AppSettings,
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('save_app_settings', {
    settings,
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function resetCustomization(
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_customization', {
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function resetAllSettings(
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_all_settings', {
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function resetProviderCustomization(
  providerId: string,
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_provider_customization', {
    providerId,
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function requestNotificationPermission() {
  return invoke<SettingsViewState>('request_notification_permission');
}

export function openNotificationSettings() {
  return invoke<void>('open_notification_settings');
}

export function getLogPath() {
  return invoke<string>('get_log_path');
}

export function openLogFolder() {
  return invoke<void>('open_log_folder');
}

export function getPricingStatus() {
  return invoke<PricingStatus>('get_pricing_status');
}

export function refreshPricing() {
  return invoke<PricingStatus>('refresh_pricing');
}

export function openDashboardWindow(section?: DashboardSection) {
  return invoke<void>('open_dashboard_window', { section: section ?? null });
}

export function takePendingDashboardSection() {
  return invoke<DashboardSection | string | null>('take_pending_dashboard_section');
}

export function getTokenAnalytics(query: TokenAnalyticsQuery) {
  return invoke<TokenAnalyticsResult>('get_token_analytics', { query });
}

export function exportTokenAnalytics(query: TokenAnalyticsQuery, format: AnalyticsExportFormat) {
  return invoke<AnalyticsExportPayload>('export_token_analytics', { query, format });
}

export function getCapacityAnalytics(query: CapacityAnalyticsQuery) {
  return invoke<CapacityAnalyticsResult>('get_capacity_analytics', { query });
}

export function getAnalyticsStorageStats() {
  return invoke<AnalyticsStorageStats>('get_analytics_storage_stats');
}

export function clearAnalyticsData() {
  return invoke<AnalyticsStorageStats>('clear_analytics_data');
}

export function dismissMainWindow() {
  return invoke<void>('dismiss_main_window');
}

export function getPanelResizeEdge() {
  return invoke<PanelResizeEdge>('get_panel_resize_edge');
}

export function getPanelHeightMode() {
  return invoke<PanelHeightMode>('get_panel_height_mode');
}

export function fitPanelToContent(height: number) {
  return invoke<boolean>('fit_panel_to_content', { height });
}

export function setPanelHeightAutomatic() {
  return invoke<void>('set_panel_height_automatic');
}

export function setPanelHeightManual() {
  return invoke<void>('set_panel_height_manual');
}

export function beginPanelResize() {
  return invoke<PanelResizeEdge>('begin_panel_resize');
}

export function lockPanelResizeAxis() {
  return invoke<void>('lock_panel_resize_axis');
}

export function syncMiniHubLayout(
  collapsedWidth: number,
  canvasWidth: number,
  height: number,
  openExtraWidth: number,
) {
  return invoke<MiniHubLayoutState | MiniHubAnchorEdge>('sync_minihub_layout', {
    collapsedWidth,
    canvasWidth,
    height,
    openExtraWidth,
  });
}

export function beginMiniHubDrag() {
  return invoke<void>('begin_minihub_drag');
}

export function showMiniHubContextMenu() {
  return invoke<void>('show_minihub_context_menu');
}

export function toggleMainWindowVisibility() {
  return invoke<void>('toggle_main_window_visibility');
}

export function quitApplication() {
  return invoke<void>('quit_app');
}

export function checkForApplicationUpdates() {
  return invoke<UpdateStatus>('check_for_updates');
}

export function installApplicationUpdate() {
  return invoke<void>('install_update');
}

export function openUpdatePage() {
  return invoke<void>('open_update_page');
}

export function onUsageState(handler: PayloadHandler<UsageViewState>) {
  return onEvent('usage-state', handler);
}

export function onSettingsState(handler: PayloadHandler<SettingsViewState>) {
  return onEvent('settings-state', handler);
}

export function onCatalogState(handler: PayloadHandler<ProviderCatalog>) {
  return onEvent('catalog-state', handler);
}

export function onOpenScreen(handler: PayloadHandler<string>) {
  return onEvent('open-screen', handler);
}

export function onDashboardNavigate(handler: PayloadHandler<DashboardSection | string>) {
  return onEvent('dashboard-navigate', handler);
}

export function onMainWindowHidden(handler: PayloadHandler<void>) {
  return onEvent('main-window-hidden', handler);
}

export function onMainWindowMoved(handler: PayloadHandler<void>) {
  return onEvent('main-window-moved', handler);
}

export function onPanelHeightModeChanged(handler: PayloadHandler<PanelHeightMode>) {
  return onEvent('panel-height-mode-changed', handler);
}

export function onMiniHubAnchorChanged(handler: PayloadHandler<MiniHubAnchorEdge>) {
  return onEvent('minihub-anchor-changed', handler);
}

export function onMiniHubLayoutState(handler: PayloadHandler<MiniHubLayoutState>) {
  return onEvent('minihub-layout-state', handler);
}

export function onMiniHubCursorLeft(handler: PayloadHandler<void>) {
  return onEvent('minihub-cursor-left', handler);
}

export function onUpdateProgress(handler: PayloadHandler<UpdateProgress>) {
  return onEvent('update-progress', handler);
}
