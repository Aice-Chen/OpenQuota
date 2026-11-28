use std::{
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use serde::Serialize;
use tauri::{
    webview::Color, AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

use crate::{models::ThemePreference, storage::Storage};

pub const MINIHUB_WINDOW: &str = "minihub";
const MINIHUB_DEFAULT_WIDTH: f64 = 320.0;
const MINIHUB_DEFAULT_HEIGHT: f64 = 68.0;
const MINIHUB_POSITION_SAVE_DELAY: Duration = Duration::from_millis(120);
const MINIHUB_DEFAULT_RIGHT_MARGIN: f64 = 20.0;
const MINIHUB_DEFAULT_TOP_MARGIN: f64 = 52.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MiniHubAnchorEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy)]
struct MiniHubGeometryState {
    collapsed_width_px: u32,
    max_expanded_width_px: u32,
    anchor: MiniHubAnchorEdge,
}

impl Default for MiniHubGeometryState {
    fn default() -> Self {
        Self {
            collapsed_width_px: 240,
            max_expanded_width_px: 380,
            anchor: MiniHubAnchorEdge::Left,
        }
    }
}

struct PendingMiniHubPosition {
    x: i32,
    y: i32,
}

pub struct MiniHubSession {
    saved_position: Arc<Mutex<Option<(i32, i32)>>>,
    geometry: Mutex<MiniHubGeometryState>,
    suppress_move_count: AtomicUsize,
    // Even = inactive, odd = active generation token.
    cursor_watch_state: AtomicU64,
    position_sender: Sender<PendingMiniHubPosition>,
    persistence: Arc<Mutex<()>>,
    storage: Arc<Storage>,
}

impl MiniHubSession {
    pub fn new(storage: Arc<Storage>) -> Self {
        let saved_position = Arc::new(Mutex::new(storage.load_minihub_position().ok().flatten()));
        let persistence = Arc::new(Mutex::new(()));
        let (position_sender, position_receiver) = mpsc::channel::<PendingMiniHubPosition>();
        let worker_persistence = persistence.clone();
        let worker_storage = storage.clone();
        let worker_saved = saved_position.clone();
        thread::spawn(move || {
            while let Ok(mut pending) = position_receiver.recv() {
                while let Ok(next) = position_receiver.recv_timeout(MINIHUB_POSITION_SAVE_DELAY) {
                    pending = next;
                }
                if let Ok(_guard) = worker_persistence.lock() {
                    if worker_saved
                        .lock()
                        .ok()
                        .is_some_and(|current| current.is_some())
                    {
                        let _ = worker_storage.save_minihub_position(pending.x, pending.y);
                    }
                }
            }
        });

        Self {
            saved_position,
            geometry: Mutex::new(MiniHubGeometryState::default()),
            suppress_move_count: AtomicUsize::new(0),
            cursor_watch_state: AtomicU64::new(0),
            position_sender,
            persistence,
            storage,
        }
    }

    pub fn saved_position(&self) -> Option<(i32, i32)> {
        self.saved_position.lock().ok().and_then(|pos| *pos)
    }

    fn set_saved_position(&self, x: i32, y: i32) {
        if x <= -16_000 || y <= -16_000 {
            return;
        }
        if let Ok(mut pos) = self.saved_position.lock() {
            *pos = Some((x, y));
        }
        let _ = self.position_sender.send(PendingMiniHubPosition { x, y });
    }

