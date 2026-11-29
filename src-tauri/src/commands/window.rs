use tauri::{AppHandle, Emitter, Manager};

use crate::{
    desktop_integration::DesktopIntegration,
    minihub::{
        begin_minihub_drag as start_minihub_drag,
        show_minihub_context_menu as open_minihub_context_menu, sync_minihub_layout_async,
        MiniHubAnchorEdge, MiniHubLayoutState,
    },
    window::{
        finish_native_panel_resize, fit_panel_to_content as fit_native_panel_to_content,
        hide_main_window, lock_native_panel_resize_axis, open_dashboard_window_blocking,
        panel_resize_edge, prepare_native_panel_resize, set_manual_panel_height,
        toggle_main_window, DashboardWindowCoordinator, PanelHeightMode, PanelResizeEdge,
        PanelResizeSession, MAIN_WINDOW,
    },
};

#[tauri::command]
pub async fn open_dashboard_window(app: AppHandle, section: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_dashboard_window_blocking(&app, section.as_deref())
    })
    .await
    .map_err(|_| "OpenQuota dashboard window task failed.".to_owned())?
}

#[tauri::command]
pub fn take_pending_dashboard_section(app: AppHandle) -> Option<String> {
    app.try_state::<DashboardWindowCoordinator>()
        .and_then(|coord| coord.take_pending_section())
}

#[tauri::command]
pub fn dismiss_main_window(app: AppHandle) {
    let integration = app.state::<DesktopIntegration>();
    if integration.exits_on_close() {
        if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
            finish_native_panel_resize(&window);
        }
        app.exit(0);
    } else if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        hide_main_window(&window);
    }
}

#[tauri::command]
pub fn get_panel_resize_edge(app: AppHandle) -> Result<PanelResizeEdge, String> {
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or("OpenQuota window is unavailable.")?;
    panel_resize_edge(&window)
}

#[tauri::command]
pub fn get_panel_height_mode(app: AppHandle) -> PanelHeightMode {
    app.state::<std::sync::Arc<PanelResizeSession>>().mode()
}

#[tauri::command]
pub fn fit_panel_to_content(app: AppHandle, height: f64) -> Result<bool, String> {
    if !height.is_finite() {
        return Ok(false);
    }
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or("OpenQuota window is unavailable.")?;
    fit_native_panel_to_content(&window, height.max(1.0))
}

#[tauri::command]
pub fn set_panel_height_automatic(app: AppHandle) -> Result<(), String> {
    app.state::<std::sync::Arc<PanelResizeSession>>()
        .set_automatic()?;
    let _ = app.emit("panel-height-mode-changed", PanelHeightMode::Automatic);
    Ok(())
}

#[tauri::command]
pub fn set_panel_height_manual(app: AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or("OpenQuota window is unavailable.")?;
    set_manual_panel_height(&window)
}

#[tauri::command]
pub fn begin_panel_resize(app: AppHandle) -> Result<PanelResizeEdge, String> {
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or("OpenQuota window is unavailable.")?;
    prepare_native_panel_resize(&window)
}

#[tauri::command]
pub fn lock_panel_resize_axis(app: AppHandle) -> Result<(), String> {
    let window = app
        .get_webview_window(MAIN_WINDOW)
        .ok_or("OpenQuota window is unavailable.")?;
    lock_native_panel_resize_axis(&window)
}

#[tauri::command]
pub fn quit_app(app: AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        finish_native_panel_resize(&window);
    }
    app.exit(0);
}

#[tauri::command]
pub async fn sync_minihub_layout(
    app: AppHandle,
    collapsed_width: f64,
    canvas_width: f64,
    height: f64,
    open_extra_width: f64,
) -> Result<MiniHubLayoutState, String> {
    if !collapsed_width.is_finite()
        || !canvas_width.is_finite()
        || !height.is_finite()
        || !open_extra_width.is_finite()
    {
        return Ok(MiniHubLayoutState {
            anchor: MiniHubAnchorEdge::Left,
            max_work_width: 1920.0,
        });
    }
    sync_minihub_layout_async(app, collapsed_width, canvas_width, height, open_extra_width).await
}

#[tauri::command]
pub async fn begin_minihub_drag(app: AppHandle) -> Result<(), String> {
    start_minihub_drag(app).await
}

#[tauri::command]
pub async fn show_minihub_context_menu(app: AppHandle) -> Result<(), String> {
    open_minihub_context_menu(app).await
}

#[tauri::command]
pub fn toggle_main_window_visibility(app: AppHandle) {
    toggle_main_window(&app);
}
