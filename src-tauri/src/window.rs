use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Sender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use serde::Serialize;
use tauri::{
    webview::Color, AppHandle, Emitter, LogicalSize, Manager, PhysicalPosition, Theme,
    WebviewWindow, Window, WindowEvent,
};
use tauri_plugin_positioner::{Position, WindowExt};

use crate::{
    desktop_integration::DesktopIntegration,
    models::{ThemePreference, WindowMode},
    popup::PopupDismissGuard,
    settings::SettingsService,
    storage::Storage,
};

pub const MAIN_WINDOW: &str = "main";
pub const DASHBOARD_WINDOW: &str = "dashboard";
pub const DASHBOARD_DEFAULT_WIDTH: f64 = 1000.0;
pub const DASHBOARD_DEFAULT_HEIGHT: f64 = 680.0;
pub const DASHBOARD_MIN_WIDTH: f64 = 860.0;
pub const DASHBOARD_MIN_HEIGHT: f64 = 560.0;
pub const PANEL_WIDTH: f64 = 320.0;

#[derive(Default)]
pub struct DashboardWindowCoordinator {
    lifecycle_lock: Mutex<()>,
    closing: AtomicBool,
    pending_section: Mutex<Option<String>>,
}

impl DashboardWindowCoordinator {
    pub fn set_pending_section(&self, section: &str) {
        if let Ok(mut guard) = self.pending_section.lock() {
            *guard = Some(section.to_owned());
        }
    }

    pub fn take_pending_section(&self) -> Option<String> {
        self.pending_section
            .lock()
            .ok()
            .and_then(|mut guard| guard.take())
    }

    pub fn mark_closing(&self, closing: bool) {
        self.closing.store(closing, Ordering::SeqCst);
    }

    pub fn is_closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }
}
pub const PANEL_MIN_HEIGHT: u32 = 240;
const PANEL_SCREEN_FRACTION: f64 = 0.85;
const PANEL_RESIZE_SAVE_DELAY: Duration = Duration::from_millis(120);
const LIGHT_PANEL_SURFACE: Color = Color(0xff, 0xff, 0xff, 0xff);
const DARK_PANEL_SURFACE: Color = Color(0x1d, 0x1d, 0x1f, 0xff);
const DARK_DASHBOARD_SURFACE: Color = Color(0x14, 0x14, 0x17, 0xff);

#[derive(Clone, Copy)]
struct PendingPanelHeight {
    generation: u64,
    height: u32,
}

#[derive(Clone, Copy)]
struct PinnedPositionState {
    position: Option<(i32, i32)>,
    locked_edge: Option<PanelResizeEdge>,
    generation: u64,
}

pub(crate) struct PinnedPositionResetToken {
    previous_position: Option<(i32, i32)>,
    previous_locked_edge: Option<PanelResizeEdge>,
    generation: u64,
}

struct PendingPinnedPosition {
    generation: u64,
    x: i32,
    y: i32,
    notify: Option<Box<dyn FnOnce() + Send>>,
}

pub struct PanelResizeSession {
    active: AtomicBool,
    automatic: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    gesture_id: AtomicU64,
    gesture_origin: Mutex<Option<(bool, u32)>>,
    latest_height: Mutex<Option<u32>>,
    pinned_state: Arc<Mutex<PinnedPositionState>>,
    suppress_move_count: AtomicUsize,
    height_sender: Sender<PendingPanelHeight>,
    position_sender: Sender<PendingPinnedPosition>,
    persistence: Arc<Mutex<()>>,
    storage: Arc<Storage>,
}

pub(crate) struct PanelResetToken {
    previous_height: Option<u32>,
    generation: u64,
}

impl PanelResizeSession {
    pub fn new(storage: Arc<Storage>) -> Self {
        let automatic = Arc::new(AtomicBool::new(
            storage.load_panel_height().ok().flatten().is_none(),
        ));
        let generation = Arc::new(AtomicU64::new(0));
        let persistence = Arc::new(Mutex::new(()));
        let (height_sender, height_receiver) = mpsc::channel::<PendingPanelHeight>();
        let worker_automatic = automatic.clone();
        let worker_generation = generation.clone();
        let worker_persistence = persistence.clone();
        let worker_storage = storage.clone();
        thread::spawn(move || {
            while let Ok(mut pending) = height_receiver.recv() {
                while let Ok(next) = height_receiver.recv_timeout(PANEL_RESIZE_SAVE_DELAY) {
                    pending = next;
                }
                let Ok(_guard) = worker_persistence.lock() else {
                    continue;
                };
                if pending.generation == worker_generation.load(Ordering::SeqCst)
                    && !worker_automatic.load(Ordering::SeqCst)
                {
                    let _ = worker_storage.save_panel_height(pending.height);
                }
            }
        });
        let pinned_state = Arc::new(Mutex::new(PinnedPositionState {
            position: storage.load_pinned_position().ok().flatten(),
            locked_edge: None,
            generation: 0,
        }));
        let (position_sender, position_receiver) = mpsc::channel::<PendingPinnedPosition>();
        let pos_persistence = persistence.clone();
        let pos_storage = storage.clone();
        let pos_state = pinned_state.clone();
        thread::spawn(move || {
            while let Ok(first) = position_receiver.recv() {
                let mut callbacks: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
                if let Some(cb) = first.notify {
                    callbacks.push(cb);
                }
                let mut pending = (first.generation, first.x, first.y);
                while let Ok(next) = position_receiver.recv_timeout(PANEL_RESIZE_SAVE_DELAY) {
                    if let Some(cb) = next.notify {
                        callbacks.push(cb);
                    }
                    pending = (next.generation, next.x, next.y);
                }
                if let Ok(_guard) = pos_persistence.lock() {
                    let should_write = pos_state.lock().ok().is_some_and(|state| {
                        state.generation == pending.0
                            && state.position == Some((pending.1, pending.2))
                    });
                    if should_write {
                        let _ = pos_storage.save_pinned_position(pending.1, pending.2);
                    }
                }
                for notify in callbacks {
                    notify();
                }
            }
        });
        Self {
            active: AtomicBool::new(false),
            automatic,
            generation,
            gesture_id: AtomicU64::new(0),
            gesture_origin: Mutex::new(None),
            latest_height: Mutex::new(None),
            pinned_state,
            suppress_move_count: AtomicUsize::new(0),
            height_sender,
            position_sender,
            persistence,
            storage,
        }
    }

    fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    #[cfg(target_os = "windows")]
    fn is_gesture_active(&self, expected_gesture_id: u64) -> bool {
        self.active.load(Ordering::SeqCst)
            && self.gesture_id.load(Ordering::SeqCst) == expected_gesture_id
    }

    fn begin(&self, height: u32) -> u64 {
        let id = self.gesture_id.fetch_add(1, Ordering::SeqCst) + 1;
        let was_automatic = self.automatic.load(Ordering::SeqCst);
        self.active.store(true, Ordering::SeqCst);
        if let Ok(mut origin) = self.gesture_origin.lock() {
            *origin = Some((was_automatic, height));
        }
        if let Ok(mut latest) = self.latest_height.lock() {
            *latest = None;
        }
        id
    }

    #[cfg(target_os = "windows")]
    fn finish_if_gesture(&self, expected_gesture_id: u64, current_height: Option<u32>) -> bool {
        if !self.is_gesture_active(expected_gesture_id) {
            return false;
        }
        self.finish(current_height);
        true
    }