    pub(crate) fn clear_position(&self) -> Result<Option<(i32, i32)>, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?;
        let previous = self
            .saved_position
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?
            .take();
        self.storage
            .clear_minihub_position()
            .map_err(|_| "OpenQuota MiniHub state could not be saved.".to_owned())?;
        Ok(previous)
    }

    pub(crate) fn restore_position(&self, previous: Option<(i32, i32)>) {
        let Ok(_guard) = self.persistence.lock() else {
            return;
        };
        if let Ok(mut pos) = self.saved_position.lock() {
            *pos = previous;
        }
        match previous {
            Some((x, y)) => {
                let _ = self.storage.save_minihub_position(x, y);
            }
            None => {
                let _ = self.storage.clear_minihub_position();
            }
        }
    }

    fn is_move_suppressed(&self) -> bool {
        self.suppress_move_count.load(Ordering::SeqCst) > 0
    }

    fn with_suppressed_move<R>(&self, f: impl FnOnce() -> R) -> R {
        self.suppress_move_count.fetch_add(1, Ordering::SeqCst);
        let result = f();
        self.suppress_move_count.fetch_sub(1, Ordering::SeqCst);
        result
    }

    fn cancel_cursor_watch(&self) {
        let mut current = self.cursor_watch_state.load(Ordering::SeqCst);
        while current & 1 == 1 {
            match self.cursor_watch_state.compare_exchange_weak(
                current,
                current.wrapping_add(1),
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => break,
                Err(actual) => current = actual,
            }
        }
    }

    fn ensure_cursor_watch(&self) -> Option<u64> {
        let mut current = self.cursor_watch_state.load(Ordering::SeqCst);
        loop {
            if current & 1 == 1 {
                return None;
            }
            let next = current.wrapping_add(1);
            match self.cursor_watch_state.compare_exchange_weak(
                current,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return Some(next),
                Err(actual) => current = actual,
            }
        }
    }

    #[cfg(any(target_os = "windows", test))]
    fn is_cursor_watch_active(&self, generation: u64) -> bool {
        (generation & 1 == 1) && self.cursor_watch_state.load(Ordering::SeqCst) == generation
    }

    #[cfg(target_os = "windows")]
    fn release_cursor_watch_if_matching(&self, generation: u64) {
        if generation & 1 == 1 {
            let _ = self.cursor_watch_state.compare_exchange(
                generation,
                generation.wrapping_add(1),
                Ordering::SeqCst,
                Ordering::SeqCst,
            );
        }
    }
}

pub fn compute_minihub_anchor(
    collapsed_x: i32,
    max_expanded_width: u32,
    work_left: i32,
    work_width: u32,
) -> MiniHubAnchorEdge {
    let work_right = i64::from(work_left) + i64::from(work_width);
    if i64::from(collapsed_x) + i64::from(max_expanded_width) > work_right {
        MiniHubAnchorEdge::Right
    } else {
        MiniHubAnchorEdge::Left
    }
}

pub fn anchored_minihub_x(
    collapsed_x: i32,
    collapsed_width: u32,
    target_width: u32,
    anchor: MiniHubAnchorEdge,
    work_left: i32,
    work_width: u32,
) -> i32 {
    let raw_x = match anchor {
        MiniHubAnchorEdge::Left => i64::from(collapsed_x),
        MiniHubAnchorEdge::Right => {
            i64::from(collapsed_x) + i64::from(collapsed_width) - i64::from(target_width)
        }
    };
    let min_x = i64::from(work_left);
    let max_x = (min_x + i64::from(work_width) - i64::from(target_width)).max(min_x);
    raw_x.clamp(min_x, max_x) as i32
}

pub fn clamp_minihub_y(y: i32, height: u32, work_top: i32, work_height: u32) -> i32 {
    let min_y = i64::from(work_top);
    let max_y = (min_y + i64::from(work_height) - i64::from(height)).max(min_y);
    i64::from(y).clamp(min_y, max_y) as i32
}

fn apply_minihub_theme(window: &WebviewWindow, preference: ThemePreference) {
    let native_theme = match preference {
        ThemePreference::Dark => Some(Theme::Dark),
        ThemePreference::Light => Some(Theme::Light),
        ThemePreference::System => None,
    };
    let _ = window.set_theme(native_theme);
    let _ = window.set_background_color(Some(Color(0, 0, 0, 0)));
}

