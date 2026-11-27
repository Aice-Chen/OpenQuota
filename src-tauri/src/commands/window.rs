use tauri::{AppHandle, Emitter, Manager};

use crate::{
    desktop_integration::DesktopIntegration,
    minihub::{sync_minihub_layout as apply_minihub_layout, MiniHubAnchorEdge},
    window::{
        finish_native_panel_resize, fit_panel_to_content as fit_native_panel_to_content,
        hide_main_window, lock_native_panel_resize_axis, panel_resize_edge,
        prepare_native_panel_resize, set_manual_panel_height, toggle_main_window, PanelHeightMode,
        PanelResizeEdge, PanelResizeSession, MAIN_WINDOW,
    },
};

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
    max_expanded_width: f64,
    height: f64,
    expanded: bool,
) -> Result<MiniHubAnchorEdge, String> {
    if !collapsed_width.is_finite() || !max_expanded_width.is_finite() || !height.is_finite() {
        return Ok(MiniHubAnchorEdge::Left);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app_for_main = app.clone();
    app.run_on_main_thread(move || {
        let result = apply_minihub_layout(
            &app_for_main,
            collapsed_width,
            max_expanded_width,
            height,
            expanded,
        );
        let _ = tx.send(result);
    })
    .map_err(|_| "OpenQuota MiniHub layout could not be scheduled.".to_owned())?;
    rx.await
        .map_err(|_| "OpenQuota MiniHub layout could not be completed.".to_owned())?
}

#[tauri::command]
pub fn toggle_main_window_visibility(app: AppHandle) {
    toggle_main_window(&app);
}