    pub fn finish(&self, current_height: Option<u32>) {
        let was_active = self.active.swap(false, Ordering::SeqCst);
        let _ = self
            .gesture_origin
            .lock()
            .ok()
            .and_then(|mut origin| origin.take());
        let recorded_height = self
            .latest_height
            .lock()
            .ok()
            .and_then(|mut height| height.take());
        if !was_active || self.automatic.load(Ordering::SeqCst) {
            return;
        }
        let Some(height) = recorded_height.or(current_height) else {
            return;
        };
        let Ok(_guard) = self.persistence.lock() else {
            return;
        };
        if !self.automatic.load(Ordering::SeqCst) && self.storage.save_panel_height(height).is_ok()
        {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    pub fn set_manual(&self, height: u32) -> Result<(), String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.")?;
        self.storage
            .save_panel_height(height)
            .map_err(|_| "OpenQuota panel state could not be saved.".to_owned())?;
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.automatic.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn record(&self, height: u32) -> bool {
        if !self.active.load(Ordering::SeqCst) {
            return false;
        }
        let mut transitioned_to_manual = false;
        if self.automatic.load(Ordering::SeqCst) {
            let initial_height = self
                .gesture_origin
                .lock()
                .ok()
                .and_then(|origin| origin.map(|(_, initial)| initial));
            if initial_height.is_some_and(|initial| height.abs_diff(initial) <= 1) {
                return false;
            }
            if self.set_manual(height).is_ok() {
                transitioned_to_manual = true;
            } else {
                return false;
            }
        }
        if let Ok(mut latest) = self.latest_height.lock() {
            *latest = Some(height);
        }
        let _ = self.height_sender.send(PendingPanelHeight {
            generation: self.generation.load(Ordering::SeqCst),
            height,
        });
        transitioned_to_manual
    }

    pub fn mode(&self) -> PanelHeightMode {
        if self.automatic.load(Ordering::SeqCst) {
            PanelHeightMode::Automatic
        } else {
            PanelHeightMode::Manual
        }
    }

    fn allows_automatic_fit(&self) -> bool {
        self.automatic.load(Ordering::SeqCst) && !self.active.load(Ordering::SeqCst)
    }

    pub fn set_automatic(&self) -> Result<(), String> {
        self.begin_automatic_reset().map(|_| ())
    }

    pub(crate) fn begin_automatic_reset(&self) -> Result<PanelResetToken, String> {
        let mut latest = self
            .latest_height
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.".to_owned())?;
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.")?;
        let previous_height = self
            .storage
            .load_panel_height()
            .map_err(|_| "OpenQuota panel state could not be loaded.".to_owned())?;
        self.storage
            .clear_panel_height()
            .map_err(|_| "OpenQuota panel state could not be saved.".to_owned())?;
        self.active.store(false, Ordering::SeqCst);
        self.gesture_id.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut origin) = self.gesture_origin.lock() {
            *origin = None;
        }
        *latest = None;
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.automatic.store(true, Ordering::SeqCst);
        Ok(PanelResetToken {
            previous_height,
            generation,
        })
    }

    pub(crate) fn rollback_automatic_reset(&self, token: PanelResetToken) -> Result<bool, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.")?;
        if self.generation.load(Ordering::SeqCst) != token.generation
            || !self.automatic.load(Ordering::SeqCst)
        {
            return Ok(false);
        }
        if let Some(height) = token.previous_height {
            self.storage
                .save_panel_height(height)
                .map_err(|_| "OpenQuota panel state could not be restored.".to_owned())?;
            self.automatic.store(false, Ordering::SeqCst);
        } else {
            self.storage
                .clear_panel_height()
                .map_err(|_| "OpenQuota panel state could not be restored.".to_owned())?;
            self.automatic.store(true, Ordering::SeqCst);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        Ok(true)
    }

    fn saved_height(&self) -> Option<u32> {
        self.storage.load_panel_height().ok().flatten()
    }

    pub fn pinned_position(&self) -> Option<(i32, i32)> {
        self.pinned_state.lock().ok().and_then(|s| s.position)
    }

    pub fn locked_resize_edge(&self) -> Option<PanelResizeEdge> {
        self.pinned_state.lock().ok().and_then(|s| s.locked_edge)
    }

    pub fn set_locked_resize_edge(&self, edge: Option<PanelResizeEdge>) {
        if let Ok(mut state) = self.pinned_state.lock() {
            state.locked_edge = edge;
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

    pub fn record_user_move(
        &self,
        x: i32,
        y: i32,
        edge: Option<PanelResizeEdge>,
        notify: Option<Box<dyn FnOnce() + Send>>,
    ) {
        if self.is_move_suppressed() || x <= -16_000 || y <= -16_000 {
            return;
        }
        if let Ok(mut state) = self.pinned_state.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.position = Some((x, y));
            if let Some(edge) = edge {
                state.locked_edge = Some(edge);
            }
            let _ = self.position_sender.send(PendingPinnedPosition {
                generation: state.generation,
                x,
                y,
                notify,
            });
        }
    }

    fn update_pinned_position_if_set(&self, x: i32, y: i32) {
        if x <= -16_000 || y <= -16_000 {
            return;
        }
        if let Ok(mut state) = self.pinned_state.lock() {
            if state.position.is_some() && state.position != Some((x, y)) {
                state.generation = state.generation.wrapping_add(1);
                state.position = Some((x, y));
                let _ = self.position_sender.send(PendingPinnedPosition {
                    generation: state.generation,
                    x,
                    y,
                    notify: None,
                });
            }
        }
    }

    fn save_pinned_position_now(&self, x: i32, y: i32) {
        if x <= -16_000 || y <= -16_000 {
            return;
        }
        if let Ok(mut state) = self.pinned_state.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.position = Some((x, y));
            let _ = self.position_sender.send(PendingPinnedPosition {
                generation: state.generation,
                x,
                y,
                notify: None,
            });
        }
    }

    pub(crate) fn clear_pinned_position(&self) -> Result<(), String> {
        self.begin_pinned_position_reset().map(|_| ())
    }

    pub(crate) fn begin_pinned_position_reset(&self) -> Result<PinnedPositionResetToken, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.".to_owned())?;
        let mut state = self
            .pinned_state
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.".to_owned())?;
        let previous_position = state.position;
        let previous_locked_edge = state.locked_edge;
        self.storage
            .clear_pinned_position()
            .map_err(|_| "OpenQuota panel state could not be saved.".to_owned())?;
        state.generation = state.generation.wrapping_add(1);
        state.position = None;
        state.locked_edge = None;
        Ok(PinnedPositionResetToken {
            previous_position,
            previous_locked_edge,
            generation: state.generation,
        })
    }