fn ensure_minihub_window(app: &AppHandle, theme: ThemePreference) -> Result<WebviewWindow, String> {
    if let Some(existing) = app.get_webview_window(MINIHUB_WINDOW) {
        apply_minihub_theme(&existing, theme);
        return Ok(existing);
    }

    let window = WebviewWindowBuilder::new(
        app,
        MINIHUB_WINDOW,
        WebviewUrl::App("index.html?view=minihub".into()),
    )
    .title("OpenQuota MiniHub")
    .inner_size(MINIHUB_DEFAULT_WIDTH, MINIHUB_DEFAULT_HEIGHT)
    .resizable(false)
    .maximizable(false)
    .minimizable(false)
    .fullscreen(false)
    .decorations(false)
    .transparent(true)
    .shadow(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .visible(false)
    .focused(false)
    .background_color(Color(0, 0, 0, 0))
    .build()
    .map_err(|error| format!("OpenQuota MiniHub window could not be created: {error}"))?;

    apply_minihub_theme(&window, theme);
    Ok(window)
}

pub fn sync_minihub_enabled(app: &AppHandle, enabled: bool, theme: ThemePreference) {
    if !enabled {
        if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
            session.cancel_cursor_watch();
        }
        if let Some(window) = app.get_webview_window(MINIHUB_WINDOW) {
            let _ = window.hide();
            crate::webview_memory::set_inactive(&window, true);
        }
        return;
    }

    let already_created = app.get_webview_window(MINIHUB_WINDOW).is_some();
    match ensure_minihub_window(app, theme) {
        Ok(window) => {
            crate::webview_memory::set_inactive(&window, false);
            if already_created {
                show_minihub_no_activate(&window);
            }
        }
        Err(error) => {
            crate::app_warn!("window", "{error}");
        }
    }
}

#[cfg(target_os = "windows")]
fn show_minihub_no_activate(window: &WebviewWindow) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
        SWP_SHOWWINDOW,
    };
    if let Ok(hwnd) = window.hwnd() {
        unsafe {
            SetWindowPos(
                hwnd.0 as _,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
            );
        }
        let _ = window.with_webview(|webview| unsafe {
            let _ = webview.controller().SetIsVisible(true);
        });
    } else {
        let _ = window.show();
    }
}

#[cfg(not(target_os = "windows"))]
fn show_minihub_no_activate(window: &WebviewWindow) {
    let _ = window.show();
}

struct MonitorWorkArea {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    scale: f64,
}

fn target_monitor_work_area(
    window: &WebviewWindow,
    reference: Option<(i32, i32)>,
) -> Option<MonitorWorkArea> {
    let monitors = window.available_monitors().unwrap_or_default();
    if let Some((rx, ry)) = reference {
        if let Some(matched) = monitors.iter().find(|m| {
            let w = m.work_area();
            let left = i64::from(w.position.x);
            let top = i64::from(w.position.y);
            let right = left + i64::from(w.size.width);
            let bottom = top + i64::from(w.size.height);
            i64::from(rx) >= left
                && i64::from(rx) < right
                && i64::from(ry) >= top
                && i64::from(ry) < bottom
        }) {
            let w = matched.work_area();
            return Some(MonitorWorkArea {
                left: w.position.x,
                top: w.position.y,
                width: w.size.width,
                height: w.size.height,
                scale: matched.scale_factor(),
            });
        }
    }
    let fallback = window
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| window.primary_monitor().ok().flatten())?;
    let w = fallback.work_area();
    Some(MonitorWorkArea {
        left: w.position.x,
        top: w.position.y,
        width: w.size.width,
        height: w.size.height,
        scale: fallback.scale_factor(),
    })
}

pub fn sync_minihub_layout(
    app: &AppHandle,
    collapsed_width: f64,
    max_expanded_width: f64,
    height: f64,
    expanded: bool,
) -> Result<MiniHubAnchorEdge, String> {
    let Some(window) = app.get_webview_window(MINIHUB_WINDOW) else {
        return Ok(MiniHubAnchorEdge::Left);
    };
    let session = app.state::<Arc<MiniHubSession>>();
    let saved = session.saved_position();
    let window_scale = window
        .scale_factor()
        .ok()
        .filter(|value| *value > 0.0)
        .unwrap_or(1.0);
    let work_info = target_monitor_work_area(&window, saved).unwrap_or(MonitorWorkArea {
        left: 0,
        top: 0,
        width: 1920,
        height: 1080,
        scale: window_scale,
    });
    let scale = if window_scale > 0.0 {
        window_scale
    } else {
        work_info.scale
    };

    // MiniHub uses undecorated, shadowless popup chrome (`decorations(false)`, `shadow(false)`),
    // so non-client frame overhead is strictly 0. Avoid reading `outer_size - inner_size`
    // dynamically, as transient WebView2 child mismatches would otherwise skew right-anchored x.
    let collapsed_px = (collapsed_width.max(64.0) * scale).ceil() as u32;
    let max_expanded_px = (max_expanded_width.max(collapsed_width).max(64.0) * scale).ceil() as u32;
    let height_px = (height.max(36.0) * scale).ceil() as u32;
    let target_width_px = if expanded {
        max_expanded_px
    } else {
        collapsed_px
    };

    let work_left = work_info.left;
    let work_top = work_info.top;
    let work_width = work_info.width;
    let work_height = work_info.height;
    let monitor_scale = work_info.scale;

    let (base_collapsed_x, base_y) = match saved {
        Some((sx, sy)) => {
            let clamped_x = anchored_minihub_x(
                sx,
                collapsed_px,
                collapsed_px,
                MiniHubAnchorEdge::Left,
                work_left,
                work_width,
            );
            let clamped_y = clamp_minihub_y(sy, height_px, work_top, work_height);
            (clamped_x, clamped_y)
        }
        None => {
            let right_margin = (MINIHUB_DEFAULT_RIGHT_MARGIN * monitor_scale).round() as i64;
            let top_margin = (MINIHUB_DEFAULT_TOP_MARGIN * monitor_scale).round() as i64;
            let default_x = (i64::from(work_left) + i64::from(work_width)
                - i64::from(collapsed_px)
                - right_margin)
                .max(i64::from(work_left)) as i32;
            let default_y = clamp_minihub_y(
                (i64::from(work_top) + top_margin) as i32,
                height_px,
                work_top,
                work_height,
            );
            session.set_saved_position(default_x, default_y);
            (default_x, default_y)
        }
    };

    let anchor = compute_minihub_anchor(base_collapsed_x, max_expanded_px, work_left, work_width);
    let target_x = anchored_minihub_x(
        base_collapsed_x,
        collapsed_px,
        target_width_px,
        anchor,
        work_left,
        work_width,
    );

    if let Ok(mut geom) = session.geometry.lock() {
        *geom = MiniHubGeometryState {
            collapsed_width_px: collapsed_px,
            max_expanded_width_px: max_expanded_px,
            anchor,
        };
    }

    let enabled = app
        .try_state::<Arc<crate::settings::SettingsService>>()
        .is_some_and(|settings| settings.get().mini_hub_enabled);

    session.with_suppressed_move(|| {
        apply_minihub_rect(
            &window,
            target_x,
            base_y,
            target_width_px,
            height_px,
            enabled,
        )
    })?;

    if expanded && enabled {
        spawn_minihub_cursor_leave_watcher(&window, session.inner());
    } else {
        session.cancel_cursor_watch();
    }

    Ok(anchor)
}

#[cfg(target_os = "windows")]
fn is_primary_mouse_button_down() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
    let vkey = if unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0 {
        i32::from(VK_RBUTTON)
    } else {
        i32::from(VK_LBUTTON)
    };
    (unsafe { GetAsyncKeyState(vkey) } as u16 & 0x8000) != 0
}

#[cfg(target_os = "windows")]
fn is_cursor_over_minihub_hwnd(hwnd: *mut core::ffi::c_void) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowRect, IsChild, WindowFromPoint,
    };

    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return true;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rect) == 0 {
            return false;
        }
        let inside_rect = pt.x >= rect.left - 2
            && pt.x <= rect.right + 2
            && pt.y >= rect.top - 2
            && pt.y <= rect.bottom + 2;
        if !inside_rect {
            return false;
        }
        let hit = WindowFromPoint(pt);
        if hit.is_null() {
            return false;
        }
        hit == hwnd || IsChild(hwnd, hit) != 0
    }
}

#[cfg(target_os = "windows")]
fn spawn_minihub_cursor_leave_watcher(window: &WebviewWindow, session: &Arc<MiniHubSession>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    let Some(generation) = session.ensure_cursor_watch() else {
        return;
    };
    let window_clone = window.clone();
    let session_clone = session.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(80));
        loop {
            if !session_clone.is_cursor_watch_active(generation) {
                return;
            }
            let Ok(raw_hwnd) = window_clone.hwnd() else {
                session_clone.release_cursor_watch_if_matching(generation);
                return;
            };
            let hwnd = raw_hwnd.0 as _;
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                session_clone.release_cursor_watch_if_matching(generation);
                return;
            }
            if !is_primary_mouse_button_down() && !is_cursor_over_minihub_hwnd(hwnd) {
                thread::sleep(Duration::from_millis(45));
                if !session_clone.is_cursor_watch_active(generation) {
                    return;
                }
                if !is_primary_mouse_button_down() && !is_cursor_over_minihub_hwnd(hwnd) {
                    let _ = window_clone.emit("minihub-cursor-left", ());
                }
            }
            thread::sleep(Duration::from_millis(60));
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn spawn_minihub_cursor_leave_watcher(_window: &WebviewWindow, session: &Arc<MiniHubSession>) {
    let _ = session.ensure_cursor_watch();
    session.cancel_cursor_watch();
}