    pub(crate) fn rollback_pinned_position_reset(
        &self,
        token: PinnedPositionResetToken,
    ) -> Result<bool, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.".to_owned())?;
        let mut state = self
            .pinned_state
            .lock()
            .map_err(|_| "OpenQuota panel state is unavailable.".to_owned())?;
        if state.generation != token.generation {
            return Ok(false);
        }
        match token.previous_position {
            Some((x, y)) => self
                .storage
                .save_pinned_position(x, y)
                .map_err(|_| "OpenQuota panel state could not be restored.".to_owned())?,
            None => self
                .storage
                .clear_pinned_position()
                .map_err(|_| "OpenQuota panel state could not be restored.".to_owned())?,
        }
        state.position = token.previous_position;
        state.locked_edge = token.previous_locked_edge;
        state.generation = state.generation.wrapping_add(1);
        Ok(true)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelHeightMode {
    Automatic,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelResizeEdge {
    Top,
    Bottom,
}

fn panel_surface_color(preference: ThemePreference, system_theme: Theme) -> Color {
    match preference {
        ThemePreference::Dark => DARK_PANEL_SURFACE,
        ThemePreference::Light => LIGHT_PANEL_SURFACE,
        ThemePreference::System if system_theme == Theme::Dark => DARK_PANEL_SURFACE,
        ThemePreference::System => LIGHT_PANEL_SURFACE,
    }
}

fn dashboard_surface_color(preference: ThemePreference, system_theme: Theme) -> Color {
    match preference {
        ThemePreference::Dark => DARK_DASHBOARD_SURFACE,
        ThemePreference::Light => LIGHT_PANEL_SURFACE,
        ThemePreference::System if system_theme == Theme::Dark => DARK_DASHBOARD_SURFACE,
        ThemePreference::System => LIGHT_PANEL_SURFACE,
    }
}

fn apply_panel_surface_for_theme(
    window: &WebviewWindow,
    preference: ThemePreference,
    system_theme: Theme,
) -> tauri::Result<()> {
    window.set_background_color(Some(panel_surface_color(preference, system_theme)))
}

fn apply_dashboard_surface_for_theme(
    window: &WebviewWindow,
    preference: ThemePreference,
    system_theme: Theme,
) -> tauri::Result<()> {
    window.set_background_color(Some(dashboard_surface_color(preference, system_theme)))
}

pub fn apply_panel_surface(
    window: &WebviewWindow,
    preference: ThemePreference,
) -> tauri::Result<()> {
    clear_panel_size_constraints(window);
    let native_theme = match preference {
        ThemePreference::Dark => Some(Theme::Dark),
        ThemePreference::Light => Some(Theme::Light),
        ThemePreference::System => None,
    };
    window.set_theme(native_theme)?;
    apply_panel_surface_for_theme(window, preference, window.theme().unwrap_or(Theme::Light))
}

pub fn apply_dashboard_surface(
    window: &WebviewWindow,
    preference: ThemePreference,
) -> tauri::Result<()> {
    let native_theme = match preference {
        ThemePreference::Dark => Some(Theme::Dark),
        ThemePreference::Light => Some(Theme::Light),
        ThemePreference::System => None,
    };
    window.set_theme(native_theme)?;
    apply_dashboard_surface_for_theme(window, preference, window.theme().unwrap_or(Theme::Light))
}

/// Brings the already-running application forward when a later launch is redirected to it by the
/// single-instance plugin. During an extremely tight simultaneous-launch race the callback can arrive
/// before setup has installed the popup state; the fallback still reveals and focuses the window, while
/// the normal path preserves tray positioning and cancels any pending focus-loss dismissal.
pub fn activate_existing_instance(app: &AppHandle) {
    if let Some(guard) = app.try_state::<PopupDismissGuard>() {
        guard.cancel_pending();
    }

    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    if app.try_state::<DesktopIntegration>().is_some() {
        show_main_window(&window);
        return;
    }

    crate::webview_memory::set_inactive(&window, false);
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

fn with_suppressed_window_move<R>(window: &WebviewWindow, f: impl FnOnce() -> R) -> R {
    if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
        session.with_suppressed_move(f)
    } else {
        f()
    }
}

fn clamp_rect_to_work_area(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    work_pos: (i32, i32),
    work_size: (u32, u32),
) -> (i32, i32) {
    let min_x = i64::from(work_pos.0);
    let max_x = (min_x + i64::from(work_size.0) - i64::from(width)).max(min_x);
    let min_y = i64::from(work_pos.1);
    let max_y = (min_y + i64::from(work_size.1) - i64::from(height)).max(min_y);
    (
        i64::from(x).clamp(min_x, max_x) as i32,
        i64::from(y).clamp(min_y, max_y) as i32,
    )
}

fn apply_saved_pinned_position(window: &WebviewWindow, saved: (i32, i32)) {
    let size = window
        .outer_size()
        .unwrap_or(tauri::PhysicalSize::new(320, PANEL_MIN_HEIGHT));
    let center_x = i64::from(saved.0) + i64::from(size.width) / 2;
    let center_y = i64::from(saved.1) + i64::from(size.height) / 2;
    let monitors = window.available_monitors().unwrap_or_default();
    let target_monitor = monitors
        .iter()
        .find(|monitor| {
            let work = monitor.work_area();
            let left = i64::from(work.position.x);
            let top = i64::from(work.position.y);
            let right = left + i64::from(work.size.width);
            let bottom = top + i64::from(work.size.height);
            center_x >= left && center_x < right && center_y >= top && center_y < bottom
        })
        .cloned()
        .or_else(|| {
            monitors.into_iter().min_by_key(|monitor| {
                let work = monitor.work_area();
                let (cx, cy) = clamp_rect_to_work_area(
                    saved.0,
                    saved.1,
                    size.width,
                    size.height,
                    (work.position.x, work.position.y),
                    (work.size.width, work.size.height),
                );
                let dx = i64::from(saved.0) - i64::from(cx);
                let dy = i64::from(saved.1) - i64::from(cy);
                dx.saturating_mul(dx).saturating_add(dy.saturating_mul(dy))
            })
        })
        .or_else(|| window.current_monitor().ok().flatten());

    let (clamped_x, clamped_y) = if let Some(monitor) = target_monitor {
        let work = monitor.work_area();
        clamp_rect_to_work_area(
            saved.0,
            saved.1,
            size.width,
            size.height,
            (work.position.x, work.position.y),
            (work.size.width, work.size.height),
        )
    } else {
        saved
    };

    with_suppressed_window_move(window, || {
        let _ = window.set_position(PhysicalPosition::new(clamped_x, clamped_y));
    });
    let _ = refresh_locked_resize_edge(window);
}

fn position_popup(window: &WebviewWindow) {
    with_suppressed_window_move(window, || {
        if cfg!(target_os = "linux") {
            let _ = window.center();
        } else {
            let _ = window
                .as_ref()
                .window()
                .move_window_constrained(Position::TrayCenter);
        }
    });
    let _ = refresh_locked_resize_edge(window);
}

pub fn show_main_window(window: &WebviewWindow) {
    finish_native_panel_resize(window);
    crate::webview_memory::set_inactive(window, false);
    let configured_width = configured_panel_width(window);
    let integration = window.app_handle().state::<DesktopIntegration>();
    let standalone = !integration.tray_available();
    if standalone {
        let _ = window.unminimize();
        let _ = ensure_window_width(window, configured_width);
        let _ = restore_manual_panel_height(window);
    } else if integration.is_floating() {
        let was_visible =
            window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
        let _ = window.unminimize();
        let _ = ensure_window_width(window, configured_width);
        let saved_pos = window
            .app_handle()
            .try_state::<Arc<PanelResizeSession>>()
            .and_then(|session| session.pinned_position());
        if let Some(saved) = saved_pos {
            apply_saved_pinned_position(window, saved);
        } else if !was_visible {
            position_popup(window);
        } else {
            ensure_locked_resize_edge(window);
        }
        let _ = restore_manual_panel_height(window);
    } else {
        let _ = ensure_window_width(window, configured_width);
        position_popup(window);
        let _ = restore_manual_panel_height(window);
    }
    let _ = window.show();
    let _ = window.set_focus();
}

fn set_window_chrome(window: &WebviewWindow, standalone: bool) -> tauri::Result<()> {
    window
        .set_resizable(false)
        .and_then(|_| window.set_skip_taskbar(!standalone))
        .and_then(|_| window.set_always_on_top(!standalone))
        .and_then(|_| window.set_decorations(false))
}

pub fn apply_window_mode(
    window: &WebviewWindow,
    mode: WindowMode,
    center_floating: bool,
) -> Result<(), String> {
    apply_window_mode_inner(window, mode, center_floating, true)
}

pub(crate) fn apply_window_mode_without_position_clear(
    window: &WebviewWindow,
    mode: WindowMode,
    center_floating: bool,
) -> Result<(), String> {
    apply_window_mode_inner(window, mode, center_floating, false)
}

fn apply_window_mode_inner(
    window: &WebviewWindow,
    mode: WindowMode,
    center_floating: bool,
    clear_pinned_on_popup: bool,
) -> Result<(), String> {
    let integration = window.app_handle().state::<DesktopIntegration>();
    let previous_floating = integration.is_floating();
    let standalone = !integration.tray_available();
    let floating = standalone || mode == WindowMode::Floating;
    let was_visible =
        window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);

    window
        .app_handle()
        .state::<PopupDismissGuard>()
        .cancel_pending();
    finish_native_panel_resize(window);
    if set_window_chrome(window, standalone).is_err() {
        let _ = set_window_chrome(window, standalone);
        return Err("OpenQuota window mode could not be changed.".to_owned());
    }

    integration.apply_window_mode(mode);
    window
        .app_handle()
        .state::<PopupDismissGuard>()
        .cancel_pending();
    let mut pending_pinned_save: Option<(i32, i32)> = None;
    let result = {
        crate::webview_memory::set_inactive(window, false);
        let _ = window.unminimize();
        let configured_width = configured_panel_width(window);
        let _ = ensure_window_width(window, configured_width);
        if standalone {
            if center_floating {
                with_suppressed_window_move(window, || {
                    let _ = window.center();
                });
            }
        } else if floating {
            if !previous_floating && was_visible {
                if let Ok(pos) = window.outer_position() {
                    pending_pinned_save = Some((pos.x, pos.y));
                }
                let _ = refresh_locked_resize_edge(window);
            } else {
                let saved_pos = window
                    .app_handle()
                    .try_state::<Arc<PanelResizeSession>>()
                    .and_then(|session| session.pinned_position());
                if let Some(saved) = saved_pos {
                    apply_saved_pinned_position(window, saved);
                } else if !was_visible {
                    position_popup(window);
                } else {
                    ensure_locked_resize_edge(window);
                }
            }
        } else if !was_visible {
            position_popup(window);
        } else {
            let _ = refresh_locked_resize_edge(window);
        }
        let _ = restore_manual_panel_height(window);
        window
            .show()
            .and_then(|_| window.set_focus())
            .map_err(|_| "OpenQuota window could not be shown.".to_owned())
    };
    if result.is_ok() {
        if let Some((x, y)) = pending_pinned_save {
            if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                session.save_pinned_position_now(x, y);
            }
        } else if !standalone && !floating && clear_pinned_on_popup {
            if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                let _ = session.clear_pinned_position();
            }
        }
    } else {
        integration.set_floating(previous_floating);
        let _ = set_window_chrome(window, standalone);
    }
    result
}