#[cfg(target_os = "windows")]
fn apply_minihub_rect(
    window: &WebviewWindow,
    x: i32,
    y: i32,
    width_px: u32,
    height_px: u32,
    show: bool,
) -> Result<(), String> {
    use windows::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER, SWP_SHOWWINDOW,
    };

    let w_i32 = i32::try_from(width_px).unwrap_or(i32::MAX);
    let h_i32 = i32::try_from(height_px).unwrap_or(i32::MAX);
    let hwnd = window
        .hwnd()
        .map_err(|_| "OpenQuota MiniHub native window is unavailable.")?
        .0 as _;
    let mut flags = SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if show {
        flags |= SWP_SHOWWINDOW;
    }
    // Synchronously position & resize the top-level HWND on the main STA thread without
    // `tao::Window::set_size` (which uses `SWP_ASYNCWINDOWPOS` and can race with `SetWindowPos`).
    let ok = unsafe { SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_i32, h_i32, flags) };
    if ok == 0 {
        return Err("OpenQuota MiniHub window could not be positioned.".to_owned());
    }
    // Also synchronously resize Wry's intermediate child container HWND (`WRY_WEBVIEW`) and
    // the DirectComposition WebView2 controller bounds so neither clips expanded content.
    let _ = window.with_webview(move |webview| unsafe {
        let mut child_hwnd = windows::Win32::Foundation::HWND::default();
        if webview.controller().ParentWindow(&mut child_hwnd).is_ok() && !child_hwnd.0.is_null() {
            let _ = SetWindowPos(
                child_hwnd.0 as _,
                std::ptr::null_mut(),
                0,
                0,
                w_i32,
                h_i32,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
            );
        }
        let bounds = RECT {
            left: 0,
            top: 0,
            right: w_i32,
            bottom: h_i32,
        };
        let _ = webview.controller().SetBounds(bounds);
        let _ = webview.controller().NotifyParentWindowPositionChanged();
        if show {
            let _ = webview.controller().SetIsVisible(true);
        }
    });
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn apply_minihub_rect(
    window: &WebviewWindow,
    x: i32,
    y: i32,
    width_px: u32,
    height_px: u32,
    show: bool,
) -> Result<(), String> {
    let _ = window.set_size(tauri::PhysicalSize::new(width_px, height_px));
    let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    if show {
        let _ = window.show();
    }
    Ok(())
}