fn hide_main_native_window(window: &Window) {
    if window.hide().is_err() {
        return;
    }
    if let Some(webview) = window.app_handle().get_webview_window(MAIN_WINDOW) {
        crate::webview_memory::set_inactive(&webview, true);
    }
    let _ = window.app_handle().emit("main-window-hidden", ());
}

pub fn hide_main_window(window: &WebviewWindow) {
    finish_native_panel_resize(window);
    hide_main_native_window(&window.as_ref().window());
}

pub fn toggle_main_window(app: &AppHandle) {
    app.state::<PopupDismissGuard>().cancel_pending();

    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };

    let visible = window.is_visible().unwrap_or(false);
    let minimized = window.is_minimized().unwrap_or(false);
    if visible && !minimized {
        hide_main_window(&window);
    } else {
        show_main_window(&window);
    }
}

pub fn normalize_dashboard_section(section: Option<&str>) -> String {
    let Some(trimmed) = section.map(str::trim).filter(|s| !s.is_empty()) else {
        return "quotas".to_owned();
    };
    if let Some(raw_id) = trimmed
        .strip_prefix("services:")
        .or_else(|| trimmed.strip_prefix("provider:"))
    {
        let clean_id: String = raw_id
            .trim()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '@' | '_' | '-' | '.'))
            .collect();
        return if clean_id.is_empty() {
            "services".to_owned()
        } else {
            format!("services:{clean_id}")
        };
    }
    match trimmed {
        "quotas" | "overview" => "quotas".to_owned(),
        "usage" | "tokens" => "usage".to_owned(),
        "capacity" => "capacity".to_owned(),
        "services" | "customize" => "services".to_owned(),
        "settings" => "settings".to_owned(),
        _ => "quotas".to_owned(),
    }
}