pub fn handle_minihub_window_event(window: &Window, event: &WindowEvent) {
    match event {
        WindowEvent::Moved(position) => {
            if window.is_minimized().unwrap_or(false)
                || position.x <= -16_000
                || position.y <= -16_000
            {
                return;
            }
            let Some(session) = window.app_handle().try_state::<Arc<MiniHubSession>>() else {
                return;
            };
            if session.is_move_suppressed() {
                return;
            }
            let outer_width = window.outer_size().map(|s| s.width).unwrap_or(0);
            let mut anchor_changed: Option<MiniHubAnchorEdge> = None;
            let collapsed_x = if let Ok(mut geom) = session.geometry.lock() {
                let cx = match geom.anchor {
                    MiniHubAnchorEdge::Left => position.x,
                    MiniHubAnchorEdge::Right if outer_width > geom.collapsed_width_px => {
                        position.x
                            + i32::try_from(outer_width - geom.collapsed_width_px).unwrap_or(0)
                    }
                    MiniHubAnchorEdge::Right => position.x,
                };
                if let Some(monitor) = window.current_monitor().ok().flatten() {
                    let work = monitor.work_area();
                    let next_anchor = compute_minihub_anchor(
                        cx,
                        geom.max_expanded_width_px,
                        work.position.x,
                        work.size.width,
                    );
                    if next_anchor != geom.anchor {
                        geom.anchor = next_anchor;
                        anchor_changed = Some(next_anchor);
                    }
                }
                cx
            } else {
                position.x
            };
            session.set_saved_position(collapsed_x, position.y);
            if let Some(next_anchor) = anchor_changed {
                let _ = window
                    .app_handle()
                    .emit("minihub-anchor-changed", next_anchor);
            }
        }
        WindowEvent::ThemeChanged(theme) => {
            let app = window.app_handle();
            let preference = app
                .try_state::<Arc<crate::settings::SettingsService>>()
                .map(|s| s.get().theme);
            if preference == Some(ThemePreference::System) {
                if let Some(webview) = app.get_webview_window(MINIHUB_WINDOW) {
                    let _ = webview.set_theme(Some(*theme));
                    let _ = webview.set_background_color(Some(Color(0, 0, 0, 0)));
                }
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            api.prevent_close();
            if let Some(session) = window.app_handle().try_state::<Arc<MiniHubSession>>() {
                session.cancel_cursor_watch();
            }
            let _ = window.hide();
            if let Some(webview) = window.app_handle().get_webview_window(MINIHUB_WINDOW) {
                crate::webview_memory::set_inactive(&webview, true);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use tempfile::tempdir;

    use super::{
        anchored_minihub_x, clamp_minihub_y, compute_minihub_anchor, MiniHubAnchorEdge,
        MiniHubSession,
    };
    use crate::storage::Storage;

    #[test]
    fn computes_left_or_right_anchor_from_expanded_overflow() {
        assert_eq!(
            compute_minihub_anchor(120, 400, 0, 1920),
            MiniHubAnchorEdge::Left
        );
        assert_eq!(
            compute_minihub_anchor(1600, 400, 0, 1920),
            MiniHubAnchorEdge::Right
        );
    }

    #[test]
    fn keeps_right_edge_pinned_when_expanding_near_right_work_area_boundary() {
        // Collapsed [1660..1900] (width 240). Expanding to 410 keeps right edge at 1900 -> x = 1490.
        assert_eq!(
            anchored_minihub_x(1660, 240, 240, MiniHubAnchorEdge::Right, 0, 1920),
            1660
        );
        assert_eq!(
            anchored_minihub_x(1660, 240, 410, MiniHubAnchorEdge::Right, 0, 1920),
            1490
        );
        // Left anchor keeps left edge at 100.
        assert_eq!(
            anchored_minihub_x(100, 240, 410, MiniHubAnchorEdge::Left, 0, 1920),
            100
        );
    }

    #[test]
    fn clamps_vertical_position_within_monitor_work_area() {
        assert_eq!(clamp_minihub_y(-20, 64, 0, 1040), 0);
        assert_eq!(clamp_minihub_y(1200, 64, 0, 1040), 976);
    }

    #[test]
    fn persists_and_rolls_back_minihub_position() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        storage.save_minihub_position(1420, 68).unwrap();

        let session = MiniHubSession::new(storage.clone());
        assert_eq!(session.saved_position(), Some((1420, 68)));

        let cleared = session.clear_position().unwrap();
        assert_eq!(cleared, Some((1420, 68)));
        assert_eq!(session.saved_position(), None);
        assert_eq!(storage.load_minihub_position().unwrap(), None);

        session.restore_position(cleared);
        assert_eq!(session.saved_position(), Some((1420, 68)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((1420, 68)));
    }

    #[test]
    fn cursor_watch_stays_single_flight_while_expanded_and_rearms_after_collapse() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        let session = MiniHubSession::new(storage);

        let gen1 = session
            .ensure_cursor_watch()
            .expect("first expand starts watch");
        assert!(session.is_cursor_watch_active(gen1));
        // Repeated expanded layout syncs reuse the active watcher instead of spawning duplicates
        assert_eq!(session.ensure_cursor_watch(), None);
        assert!(session.is_cursor_watch_active(gen1));

        // Collapsing cancels gen1 and allows the next expansion to start a fresh watcher
        session.cancel_cursor_watch();
        assert!(!session.is_cursor_watch_active(gen1));

        let gen2 = session
            .ensure_cursor_watch()
            .expect("re-expand starts fresh watch");
        assert_ne!(gen1, gen2);
        assert!(session.is_cursor_watch_active(gen2));
    }
}