pub fn open_dashboard_window_blocking(
    app: &AppHandle,
    section: Option<&str>,
) -> Result<(), String> {
    let target_section = normalize_dashboard_section(section);
    if let Some(guard) = app.try_state::<PopupDismissGuard>() {
        guard.cancel_pending();
    }
    if let Some(popup) = app.get_webview_window(MAIN_WINDOW) {
        let keep_popup = app
            .try_state::<DesktopIntegration>()
            .is_some_and(|integration| integration.is_floating());
        if !keep_popup {
            hide_main_window(&popup);
        }
    }

    let coordinator = app.state::<DashboardWindowCoordinator>();
    let _lifecycle_guard = coordinator
        .lifecycle_lock
        .lock()
        .map_err(|_| "OpenQuota dashboard window state is unavailable.".to_owned())?;
    coordinator.set_pending_section(&target_section);

    if coordinator.is_closing() {
        for _ in 0..25 {
            if app.get_webview_window(DASHBOARD_WINDOW).is_none() {
                coordinator.mark_closing(false);
                break;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    if let Some(existing) = app.get_webview_window(DASHBOARD_WINDOW) {
        let woke = !coordinator.is_closing()
            && existing.unminimize().is_ok()
            && existing.show().is_ok()
            && app.get_webview_window(DASHBOARD_WINDOW).is_some()
            && !coordinator.is_closing();
        if woke {
            let _ = existing.set_focus();
            let _ = app.emit("dashboard-navigate", &target_section);
            return Ok(());
        }
        for _ in 0..25 {
            if app.get_webview_window(DASHBOARD_WINDOW).is_none() {
                coordinator.mark_closing(false);
                break;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }

    coordinator.mark_closing(false);

    let preference = app
        .try_state::<Arc<SettingsService>>()
        .map(|settings| settings.get().theme)
        .unwrap_or(ThemePreference::System);
    let native_theme = match preference {
        ThemePreference::Dark => Some(Theme::Dark),
        ThemePreference::Light => Some(Theme::Light),
        ThemePreference::System => None,
    };
    let surface = dashboard_surface_color(preference, Theme::Dark);
    let url = format!("index.html?view=dashboard&section={target_section}");
    let mut builder =
        tauri::WebviewWindowBuilder::new(app, DASHBOARD_WINDOW, tauri::WebviewUrl::App(url.into()))
            .title("OpenQuota")
            .inner_size(DASHBOARD_DEFAULT_WIDTH, DASHBOARD_DEFAULT_HEIGHT)
            .min_inner_size(DASHBOARD_MIN_WIDTH, DASHBOARD_MIN_HEIGHT)
            .resizable(true)
            .decorations(false)
            .shadow(true)
            .skip_taskbar(false)
            .always_on_top(false)
            .background_color(surface)
            .center();
    if let Some(theme) = native_theme {
        builder = builder.theme(Some(theme));
    }
    let dashboard = builder
        .build()
        .map_err(|error| format!("OpenQuota dashboard window could not be opened: {error}"))?;
    let _ = apply_dashboard_surface_for_theme(
        &dashboard,
        preference,
        dashboard.theme().unwrap_or(Theme::Light),
    );
    let _ = dashboard.show();
    let _ = dashboard.set_focus();
    Ok(())
}

#[allow(dead_code)]
pub fn spawn_open_dashboard_window(app: AppHandle, section: Option<String>) {
    tauri::async_runtime::spawn_blocking(move || {
        if let Err(error) = open_dashboard_window_blocking(&app, section.as_deref()) {
            crate::app_warn!("window", "{error}");
        }
    });
}

#[allow(dead_code)]
pub fn open_screen(app: &AppHandle, screen: &str) {
    app.state::<PopupDismissGuard>().cancel_pending();
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        show_main_window(&window);
        let _ = app.emit("open-screen", screen);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct VerticalFrame {
    top: i32,
    height: u32,
}

fn panel_resize_edge_for_frames(
    current: VerticalFrame,
    work_area: VerticalFrame,
) -> PanelResizeEdge {
    let current_bottom = i64::from(current.top) + i64::from(current.height);
    let work_bottom = i64::from(work_area.top) + i64::from(work_area.height);
    let top_gap = (i64::from(current.top) - i64::from(work_area.top)).abs();
    let bottom_gap = (work_bottom - current_bottom).abs();
    if bottom_gap <= top_gap {
        PanelResizeEdge::Top
    } else {
        PanelResizeEdge::Bottom
    }
}

fn panel_resize_edge_for_context(
    current: VerticalFrame,
    work_area: VerticalFrame,
    floating: bool,
) -> PanelResizeEdge {
    if floating {
        PanelResizeEdge::Bottom
    } else {
        panel_resize_edge_for_frames(current, work_area)
    }
}

fn anchored_vertical_frame_for_edge(
    current: VerticalFrame,
    work_area: VerticalFrame,
    new_height: u32,
    edge: PanelResizeEdge,
) -> VerticalFrame {
    let current_bottom = i64::from(current.top) + i64::from(current.height);
    let work_top = i64::from(work_area.top);
    let work_bottom = work_top + i64::from(work_area.height);
    let raw_top = match edge {
        PanelResizeEdge::Top => current_bottom.saturating_sub(i64::from(new_height)),
        PanelResizeEdge::Bottom => i64::from(current.top),
    };
    let max_top = work_bottom
        .saturating_sub(i64::from(new_height))
        .max(work_top);
    let top = raw_top.clamp(work_top, max_top);
    VerticalFrame {
        top: top.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        height: new_height,
    }
}

#[cfg(test)]
fn anchored_vertical_frame(
    current: VerticalFrame,
    work_area: VerticalFrame,
    new_height: u32,
) -> VerticalFrame {
    anchored_vertical_frame_for_edge(
        current,
        work_area,
        new_height,
        panel_resize_edge_for_frames(current, work_area),
    )
}

fn compute_window_resize_edge(
    window: &Window,
    override_top: Option<i32>,
) -> Option<PanelResizeEdge> {
    let standalone = !window
        .app_handle()
        .state::<DesktopIntegration>()
        .tray_available();
    if standalone {
        return Some(PanelResizeEdge::Bottom);
    }
    let top = match override_top {
        Some(top) => top,
        None => window.outer_position().ok()?.y,
    };
    let size = window.outer_size().ok()?;
    let monitor = window.current_monitor().ok()??;
    let work_area = monitor.work_area();
    Some(panel_resize_edge_for_context(
        VerticalFrame {
            top,
            height: size.height,
        },
        VerticalFrame {
            top: work_area.position.y,
            height: work_area.size.height,
        },
        false,
    ))
}

fn refresh_locked_resize_edge(window: &WebviewWindow) -> Option<PanelResizeEdge> {
    let edge = compute_window_resize_edge(&window.as_ref().window(), None);
    if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
        session.set_locked_resize_edge(edge);
    }
    edge
}

fn ensure_locked_resize_edge(window: &WebviewWindow) {
    let already_locked = window
        .app_handle()
        .try_state::<Arc<PanelResizeSession>>()
        .and_then(|session| session.locked_resize_edge())
        .is_some();
    if !already_locked {
        let _ = refresh_locked_resize_edge(window);
    }
}

pub fn panel_resize_edge(window: &WebviewWindow) -> Result<PanelResizeEdge, String> {
    let standalone = !window
        .app_handle()
        .state::<DesktopIntegration>()
        .tray_available();
    if standalone {
        return Ok(PanelResizeEdge::Bottom);
    }
    if let Some(edge) = window
        .app_handle()
        .try_state::<Arc<PanelResizeSession>>()
        .and_then(|session| session.locked_resize_edge())
    {
        return Ok(edge);
    }
    refresh_locked_resize_edge(window).ok_or_else(|| "OpenQuota display is unavailable.".to_owned())
}

fn panel_maximum_height(window: &WebviewWindow) -> Result<u32, String> {
    let position = window
        .outer_position()
        .map_err(|_| "OpenQuota window position is unavailable.")?;
    let outer_size = window
        .outer_size()
        .map_err(|_| "OpenQuota window size is unavailable.")?;
    let inner_size = window
        .inner_size()
        .map_err(|_| "OpenQuota content size is unavailable.")?;
    let scale = window
        .scale_factor()
        .map_err(|_| "OpenQuota display scale is unavailable.")?;
    let monitor = window
        .current_monitor()
        .map_err(|_| "OpenQuota display is unavailable.")?
        .ok_or("OpenQuota display is unavailable.")?;
    let work_area = monitor.work_area();
    let current = VerticalFrame {
        top: position.y,
        height: outer_size.height,
    };
    let work = VerticalFrame {
        top: work_area.position.y,
        height: work_area.size.height,
    };
    let current_bottom = i64::from(current.top) + i64::from(current.height);
    let work_bottom = i64::from(work.top) + i64::from(work.height);
    let edge = panel_resize_edge(window)?;
    let room = match edge {
        PanelResizeEdge::Top => current_bottom.saturating_sub(i64::from(work.top)),
        PanelResizeEdge::Bottom => work_bottom.saturating_sub(i64::from(current.top)),
    }
    .max(1) as f64;
    let aesthetic_cap = f64::from(work.height) * PANEL_SCREEN_FRACTION;
    let frame_overhead = outer_size.height.saturating_sub(inner_size.height);
    let inner_cap =
        room.min(aesthetic_cap).max(f64::from(frame_overhead) + 1.0) - f64::from(frame_overhead);
    Ok((inner_cap / scale).floor().clamp(1.0, f64::from(u32::MAX)) as u32)
}

fn configured_panel_width(window: &WebviewWindow) -> f64 {
    window
        .app_handle()
        .try_state::<Arc<SettingsService>>()
        .map(|settings| {
            f64::from(settings.get().panel_width.clamp(
                crate::settings::MIN_PANEL_WIDTH,
                crate::settings::MAX_PANEL_WIDTH,
            ))
        })
        .unwrap_or(PANEL_WIDTH)
}

fn configure_panel_size_constraints(window: &WebviewWindow) -> Result<u32, String> {
    let width = configured_panel_width(window);
    let maximum = panel_maximum_height(window)?;
    let minimum = PANEL_MIN_HEIGHT.min(maximum);
    let (width_overhead, height_overhead) = {
        #[cfg(target_os = "windows")]
        {
            let outer = window.outer_size().ok();
            let inner = window.inner_size().ok();
            let scale = window.scale_factor().ok().unwrap_or(1.0);
            match (outer, inner) {
                (Some(outer), Some(inner)) if scale > 0.0 => (
                    f64::from(outer.width.saturating_sub(inner.width)) / scale,
                    f64::from(outer.height.saturating_sub(inner.height)) / scale,
                ),
                _ => (0.0, 0.0),
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            (0.0, 0.0)
        }
    };
    let constrained_width = width + width_overhead;
    let constrained_min = f64::from(minimum) + height_overhead;
    let constrained_max = f64::from(maximum) + height_overhead;
    let _ = window.set_min_size(None::<LogicalSize<f64>>);
    let _ = window.set_max_size(None::<LogicalSize<f64>>);
    window
        .set_min_size(Some(LogicalSize::new(constrained_width, constrained_min)))
        .and_then(|_| {
            window.set_max_size(Some(LogicalSize::new(constrained_width, constrained_max)))
        })
        .map_err(|_| "OpenQuota panel size limits could not be applied.".to_owned())?;
    Ok(maximum)
}

fn clear_panel_size_constraints(window: &WebviewWindow) {
    let _ = window.set_min_size(None::<LogicalSize<f64>>);
    let _ = window.set_max_size(None::<LogicalSize<f64>>);
}

fn ensure_window_width(window: &WebviewWindow, width: f64) -> Result<(), String> {
    clear_panel_size_constraints(window);
    let current_inner = window
        .inner_size()
        .map_err(|_| "OpenQuota content size is unavailable.")?;
    let scale = window
        .scale_factor()
        .map_err(|_| "OpenQuota display scale is unavailable.")?;
    let current_logical_width = f64::from(current_inner.width) / scale;
    if (current_logical_width - width).abs() < 0.5 {
        return Ok(());
    }
    let height = (f64::from(current_inner.height) / scale)
        .round()
        .max(f64::from(PANEL_MIN_HEIGHT));
    if !window
        .app_handle()
        .state::<DesktopIntegration>()
        .tray_available()
    {
        window
            .set_size(LogicalSize::new(width, height))
            .map_err(|_| "OpenQuota window could not be resized.".to_owned())
    } else {
        resize_popup_anchored_with_width(window, width, height)
    }
}

pub fn apply_panel_width(window: &WebviewWindow, width: u32) -> Result<(), String> {
    let width = f64::from(width.clamp(
        crate::settings::MIN_PANEL_WIDTH,
        crate::settings::MAX_PANEL_WIDTH,
    ));
    let maximum = panel_maximum_height(window)?;
    let minimum = PANEL_MIN_HEIGHT.min(maximum);
    let height = current_logical_height(&window.as_ref().window())
        .unwrap_or(minimum)
        .clamp(minimum, maximum);
    clear_panel_size_constraints(window);
    if !window
        .app_handle()
        .state::<DesktopIntegration>()
        .tray_available()
    {
        window
            .set_size(LogicalSize::new(width, f64::from(height)))
            .map_err(|_| "OpenQuota window could not be resized.".to_owned())
    } else {
        resize_popup_anchored_with_width(window, width, f64::from(height))
    }
}

fn restore_manual_panel_height(window: &WebviewWindow) -> Result<(), String> {
    clear_panel_size_constraints(window);
    let maximum = panel_maximum_height(window)?;
    let minimum = PANEL_MIN_HEIGHT.min(maximum);
    let saved = window
        .app_handle()
        .try_state::<Arc<PanelResizeSession>>()
        .and_then(|session| session.saved_height());
    if let Some(saved) = saved {
        resize_panel_for_context(window, f64::from(saved.clamp(minimum, maximum)))?;
    }
    Ok(())
}

fn resize_panel_for_context(window: &WebviewWindow, height: f64) -> Result<(), String> {
    let width = configured_panel_width(window);
    if !window
        .app_handle()
        .state::<DesktopIntegration>()
        .tray_available()
    {
        return window
            .set_size(LogicalSize::new(width, height))
            .map_err(|_| "OpenQuota window could not be resized.".to_owned());
    }
    resize_popup_anchored_with_width(window, width, height)
}

pub fn fit_panel_to_content(window: &WebviewWindow, height: f64) -> Result<bool, String> {
    let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() else {
        return Ok(false);
    };
    if !session.allows_automatic_fit() {
        return Ok(false);
    }
    // Show/open and native drag setup already install the constraints. Auto-fit only needs the
    // current monitor clamp here; reapplying native min/max constraints on every animation frame
    // causes unnecessary platform window-manager work.
    let maximum = panel_maximum_height(window)?;
    let minimum = PANEL_MIN_HEIGHT.min(maximum);
    resize_panel_for_context(window, height.clamp(f64::from(minimum), f64::from(maximum)))?;
    Ok(true)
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
fn spawn_windows_resize_release_watcher(window: WebviewWindow, gesture_id: u64) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        loop {
            let still_active = window
                .app_handle()
                .try_state::<Arc<PanelResizeSession>>()
                .is_some_and(|session| session.is_gesture_active(gesture_id));
            if !still_active {
                return;
            }
            if !is_primary_mouse_button_down() {
                thread::sleep(Duration::from_millis(25));
                if !is_primary_mouse_button_down() {
                    let window_for_main = window.clone();
                    let _ = window.run_on_main_thread(move || {
                        settle_native_panel_resize_for_gesture(&window_for_main, gesture_id);
                    });
                    return;
                }
            }
            thread::sleep(Duration::from_millis(25));
        }
    });
}

#[cfg(target_os = "windows")]
fn settle_native_panel_resize_for_gesture(window: &WebviewWindow, gesture_id: u64) {
    let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() else {
        return;
    };
    let current = current_logical_height(&window.as_ref().window());
    if !session.finish_if_gesture(gesture_id, current) {
        return;
    }
    let _ = window.set_resizable(false);
    clear_panel_size_constraints(window);
    if let Some(height) = current {
        let _ = resize_panel_for_context(window, f64::from(height));
    }
    let _ = window
        .app_handle()
        .emit("panel-height-mode-changed", session.mode());
}

pub fn prepare_native_panel_resize(window: &WebviewWindow) -> Result<PanelResizeEdge, String> {
    let edge = panel_resize_edge(window)?;
    configure_panel_size_constraints(window)?;
    window
        .set_resizable(true)
        .map_err(|_| "OpenQuota panel resize could not be enabled.".to_owned())?;
    if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
        let height = current_logical_height(&window.as_ref().window())
            .ok_or("OpenQuota content size is unavailable.")?;
        let gesture_id = session.begin(height);
        #[cfg(target_os = "windows")]
        spawn_windows_resize_release_watcher(window.clone(), gesture_id);
        #[cfg(not(target_os = "windows"))]
        let _ = gesture_id;
    }
    Ok(edge)
}

pub fn set_manual_panel_height(window: &WebviewWindow) -> Result<(), String> {
    let height = current_logical_height(&window.as_ref().window())
        .ok_or("OpenQuota content size is unavailable.")?;
    let session = window.app_handle().state::<Arc<PanelResizeSession>>();
    session.set_manual(height)?;
    let _ = window
        .app_handle()
        .emit("panel-height-mode-changed", PanelHeightMode::Manual);
    Ok(())
}

pub fn finish_native_panel_resize(window: &WebviewWindow) {
    let was_active = window
        .app_handle()
        .try_state::<Arc<PanelResizeSession>>()
        .is_some_and(|session| {
            let active = session.is_active();
            session.finish(current_logical_height(&window.as_ref().window()));
            active
        });
    if was_active {
        let _ = lock_native_panel_resize_axis(window);
    }
}

pub fn lock_native_panel_resize_axis(window: &WebviewWindow) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    if window
        .app_handle()
        .try_state::<Arc<PanelResizeSession>>()
        .is_some_and(|session| session.is_active())
    {
        // On Windows, `startResizeDragging` posts `WM_NCLBUTTONDOWN` asynchronously and resolves
        // immediately before the modal resize loop begins. Keep size constraints and `resizable`
        // intact until `spawn_windows_resize_release_watcher` or `finish_native_panel_resize` runs.
        return Ok(());
    }
    // Keep the system's invisible left/right resize borders disabled outside the explicit vertical
    // gesture. Re-applying the logical width also repairs any transient WebView viewport change if a
    // platform briefly reported a horizontal resize before the native constraint took effect.
    window
        .set_resizable(false)
        .map_err(|_| "OpenQuota panel resize could not be settled.".to_owned())?;
    clear_panel_size_constraints(window);
    let height =
        f64::from(current_logical_height(&window.as_ref().window()).unwrap_or(PANEL_MIN_HEIGHT));
    resize_panel_for_context(window, height)
        .map_err(|_| "OpenQuota panel resize could not be settled.".to_owned())
}

fn current_logical_height(window: &Window) -> Option<u32> {
    let size = window.inner_size().ok()?;
    let scale = window.scale_factor().ok()?;
    Some(
        (f64::from(size.height) / scale)
            .round()
            .clamp(1.0, f64::from(u32::MAX)) as u32,
    )
}

#[cfg(target_os = "windows")]
fn resize_popup_anchored_with_width(
    window: &WebviewWindow,
    width: f64,
    height: f64,
) -> Result<(), String> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    };

    let outer_position = window
        .outer_position()
        .map_err(|_| "OpenQuota window position is unavailable.")?;
    let outer_size = window
        .outer_size()
        .map_err(|_| "OpenQuota window size is unavailable.")?;
    let inner_size = window
        .inner_size()
        .map_err(|_| "OpenQuota content size is unavailable.")?;
    let scale = window
        .scale_factor()
        .map_err(|_| "OpenQuota display scale is unavailable.")?;
    let monitor = window
        .current_monitor()
        .map_err(|_| "OpenQuota display is unavailable.")?
        .ok_or("OpenQuota display is unavailable.")?;
    let work_area = monitor.work_area();
    let height_overhead = outer_size.height.saturating_sub(inner_size.height);
    let width_overhead = outer_size.width.saturating_sub(inner_size.width);
    let target_inner_height = (height * scale).round().clamp(1.0, f64::from(u32::MAX));
    let target_inner_width = (width * scale).round().clamp(1.0, f64::from(u32::MAX));
    let target_outer_height = (target_inner_height as u32).saturating_add(height_overhead);
    let target_outer_width = (target_inner_width as u32).saturating_add(width_overhead);
    let work_left = i64::from(work_area.position.x);
    let work_right = work_left + i64::from(work_area.size.width);
    let max_left = work_right
        .saturating_sub(i64::from(target_outer_width))
        .max(work_left);
    let desired_left = if outer_size.width == target_outer_width {
        i64::from(outer_position.x)
    } else {
        let current_center_x = i64::from(outer_position.x) + (i64::from(outer_size.width) / 2);
        current_center_x - (i64::from(target_outer_width) / 2)
    };
    let anchored_x = desired_left
        .clamp(work_left, max_left)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let edge = panel_resize_edge(window)?;
    let anchored = anchored_vertical_frame_for_edge(
        VerticalFrame {
            top: outer_position.y,
            height: outer_size.height,
        },
        VerticalFrame {
            top: work_area.position.y,
            height: work_area.size.height,
        },
        target_outer_height,
        edge,
    );
    if outer_position.x == anchored_x
        && outer_position.y == anchored.top
        && outer_size.width == target_outer_width
        && outer_size.height == anchored.height
    {
        return Ok(());
    }
    let hwnd = window
        .hwnd()
        .map_err(|_| "OpenQuota native window is unavailable.")?
        .0 as _;
    let result = with_suppressed_window_move(window, || unsafe {
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            anchored_x,
            anchored.top,
            i32::try_from(target_outer_width).unwrap_or(i32::MAX),
            i32::try_from(anchored.height).unwrap_or(i32::MAX),
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
        )
    });
    if result == 0 {
        return Err("OpenQuota window could not be resized.".into());
    }
    let integration = window.app_handle().state::<DesktopIntegration>();
    if integration.is_floating() && integration.tray_available() {
        if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
            session.update_pinned_position_if_set(anchored_x, anchored.top);
        }
    }
    Ok(())
}

#[cfg(not(target_os = "windows"))]
fn resize_popup_anchored_with_width(
    window: &WebviewWindow,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let outer_position = window
        .outer_position()
        .map_err(|_| "OpenQuota window position is unavailable.")?;
    let outer_size = window
        .outer_size()
        .map_err(|_| "OpenQuota window size is unavailable.")?;
    let monitor = window
        .current_monitor()
        .map_err(|_| "OpenQuota display is unavailable.")?
        .ok_or("OpenQuota display is unavailable.")?;
    let work_area = monitor.work_area();
    let scale = window
        .scale_factor()
        .map_err(|_| "OpenQuota display scale is unavailable.")?;
    let target_outer_height = (height * scale).round().clamp(1.0, f64::from(u32::MAX)) as u32;
    let edge = panel_resize_edge(window)?;
    let anchored = anchored_vertical_frame_for_edge(
        VerticalFrame {
            top: outer_position.y,
            height: outer_size.height,
        },
        VerticalFrame {
            top: work_area.position.y,
            height: work_area.size.height,
        },
        target_outer_height,
        edge,
    );
    window
        .set_size(tauri::LogicalSize::new(width, height))
        .and_then(|_| {
            window.set_position(tauri::PhysicalPosition::new(outer_position.x, anchored.top))
        })
        .map_err(|_| "OpenQuota window could not be resized.".into())
}

fn schedule_outside_click_dismiss(window: Window) {
    let app = window.app_handle().clone();
    let token = app.state::<PopupDismissGuard>().token();

    thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        let app_for_dismiss = app.clone();
        let _ = app.run_on_main_thread(move || {
            let guard = app_for_dismiss.state::<PopupDismissGuard>();
            let still_unfocused = window.is_focused().is_ok_and(|focused| !focused);

            if !guard.is_modal_open() && guard.is_current(token) && still_unfocused {
                if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                    session.finish(current_logical_height(&window));
                }
                let _ = window.set_resizable(false);
                hide_main_native_window(&window);
            }
        });
    });
}

pub fn handle_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != MAIN_WINDOW {
        if window.label() == crate::minihub::MINIHUB_WINDOW {
            crate::minihub::handle_minihub_window_event(window, event);
        } else if window.label() == DASHBOARD_WINDOW {
            match event {
                WindowEvent::ThemeChanged(theme) => {
                    let app = window.app_handle();
                    let preference = app
                        .try_state::<Arc<SettingsService>>()
                        .map(|settings| settings.get().theme);
                    if preference == Some(ThemePreference::System) {
                        if let Some(webview) = app.get_webview_window(DASHBOARD_WINDOW) {
                            let _ = apply_dashboard_surface_for_theme(
                                &webview,
                                ThemePreference::System,
                                *theme,
                            );
                        }
                    }
                }
                WindowEvent::CloseRequested { .. } => {
                    if let Some(coord) = window
                        .app_handle()
                        .try_state::<DashboardWindowCoordinator>()
                    {
                        coord.mark_closing(true);
                    }
                }
                WindowEvent::Destroyed => {
                    if let Some(coord) = window
                        .app_handle()
                        .try_state::<DashboardWindowCoordinator>()
                    {
                        coord.mark_closing(false);
                    }
                }
                _ => {}
            }
        }
        return;
    }

    match event {
        WindowEvent::Resized(size) => {
            if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                let scale = window.scale_factor().unwrap_or(1.0);
                let height = (f64::from(size.height) / scale)
                    .round()
                    .clamp(1.0, f64::from(u32::MAX)) as u32;
                if session.record(height) {
                    let _ = window
                        .app_handle()
                        .emit("panel-height-mode-changed", PanelHeightMode::Manual);
                }
            }
        }
        WindowEvent::Moved(position) => {
            let integration = window.app_handle().state::<DesktopIntegration>();
            if integration.is_floating()
                && integration.tray_available()
                && !window.is_minimized().unwrap_or(false)
            {
                if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                    if session.is_active() {
                        session.update_pinned_position_if_set(position.x, position.y);
                    } else if !session.is_move_suppressed()
                        && position.x > -16_000
                        && position.y > -16_000
                    {
                        let edge = compute_window_resize_edge(window, Some(position.y));
                        let app_for_emit = window.app_handle().clone();
                        session.record_user_move(
                            position.x,
                            position.y,
                            edge,
                            Some(Box::new(move || {
                                let _ = app_for_emit.emit("main-window-moved", ());
                            })),
                        );
                    }
                }
            }
        }
        WindowEvent::ThemeChanged(theme) => {
            let app = window.app_handle();
            let preference = app
                .try_state::<Arc<SettingsService>>()
                .map(|settings| settings.get().theme);
            if preference == Some(ThemePreference::System) {
                if let Some(webview) = app.get_webview_window(MAIN_WINDOW) {
                    let _ =
                        apply_panel_surface_for_theme(&webview, ThemePreference::System, *theme);
                }
            }
        }
        WindowEvent::Focused(false)
            if !window
                .app_handle()
                .state::<DesktopIntegration>()
                .is_floating() =>
        {
            schedule_outside_click_dismiss(window.clone())
        }
        WindowEvent::CloseRequested { api, .. } => {
            if let Some(session) = window.app_handle().try_state::<Arc<PanelResizeSession>>() {
                session.finish(current_logical_height(window));
            }
            let _ = window.set_resizable(false);
            api.prevent_close();
            let integration = window.app_handle().state::<DesktopIntegration>();
            if integration.exits_on_close() {
                window.app_handle().exit(0);
                return;
            }
            window
                .app_handle()
                .state::<PopupDismissGuard>()
                .cancel_pending();
            hide_main_native_window(window);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tempfile::tempdir;

    use super::{
        anchored_vertical_frame, anchored_vertical_frame_for_edge, clamp_rect_to_work_area,
        dashboard_surface_color, normalize_dashboard_section, panel_resize_edge_for_context,
        panel_resize_edge_for_frames, panel_surface_color, PanelHeightMode, PanelResizeEdge,
        PanelResizeSession, VerticalFrame, DARK_DASHBOARD_SURFACE, DARK_PANEL_SURFACE,
        LIGHT_PANEL_SURFACE,
    };
    use crate::models::ThemePreference;
    use crate::storage::Storage;
    use tauri::Theme;

    #[test]
    fn a_real_resize_owns_the_height_until_automatic_mode_is_restored() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let session = PanelResizeSession::new(storage.clone());

        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        session.begin(540);
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        assert!(!session.allows_automatic_fit());
        assert_eq!(storage.load_panel_height().unwrap(), None);
        assert!(session.record(612));
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        session.finish(Some(612));
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(612));

        let restarted = PanelResizeSession::new(storage.clone());
        assert_eq!(restarted.mode(), PanelHeightMode::Manual);
        assert_eq!(restarted.saved_height(), Some(612));

        session.set_automatic().unwrap();
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        assert_eq!(storage.load_panel_height().unwrap(), None);

        session.begin(680);
        assert!(session.record(720));
        session.set_automatic().unwrap();
        session.finish(Some(720));
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        assert_eq!(storage.load_panel_height().unwrap(), None);
    }

    #[test]
    fn accidental_grip_click_without_dragging_preserves_current_mode() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let session = PanelResizeSession::new(storage.clone());

        // Single-clicking the grip in Automatic mode stays Automatic without persisting height.
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        session.begin(670);
        assert!(!session.record(670));
        session.finish(Some(670));
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        assert_eq!(storage.load_panel_height().unwrap(), None);

        // Once resized into Manual mode, single-clicking the grip MUST keep Manual mode & height!
        session.begin(540);
        assert!(session.record(700));
        session.finish(Some(700));
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(700));

        session.begin(700);
        session.finish(Some(700));
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(700));
    }

    #[test]
    fn failed_settings_reset_only_restores_unchanged_panel_state() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let session = PanelResizeSession::new(storage.clone());
        session.set_manual(560).unwrap();

        let reset = session.begin_automatic_reset().unwrap();
        assert_eq!(session.mode(), PanelHeightMode::Automatic);
        assert!(session.rollback_automatic_reset(reset).unwrap());
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(560));

        let stale_reset = session.begin_automatic_reset().unwrap();
        session.set_manual(640).unwrap();
        assert!(!session.rollback_automatic_reset(stale_reset).unwrap());
        assert_eq!(session.mode(), PanelHeightMode::Manual);
        assert_eq!(storage.load_panel_height().unwrap(), Some(640));
    }

    #[test]
    fn panel_surface_follows_explicit_and_system_theme_preferences() {
        assert_eq!(
            panel_surface_color(ThemePreference::Dark, Theme::Light),
            DARK_PANEL_SURFACE
        );
        assert_eq!(
            panel_surface_color(ThemePreference::Light, Theme::Dark),
            LIGHT_PANEL_SURFACE
        );
        assert_eq!(
            panel_surface_color(ThemePreference::System, Theme::Dark),
            DARK_PANEL_SURFACE
        );
        assert_eq!(
            panel_surface_color(ThemePreference::System, Theme::Light),
            LIGHT_PANEL_SURFACE
        );
        assert_eq!(
            dashboard_surface_color(ThemePreference::Dark, Theme::Light),
            DARK_DASHBOARD_SURFACE
        );
        assert_eq!(
            dashboard_surface_color(ThemePreference::System, Theme::Dark),
            DARK_DASHBOARD_SURFACE
        );
        assert_eq!(
            dashboard_surface_color(ThemePreference::Light, Theme::Dark),
            LIGHT_PANEL_SURFACE
        );
    }

    #[test]
    fn dashboard_section_normalization_maps_canonical_and_legacy_targets() {
        assert_eq!(normalize_dashboard_section(None), "quotas");
        assert_eq!(normalize_dashboard_section(Some("overview")), "quotas");
        assert_eq!(normalize_dashboard_section(Some("quotas")), "quotas");
        assert_eq!(normalize_dashboard_section(Some("tokens")), "usage");
        assert_eq!(normalize_dashboard_section(Some("usage")), "usage");
        assert_eq!(normalize_dashboard_section(Some("capacity")), "capacity");
        assert_eq!(normalize_dashboard_section(Some("customize")), "services");
        assert_eq!(normalize_dashboard_section(Some("services")), "services");
        assert_eq!(
            normalize_dashboard_section(Some("services:claude@1234abcd")),
            "services:claude@1234abcd"
        );
        assert_eq!(
            normalize_dashboard_section(Some("provider:codex")),
            "services:codex"
        );
        assert_eq!(
            normalize_dashboard_section(Some("services:   ")),
            "services"
        );
        assert_eq!(normalize_dashboard_section(Some("settings")), "settings");
    }

    #[test]
    fn bottom_anchored_popup_exposes_a_top_resize_grip() {
        assert_eq!(
            panel_resize_edge_for_frames(
                VerticalFrame {
                    top: 496,
                    height: 300,
                },
                VerticalFrame {
                    top: 100,
                    height: 700,
                },
            ),
            PanelResizeEdge::Top
        );
    }

    #[test]
    fn top_anchored_popup_exposes_a_bottom_resize_grip() {
        assert_eq!(
            panel_resize_edge_for_frames(
                VerticalFrame {
                    top: 104,
                    height: 300,
                },
                VerticalFrame {
                    top: 100,
                    height: 700,
                },
            ),
            PanelResizeEdge::Bottom
        );
    }

    #[test]
    fn floating_window_always_uses_the_bottom_resize_grip() {
        let work = VerticalFrame {
            top: 0,
            height: 1_080,
        };
        for top in [0, 140, 700] {
            assert_eq!(
                panel_resize_edge_for_context(VerticalFrame { top, height: 320 }, work, true),
                PanelResizeEdge::Bottom
            );
        }
    }

    #[test]
    fn shrinking_bottom_anchored_popup_preserves_its_bottom_edge() {
        let resized = anchored_vertical_frame(
            VerticalFrame {
                top: 496,
                height: 300,
            },
            VerticalFrame {
                top: 100,
                height: 700,
            },
            200,
        );
        assert_eq!(
            resized,
            VerticalFrame {
                top: 596,
                height: 200
            }
        );
    }

    #[test]
    fn shrinking_top_anchored_popup_preserves_its_top_edge() {
        let resized = anchored_vertical_frame(
            VerticalFrame {
                top: 104,
                height: 300,
            },
            VerticalFrame {
                top: 100,
                height: 700,
            },
            200,
        );
        assert_eq!(
            resized,
            VerticalFrame {
                top: 104,
                height: 200
            }
        );
    }

    #[test]
    fn clamping_saved_pinned_position_keeps_panel_within_work_area() {
        assert_eq!(
            clamp_rect_to_work_area(2400, 1200, 450, 600, (0, 0), (2560, 1380)),
            (2110, 780)
        );
        assert_eq!(
            clamp_rect_to_work_area(-300, -90, 450, 600, (-1920, 0), (1920, 1040)),
            (-450, 0)
        );
    }

    #[test]
    fn locked_resize_edge_prevents_midpoint_oscillation_across_expand_and_collapse() {
        let work = VerticalFrame {
            top: 0,
            height: 1_000,
        };
        // Window dropped slightly above the screen midpoint -> locked to Bottom (top anchored).
        let mut upper_frame = VerticalFrame {
            top: 260,
            height: 470,
        };
        assert_eq!(
            panel_resize_edge_for_frames(upper_frame, work),
            PanelResizeEdge::Bottom
        );
        for next_height in [485, 505, 540, 620, 540, 505, 485, 470] {
            upper_frame = anchored_vertical_frame_for_edge(
                upper_frame,
                work,
                next_height,
                PanelResizeEdge::Bottom,
            );
            assert_eq!(upper_frame.top, 260);
            assert_eq!(upper_frame.height, next_height);
        }

        // Window dropped slightly below the screen midpoint -> locked to Top (bottom anchored).
        let mut lower_frame = VerticalFrame {
            top: 270,
            height: 470,
        };
        assert_eq!(
            panel_resize_edge_for_frames(lower_frame, work),
            PanelResizeEdge::Top
        );
        for next_height in [485, 505, 540, 620, 540, 505, 485, 470] {
            lower_frame = anchored_vertical_frame_for_edge(
                lower_frame,
                work,
                next_height,
                PanelResizeEdge::Top,
            );
            assert_eq!(lower_frame.top + lower_frame.height as i32, 740);
            assert_eq!(lower_frame.height, next_height);
        }
        assert_eq!(lower_frame.top, 270);
    }

    #[test]
    fn pinned_position_persists_user_moves_and_ignores_suppressed_or_minimized_moves() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let session = PanelResizeSession::new(storage.clone());

        assert_eq!(session.pinned_position(), None);
        assert_eq!(session.locked_resize_edge(), None);
        session.with_suppressed_move(|| {
            session.record_user_move(400, 300, Some(PanelResizeEdge::Bottom), None)
        });
        assert_eq!(session.pinned_position(), None);
        assert_eq!(session.locked_resize_edge(), None);

        session.record_user_move(-32_000, -32_000, Some(PanelResizeEdge::Top), None);
        assert_eq!(session.pinned_position(), None);
        assert_eq!(session.locked_resize_edge(), None);

        session.record_user_move(1820, 64, Some(PanelResizeEdge::Bottom), None);
        assert_eq!(session.pinned_position(), Some((1820, 64)));
        assert_eq!(session.locked_resize_edge(), Some(PanelResizeEdge::Bottom));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(storage.load_pinned_position().unwrap(), Some((1820, 64)));

        let restarted = PanelResizeSession::new(storage.clone());
        assert_eq!(restarted.pinned_position(), Some((1820, 64)));
        restarted.set_locked_resize_edge(Some(PanelResizeEdge::Top));

        let token = restarted.begin_pinned_position_reset().unwrap();
        assert_eq!(restarted.pinned_position(), None);
        assert_eq!(restarted.locked_resize_edge(), None);
        assert_eq!(storage.load_pinned_position().unwrap(), None);

        assert!(restarted.rollback_pinned_position_reset(token).unwrap());
        assert_eq!(restarted.pinned_position(), Some((1820, 64)));
        assert_eq!(restarted.locked_resize_edge(), Some(PanelResizeEdge::Top));
        assert_eq!(storage.load_pinned_position().unwrap(), Some((1820, 64)));
    }

    #[test]
    fn interleaved_pinned_position_reset_move_and_rollback_stay_consistent() {
        let directory = tempdir().unwrap();
        let db_path = directory.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_pinned_position(1820, 64).unwrap();
        let session = PanelResizeSession::new(storage.clone());

        // Reset -> new user move B -> stale rollback must NOT overwrite B, and DB keeps B!
        let token = session.begin_pinned_position_reset().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        session.record_user_move(
            960,
            120,
            Some(PanelResizeEdge::Bottom),
            Some(Box::new(move || {
                let _ = tx.send(());
            })),
        );
        assert!(!session.rollback_pinned_position_reset(token).unwrap());
        rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(session.pinned_position(), Some((960, 120)));
        assert_eq!(storage.load_pinned_position().unwrap(), Some((960, 120)));
    }

    #[test]
    fn failed_pinned_position_rollback_preserves_memory_and_reports_error() {
        let directory = tempdir().unwrap();
        let db_path = directory.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_pinned_position(1820, 64).unwrap();
        let session = PanelResizeSession::new(storage);

        let token = session.begin_pinned_position_reset().unwrap();
        assert_eq!(session.pinned_position(), None);

        let raw = rusqlite::Connection::open(&db_path).unwrap();
        raw.execute("DROP TABLE pinned_window_position", [])
            .unwrap();
        drop(raw);

        let err = session.rollback_pinned_position_reset(token).unwrap_err();
        assert!(err.contains("panel state could not be restored"));
        assert_eq!(session.pinned_position(), None);
    }
}
