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
    webview::Color, AppHandle, Emitter, Manager, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

use crate::{models::ThemePreference, storage::Storage};

pub const MINIHUB_WINDOW: &str = "minihub";

pub const fn minihub_supported() -> bool {
    cfg!(target_os = "windows")
}
const MINIHUB_DEFAULT_WIDTH: f64 = 560.0;
const MINIHUB_DEFAULT_HEIGHT: f64 = 72.0;
const MINIHUB_MIN_CANVAS_WIDTH: f64 = 520.0;
const MINIHUB_VIEWPORT_PAD_X: f64 = 16.0;
const MINIHUB_VIEWPORT_PAD_Y: f64 = 9.0;
const MINIHUB_HIT_MARGIN: f64 = 10.0;
const MINIHUB_POLL_INTERVAL: Duration = Duration::from_millis(15);
const MINIHUB_POSITION_SAVE_DELAY: Duration = Duration::from_millis(120);
const MINIHUB_DEFAULT_RIGHT_MARGIN: f64 = 20.0;
const MINIHUB_DEFAULT_TOP_MARGIN: f64 = 52.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MiniHubAnchorEdge {
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MiniHubLayoutState {
    pub anchor: MiniHubAnchorEdge,
    pub max_work_width: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MiniHubHitRect {
    pub left_px: i32,
    pub top_px: i32,
    pub right_px: i32,
    pub bottom_px: i32,
}

#[derive(Debug, Clone, Copy)]
struct MiniHubGeometryState {
    collapsed_width: f64,
    canvas_width: f64,
    height: f64,
    open_extra_width: f64,
    collapsed_width_px: u32,
    canvas_width_px: u32,
    height_px: u32,
    open_extra_px: u32,
    scale: f64,
    anchor: MiniHubAnchorEdge,
    ignoring_cursor: bool,
    expected_programmatic_pos: Option<(i32, i32)>,
    applied_rect: Option<(i32, i32, u32, u32, bool)>,
}

impl Default for MiniHubGeometryState {
    fn default() -> Self {
        Self {
            collapsed_width: 240.0,
            canvas_width: MINIHUB_DEFAULT_WIDTH,
            height: MINIHUB_DEFAULT_HEIGHT,
            open_extra_width: 0.0,
            collapsed_width_px: 240,
            canvas_width_px: 560,
            height_px: 72,
            open_extra_px: 0,
            scale: 1.0,
            anchor: MiniHubAnchorEdge::Left,
            ignoring_cursor: false,
            expected_programmatic_pos: None,
            applied_rect: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MiniHubPositionState {
    position: Option<(i32, i32)>,
    generation: u64,
}

pub(crate) struct MiniHubPositionResetToken {
    previous_position: Option<(i32, i32)>,
    generation: u64,
}

struct PendingMiniHubPosition {
    generation: u64,
    x: i32,
    y: i32,
    #[cfg(test)]
    notify: Option<Box<dyn FnOnce() + Send>>,
}

type MiniHubStateChangeListener = Arc<dyn Fn(&AppHandle) + Send + Sync>;

pub struct MiniHubSession {
    position_state: Arc<Mutex<MiniHubPositionState>>,
    reset_in_progress: AtomicBool,
    geometry: Mutex<MiniHubGeometryState>,
    window_visible: AtomicBool,
    webview_ready: AtomicBool,
    last_error: Mutex<Option<String>>,
    on_state_change: Mutex<Option<MiniHubStateChangeListener>>,
    suppress_move_count: AtomicUsize,
    // Even = inactive, odd = active generation token.
    cursor_watch_state: AtomicU64,
    drag_active: AtomicBool,
    drag_session_id: AtomicU64,
    position_sender: Sender<PendingMiniHubPosition>,
    persistence: Arc<Mutex<()>>,
    storage: Arc<Storage>,
}

impl MiniHubSession {
    pub fn new(storage: Arc<Storage>) -> Self {
        let position_state = Arc::new(Mutex::new(MiniHubPositionState {
            position: storage.load_minihub_position().ok().flatten(),
            generation: 0,
        }));
        let persistence = Arc::new(Mutex::new(()));
        let (position_sender, position_receiver) = mpsc::channel::<PendingMiniHubPosition>();
        let worker_persistence = persistence.clone();
        let worker_storage = storage.clone();
        let worker_state = position_state.clone();
        thread::spawn(move || {
            while let Ok(first) = position_receiver.recv() {
                #[cfg(test)]
                let mut callbacks: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
                #[cfg(test)]
                if let Some(cb) = first.notify {
                    callbacks.push(cb);
                }
                let mut pending = (first.generation, first.x, first.y);
                while let Ok(next) = position_receiver.recv_timeout(MINIHUB_POSITION_SAVE_DELAY) {
                    #[cfg(test)]
                    if let Some(cb) = next.notify {
                        callbacks.push(cb);
                    }
                    pending = (next.generation, next.x, next.y);
                }
                if let Ok(_guard) = worker_persistence.lock() {
                    let should_write = worker_state.lock().ok().is_some_and(|state| {
                        state.generation == pending.0
                            && state.position == Some((pending.1, pending.2))
                    });
                    if should_write {
                        let _ = worker_storage.save_minihub_position(pending.1, pending.2);
                    }
                }
                #[cfg(test)]
                for cb in callbacks {
                    cb();
                }
            }
        });

        Self {
            position_state,
            reset_in_progress: AtomicBool::new(false),
            geometry: Mutex::new(MiniHubGeometryState::default()),
            window_visible: AtomicBool::new(false),
            webview_ready: AtomicBool::new(false),
            last_error: Mutex::new(None),
            on_state_change: Mutex::new(None),
            suppress_move_count: AtomicUsize::new(0),
            cursor_watch_state: AtomicU64::new(0),
            drag_active: AtomicBool::new(false),
            drag_session_id: AtomicU64::new(0),
            position_sender,
            persistence,
            storage,
        }
    }

    pub fn saved_position(&self) -> Option<(i32, i32)> {
        self.position_state
            .lock()
            .ok()
            .and_then(|state| state.position)
    }

    fn set_saved_position(&self, x: i32, y: i32) {
        if x <= -16_000 || y <= -16_000 {
            return;
        }
        if let Ok(mut state) = self.position_state.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.position = Some((x, y));
            let _ = self.position_sender.send(PendingMiniHubPosition {
                generation: state.generation,
                x,
                y,
                #[cfg(test)]
                notify: None,
            });
        }
    }

    #[cfg(test)]
    fn set_saved_position_with_notify(&self, x: i32, y: i32, notify: Box<dyn FnOnce() + Send>) {
        if let Ok(mut state) = self.position_state.lock() {
            state.generation = state.generation.wrapping_add(1);
            state.position = Some((x, y));
            let _ = self.position_sender.send(PendingMiniHubPosition {
                generation: state.generation,
                x,
                y,
                notify: Some(notify),
            });
        }
    }

    pub(crate) fn begin_position_reset(&self) -> Result<MiniHubPositionResetToken, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?;
        let mut state = self
            .position_state
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?;
        let previous_position = state.position;
        self.storage
            .clear_minihub_position()
            .map_err(|_| "OpenQuota MiniHub state could not be saved.".to_owned())?;
        state.generation = state.generation.wrapping_add(1);
        state.position = None;
        self.reset_in_progress.store(true, Ordering::SeqCst);
        Ok(MiniHubPositionResetToken {
            previous_position,
            generation: state.generation,
        })
    }

    pub(crate) fn commit_position_reset(&self) {
        self.reset_in_progress.store(false, Ordering::SeqCst);
        if let Ok(mut geom) = self.geometry.lock() {
            geom.applied_rect = None;
        }
    }

    pub(crate) fn is_reset_in_progress(&self) -> bool {
        self.reset_in_progress.load(Ordering::SeqCst)
    }

    pub(crate) fn rollback_position_reset(
        &self,
        token: MiniHubPositionResetToken,
    ) -> Result<bool, String> {
        let _guard = self
            .persistence
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?;
        let mut state = self
            .position_state
            .lock()
            .map_err(|_| "OpenQuota MiniHub state is unavailable.".to_owned())?;
        self.reset_in_progress.store(false, Ordering::SeqCst);
        if state.generation != token.generation {
            return Ok(false);
        }
        match token.previous_position {
            Some((x, y)) => self
                .storage
                .save_minihub_position(x, y)
                .map_err(|_| "OpenQuota MiniHub state could not be restored.".to_owned())?,
            None => self
                .storage
                .clear_minihub_position()
                .map_err(|_| "OpenQuota MiniHub state could not be restored.".to_owned())?,
        }
        state.position = token.previous_position;
        state.generation = state.generation.wrapping_add(1);
        if let Ok(mut geom) = self.geometry.lock() {
            geom.applied_rect = None;
        }
        Ok(true)
    }

    pub fn set_state_change_listener(&self, listener: MiniHubStateChangeListener) {
        if let Ok(mut slot) = self.on_state_change.lock() {
            *slot = Some(listener);
        }
    }

    fn notify_state_changed(&self, app: &AppHandle) {
        let listener = self
            .on_state_change
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        if let Some(cb) = listener {
            let app_clone = app.clone();
            tauri::async_runtime::spawn(async move {
                cb(&app_clone);
            });
        }
    }

    pub fn is_window_visible(&self) -> bool {
        self.window_visible.load(Ordering::SeqCst)
    }

    pub fn is_webview_ready(&self) -> bool {
        self.webview_ready.load(Ordering::SeqCst)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|err| err.clone())
    }

    fn set_sync_state(&self, visible: bool, ready: bool, error: Option<String>) -> bool {
        self.window_visible.store(visible, Ordering::SeqCst);
        self.webview_ready.store(ready, Ordering::SeqCst);
        let Ok(mut slot) = self.last_error.lock() else {
            return false;
        };
        let changed = *slot != error;
        *slot = error;
        changed
    }

    fn reconcile_apply_rect_failure(
        &self,
        enabled: bool,
        native_still_visible: bool,
    ) -> (bool, bool) {
        if let Ok(mut geom) = self.geometry.lock() {
            geom.applied_rect = None;
        }
        if native_still_visible {
            let err = if enabled {
                MINIHUB_UNAVAILABLE_ERROR.to_owned()
            } else {
                MINIHUB_HIDE_ERROR.to_owned()
            };
            let error_changed = self.set_sync_state(true, false, Some(err));
            (error_changed, true)
        } else {
            self.cancel_cursor_watch();
            let err = if enabled {
                Some(MINIHUB_UNAVAILABLE_ERROR.to_owned())
            } else {
                None
            };
            let error_changed = self.set_sync_state(false, false, err);
            if let Ok(mut geom) = self.geometry.lock() {
                geom.ignoring_cursor = false;
            }
            (error_changed, false)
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

    fn begin_drag_session(&self) -> u64 {
        let next_id = self.drag_session_id.fetch_add(1, Ordering::SeqCst) + 1;
        self.drag_active.store(true, Ordering::SeqCst);
        if let Ok(mut geom) = self.geometry.lock() {
            geom.applied_rect = None;
            geom.expected_programmatic_pos = None;
            geom.open_extra_width = 0.0;
            geom.open_extra_px = 0;
        }
        next_id
    }

    fn is_drag_active(&self) -> bool {
        self.drag_active.load(Ordering::SeqCst)
    }

    fn is_drag_session_active(&self, expected_id: u64) -> bool {
        self.drag_active.load(Ordering::SeqCst)
            && self.drag_session_id.load(Ordering::SeqCst) == expected_id
    }

    fn finish_drag_session_if_matching(&self, expected_id: u64) -> bool {
        if !self.is_drag_session_active(expected_id) {
            return false;
        }
        self.drag_active.store(false, Ordering::SeqCst);
        true
    }

    fn cancel_drag_session(&self) {
        self.drag_active.store(false, Ordering::SeqCst);
        self.drag_session_id.fetch_add(1, Ordering::SeqCst);
    }

    fn complete_hide(&self) -> bool {
        self.cancel_drag_session();
        self.cancel_cursor_watch();
        let error_changed = self.set_sync_state(false, false, None);
        if let Ok(mut geom) = self.geometry.lock() {
            geom.applied_rect = None;
            geom.expected_programmatic_pos = None;
            geom.ignoring_cursor = false;
            geom.open_extra_width = 0.0;
            geom.open_extra_px = 0;
        }
        error_changed
    }

    #[cfg(target_os = "windows")]
    fn hit_rect_for_actual_window(&self, actual_w_px: u32, actual_h_px: u32) -> MiniHubHitRect {
        let Ok(geom) = self.geometry.lock() else {
            return MiniHubHitRect {
                left_px: 0,
                top_px: 0,
                right_px: i32::try_from(actual_w_px).unwrap_or(560),
                bottom_px: i32::try_from(actual_h_px).unwrap_or(72),
            };
        };
        compute_minihub_hit_rect(
            geom.collapsed_width_px,
            actual_w_px,
            actual_h_px,
            geom.open_extra_px,
            geom.scale,
            geom.anchor,
        )
    }

    #[cfg(target_os = "windows")]
    fn needs_cursor_state_transition(&self, desired_ignore: bool) -> bool {
        let Ok(geom) = self.geometry.lock() else {
            return false;
        };
        geom.ignoring_cursor != desired_ignore || (desired_ignore && geom.open_extra_px > 0)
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
    collapsed_width: u32,
    canvas_width: u32,
    work_left: i32,
    work_width: u32,
) -> MiniHubAnchorEdge {
    let work_left_i64 = i64::from(work_left);
    let work_right = work_left_i64 + i64::from(work_width);
    let cx = i64::from(collapsed_x);
    let cw = i64::from(collapsed_width);
    if cx + i64::from(canvas_width) <= work_right {
        return MiniHubAnchorEdge::Left;
    }
    let left_space = cx - work_left_i64;
    let right_space = work_right - (cx + cw);
    if left_space >= right_space {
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
    let work_left_i64 = i64::from(work_left);
    let work_width_i64 = i64::from(work_width);
    let effective_cw = i64::from(collapsed_width).min(work_width_i64.max(1));
    let tw = i64::from(target_width).max(effective_cw);
    let max_collapsed_x = (work_left_i64 + work_width_i64 - effective_cw).max(work_left_i64);
    let cx = i64::from(collapsed_x).clamp(work_left_i64, max_collapsed_x);

    if tw <= work_width_i64 {
        let raw_x = match anchor {
            MiniHubAnchorEdge::Left => cx,
            MiniHubAnchorEdge::Right => cx + effective_cw - tw,
        };
        let max_x = (work_left_i64 + work_width_i64 - tw).max(work_left_i64);
        raw_x.clamp(work_left_i64, max_x) as i32
    } else {
        // When the fixed transparent canvas exceeds a narrow/high-DPI work area, constrain by
        // the bounded visible pod so the transparent overhang extends off-screen instead of
        // pushing the visible pod out of bounds.
        match anchor {
            MiniHubAnchorEdge::Left => cx as i32,
            MiniHubAnchorEdge::Right => (cx + effective_cw - tw) as i32,
        }
    }
}

pub fn available_anchored_width_px(
    target_x: i32,
    canvas_width_px: u32,
    anchor: MiniHubAnchorEdge,
    work_left: i32,
    work_width: u32,
) -> u32 {
    let work_left_i64 = i64::from(work_left);
    let work_right_i64 = work_left_i64 + i64::from(work_width);
    let tx = i64::from(target_x);
    let cw = i64::from(canvas_width_px);
    let available = match anchor {
        MiniHubAnchorEdge::Left => work_right_i64 - tx,
        MiniHubAnchorEdge::Right => (tx + cw) - work_left_i64,
    };
    u32::try_from(available.clamp(1, i64::from(work_width.max(1)))).unwrap_or(work_width)
}

pub fn clamp_minihub_y(y: i32, height: u32, work_top: i32, work_height: u32) -> i32 {
    let min_y = i64::from(work_top);
    let max_y = (min_y + i64::from(work_height) - i64::from(height)).max(min_y);
    i64::from(y).clamp(min_y, max_y) as i32
}

pub fn compute_minihub_hit_rect(
    collapsed_width_px: u32,
    canvas_width_px: u32,
    height_px: u32,
    open_extra_px: u32,
    scale: f64,
    anchor: MiniHubAnchorEdge,
) -> MiniHubHitRect {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let pad_x = (MINIHUB_VIEWPORT_PAD_X * s).round() as i32;
    let pad_y = (MINIHUB_VIEWPORT_PAD_Y * s).round() as i32;
    let margin = (MINIHUB_HIT_MARGIN * s).ceil() as i32;
    let canvas_i32 = i32::try_from(canvas_width_px).unwrap_or(i32::MAX);
    let height_i32 = i32::try_from(height_px).unwrap_or(i32::MAX);
    let collapsed_i32 = i32::try_from(collapsed_width_px).unwrap_or(i32::MAX);
    let extra_i32 = i32::try_from(open_extra_px).unwrap_or(0);

    let pod_base_px = (collapsed_i32 - 2 * pad_x).max(48);
    let pod_active_px = pod_base_px.saturating_add(extra_i32);

    let (left_px, right_px) = match anchor {
        MiniHubAnchorEdge::Left => (
            (pad_x - margin).max(0),
            (pad_x.saturating_add(pod_active_px).saturating_add(margin)).min(canvas_i32),
        ),
        MiniHubAnchorEdge::Right => {
            let right_edge = (canvas_i32 - pad_x).max(0);
            (
                (right_edge - pod_active_px - margin).max(0),
                (right_edge.saturating_add(margin)).min(canvas_i32),
            )
        }
    };

    let top_px = (pad_y - margin).max(0);
    let bottom_px = (height_i32 - pad_y + margin).clamp(top_px + 1, height_i32.max(1));

    MiniHubHitRect {
        left_px,
        top_px,
        right_px: right_px.max(left_px + 1),
        bottom_px,
    }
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

    // Configure `.focusable(false)` (`WS_EX_NOACTIVATE`) + `.focused(false)` so `window.show()`
    // updates tao's `WindowFlags::VISIBLE` natively via `SW_SHOWNOACTIVATE` without stealing
    // focus from active applications or triggering main-panel focus-loss dismissal.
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
    .focusable(false)
    .visible(false)
    .focused(false)
    .background_color(Color(0, 0, 0, 0))
    .build()
    .map_err(|error| format!("OpenQuota MiniHub window could not be created: {error}"))?;

    apply_minihub_theme(&window, theme);
    Ok(window)
}

fn set_minihub_cursor_ignore_on_main(
    window: &WebviewWindow,
    session: &MiniHubSession,
    desired_ignore: bool,
) -> bool {
    if window.set_ignore_cursor_events(desired_ignore).is_ok() {
        if let Ok(mut geom) = session.geometry.lock() {
            geom.ignoring_cursor = desired_ignore;
        }
        true
    } else {
        false
    }
}

pub fn sync_minihub_theme(app: &AppHandle, theme: ThemePreference) {
    if !minihub_supported() {
        return;
    }
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(existing) = app_for_main.get_webview_window(MINIHUB_WINDOW) {
            apply_minihub_theme(&existing, theme);
        }
    });
}

pub(crate) fn settle_minihub_after_reset(app: &AppHandle) {
    if !minihub_supported() {
        return;
    }
    let app_for_main = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = app_for_main.get_webview_window(MINIHUB_WINDOW) {
            settle_minihub_layout_from_state(&window);
        }
    });
}

pub fn reset_minihub_position(app: &AppHandle) -> Result<(), String> {
    if !minihub_supported() {
        return Ok(());
    }
    let session = app
        .try_state::<Arc<MiniHubSession>>()
        .ok_or_else(|| "OpenQuota MiniHub state is unavailable.".to_owned())?;
    let _token = session.begin_position_reset()?;
    session.commit_position_reset();
    settle_minihub_after_reset(app);
    Ok(())
}

pub async fn show_minihub_context_menu(app: AppHandle) -> Result<(), String> {
    if !minihub_supported() {
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let window = app
            .get_webview_window(MINIHUB_WINDOW)
            .ok_or_else(|| "OpenQuota MiniHub window is unavailable.".to_owned())?;
        let language = app
            .try_state::<Arc<crate::settings::SettingsService>>()
            .map(|settings| settings.get().language)
            .unwrap_or_default();
        let labels = crate::i18n::tray_menu_labels(crate::i18n::is_zh(language));
        let open =
            tauri::menu::MenuItem::with_id(&app, "minihub-open", &labels.open, true, None::<&str>)
                .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let open_dashboard = tauri::menu::MenuItem::with_id(
            &app,
            "minihub-open-dashboard",
            &labels.open_dashboard,
            true,
            None::<&str>,
        )
        .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let reset = tauri::menu::MenuItem::with_id(
            &app,
            "minihub-reset-position",
            &labels.mini_hub_reset_position,
            true,
            None::<&str>,
        )
        .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let separator = tauri::menu::PredefinedMenuItem::separator(&app)
            .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let hide = tauri::menu::MenuItem::with_id(
            &app,
            "minihub-hide",
            &labels.mini_hub_hide,
            true,
            None::<&str>,
        )
        .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let menu = tauri::menu::Menu::with_items(
            &app,
            &[&open, &open_dashboard, &reset, &separator, &hide],
        )
        .map_err(|err| format!("OpenQuota MiniHub menu could not be created: {err}"))?;
        let _ = window.emit("minihub-cursor-left", ());
        window
            .popup_menu(&menu)
            .map_err(|err| format!("OpenQuota MiniHub menu could not be shown: {err}"))?;
        #[cfg(target_os = "windows")]
        if let Ok(hwnd) = window.hwnd() {
            unsafe {
                let _ =
                    windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(hwnd.0 as _, 0, 0, 0);
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| "OpenQuota MiniHub menu could not be completed.".to_owned())?
}

const MINIHUB_UNAVAILABLE_ERROR: &str = "OpenQuota MiniHub window is currently unavailable.";
const MINIHUB_HIDE_ERROR: &str = "OpenQuota MiniHub window could not be hidden.";

pub fn minihub_session_matches_desired(
    session: &MiniHubSession,
    window_exists: bool,
    desired_enabled: bool,
) -> bool {
    if session.last_error().is_some() {
        return false;
    }
    if desired_enabled {
        window_exists && session.is_window_visible() && session.is_webview_ready()
    } else {
        !window_exists || !session.is_window_visible()
    }
}

pub fn minihub_matches_desired_state(app: &AppHandle, desired_enabled: bool) -> bool {
    if !minihub_supported() {
        return true;
    }
    let window_exists = app.get_webview_window(MINIHUB_WINDOW).is_some();
    let Some(session) = app.try_state::<Arc<MiniHubSession>>() else {
        return !desired_enabled;
    };
    minihub_session_matches_desired(session.inner(), window_exists, desired_enabled)
}

pub fn minihub_session_integration_error(
    session: &MiniHubSession,
    window_exists: bool,
    desired_enabled: bool,
) -> Option<String> {
    if let Some(error) = session.last_error() {
        return Some(error);
    }
    if !desired_enabled && window_exists && session.is_window_visible() {
        return Some(MINIHUB_HIDE_ERROR.to_owned());
    }
    None
}

pub fn minihub_integration_error(app: &AppHandle, desired_enabled: bool) -> Option<String> {
    if !minihub_supported() {
        return None;
    }
    let window_exists = app.get_webview_window(MINIHUB_WINDOW).is_some();
    let session = app.try_state::<Arc<MiniHubSession>>()?;
    minihub_session_integration_error(session.inner(), window_exists, desired_enabled)
}

pub fn spawn_startup_minihub(app: AppHandle, theme: ThemePreference) {
    if !minihub_supported() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        if let Err(error) = sync_minihub_enabled(&app, true, theme).await {
            crate::app_warn!("window", "{error}");
            if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
                session.notify_state_changed(&app);
            }
        }
    });
}

pub async fn sync_minihub_enabled(
    app: &AppHandle,
    enabled: bool,
    theme: ThemePreference,
) -> Result<(), String> {
    if !minihub_supported() {
        return Ok(());
    }
    if !enabled {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let app_for_main = app.clone();
        app.run_on_main_thread(move || {
            let session_opt = app_for_main
                .try_state::<Arc<MiniHubSession>>()
                .map(|s| s.inner().clone());
            let result = if let Some(window) = app_for_main.get_webview_window(MINIHUB_WINDOW) {
                match window.hide() {
                    Ok(()) => {
                        if let Some(ref session) = session_opt {
                            let _ = set_minihub_cursor_ignore_on_main(&window, session, false);
                            let _ = session.complete_hide();
                        } else {
                            let _ = window.set_ignore_cursor_events(false);
                        }
                        crate::webview_memory::set_inactive(&window, true);
                        Ok(())
                    }
                    Err(err) => {
                        crate::app_warn!("window", "MiniHub window could not be hidden: {err}");
                        if let Some(ref session) = session_opt {
                            let ready = session.is_webview_ready();
                            let _ = session.set_sync_state(
                                true,
                                ready,
                                Some(MINIHUB_HIDE_ERROR.to_owned()),
                            );
                            spawn_minihub_hit_test_watcher(&window, session);
                        }
                        Err(MINIHUB_HIDE_ERROR.to_owned())
                    }
                }
            } else {
                if let Some(ref session) = session_opt {
                    let _ = session.complete_hide();
                }
                Ok(())
            };
            let _ = tx.send(result);
        })
        .map_err(|_| {
            if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
                let still_visible = session.is_window_visible();
                let ready = session.is_webview_ready();
                let _ = session.set_sync_state(
                    still_visible,
                    ready,
                    Some(MINIHUB_HIDE_ERROR.to_owned()),
                );
            }
            MINIHUB_HIDE_ERROR.to_owned()
        })?;
        return rx.await.map_err(|_| {
            if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
                let still_visible = session.is_window_visible();
                let ready = session.is_webview_ready();
                let _ = session.set_sync_state(
                    still_visible,
                    ready,
                    Some(MINIHUB_HIDE_ERROR.to_owned()),
                );
            }
            MINIHUB_HIDE_ERROR.to_owned()
        })?;
    }

    let (tx, rx) = tokio::sync::oneshot::channel();
    let app_for_main = app.clone();
    app.run_on_main_thread(move || {
        let window = match ensure_minihub_window(&app_for_main, theme) {
            Ok(win) => win,
            Err(error) => {
                crate::app_warn!("window", "{error}");
                if let Some(session) = app_for_main.try_state::<Arc<MiniHubSession>>() {
                    let still_visible = session.is_window_visible();
                    let _ = session.set_sync_state(
                        still_visible,
                        false,
                        Some(MINIHUB_UNAVAILABLE_ERROR.to_owned()),
                    );
                }
                let _ = tx.send(Err(MINIHUB_UNAVAILABLE_ERROR.to_owned()));
                return;
            }
        };
        crate::webview_memory::set_inactive(&window, false);
        apply_minihub_theme(&window, theme);
        let Some(session) = app_for_main.try_state::<Arc<MiniHubSession>>() else {
            let _ = tx.send(Err(MINIHUB_UNAVAILABLE_ERROR.to_owned()));
            return;
        };
        let _ = set_minihub_cursor_ignore_on_main(&window, session.inner(), false);
        let (cw, mw, h) = session
            .geometry
            .lock()
            .map(|mut g| {
                g.applied_rect = None;
                g.open_extra_width = 0.0;
                g.open_extra_px = 0;
                (g.collapsed_width, g.canvas_width, g.height)
            })
            .unwrap_or((240.0, MINIHUB_DEFAULT_WIDTH, MINIHUB_DEFAULT_HEIGHT));
        let (layout_tx, layout_rx) = tokio::sync::oneshot::channel();
        schedule_minihub_layout_on_main(&app_for_main, cw, mw, h, 0.0, layout_tx);
        tauri::async_runtime::spawn(async move {
            let mapped = match layout_rx.await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(error)) => {
                    crate::app_warn!("window", "{error}");
                    Err(MINIHUB_UNAVAILABLE_ERROR.to_owned())
                }
                Err(_) => Err(MINIHUB_UNAVAILABLE_ERROR.to_owned()),
            };
            let _ = tx.send(mapped);
        });
    })
    .map_err(|_| {
        if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
            let still_visible = session.is_window_visible();
            let _ = session.set_sync_state(
                still_visible,
                false,
                Some(MINIHUB_UNAVAILABLE_ERROR.to_owned()),
            );
        }
        MINIHUB_UNAVAILABLE_ERROR.to_owned()
    })?;

    rx.await.map_err(|_| {
        if let Some(session) = app.try_state::<Arc<MiniHubSession>>() {
            let still_visible = session.is_window_visible();
            let _ = session.set_sync_state(
                still_visible,
                false,
                Some(MINIHUB_UNAVAILABLE_ERROR.to_owned()),
            );
        }
        MINIHUB_UNAVAILABLE_ERROR.to_owned()
    })?
}

pub fn default_minihub_collapsed_position(
    collapsed_px: u32,
    height_px: u32,
    work_left: i32,
    work_top: i32,
    work_width: u32,
    work_height: u32,
    monitor_scale: f64,
) -> (i32, i32) {
    let right_margin = (MINIHUB_DEFAULT_RIGHT_MARGIN * monitor_scale).round() as i64;
    let top_margin = (MINIHUB_DEFAULT_TOP_MARGIN * monitor_scale).round() as i64;
    let default_x =
        (i64::from(work_left) + i64::from(work_width) - i64::from(collapsed_px) - right_margin)
            .max(i64::from(work_left)) as i32;
    let default_y = clamp_minihub_y(
        (i64::from(work_top) + top_margin) as i32,
        height_px,
        work_top,
        work_height,
    );
    (default_x, default_y)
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PlannedMiniHubCanvas {
    pub target_x: i32,
    pub base_y: i32,
    pub collapsed_px: u32,
    pub canvas_px: u32,
    pub height_px: u32,
    pub open_extra_px: u32,
    pub sanitized_collapsed: f64,
    pub sanitized_canvas: f64,
    pub sanitized_height: f64,
    pub sanitized_extra: f64,
    pub layout_state: MiniHubLayoutState,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_minihub_canvas_layout(
    session: &MiniHubSession,
    collapsed_width: f64,
    canvas_width: f64,
    height: f64,
    open_extra_width: f64,
    work_left: i32,
    work_top: i32,
    work_width: u32,
    work_height: u32,
    scale: f64,
    monitor_scale: f64,
) -> Result<PlannedMiniHubCanvas, MiniHubLayoutState> {
    let full_work_width = (f64::from(work_width) / scale.max(0.25)).floor().max(160.0);

    // Defer native HWND repositioning while an active drag gesture OR uncommitted settings reset is active.
    if session.is_drag_active() || session.is_reset_in_progress() {
        let current_anchor = session
            .geometry
            .lock()
            .map(|mut g| {
                g.collapsed_width = collapsed_width.max(64.0).min(full_work_width);
                g.canvas_width = canvas_width
                    .max(g.collapsed_width)
                    .max(MINIHUB_MIN_CANVAS_WIDTH);
                g.height = height.max(56.0);
                g.open_extra_width = 0.0;
                g.open_extra_px = 0;
                g.applied_rect = None;
                g.anchor
            })
            .unwrap_or(MiniHubAnchorEdge::Left);
        return Err(MiniHubLayoutState {
            anchor: current_anchor,
            max_work_width: full_work_width,
        });
    }

    let saved = session.saved_position();
    let sanitized_collapsed = collapsed_width.max(64.0).min(full_work_width);
    let sanitized_canvas = canvas_width
        .max(sanitized_collapsed)
        .max(MINIHUB_MIN_CANVAS_WIDTH);
    let sanitized_height = height.max(56.0);

    let collapsed_px = ((sanitized_collapsed * scale).ceil() as u32).min(work_width.max(1));
    let canvas_px = (sanitized_canvas * scale).ceil() as u32;
    let height_px = (sanitized_height * scale).ceil() as u32;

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
        None => default_minihub_collapsed_position(
            collapsed_px,
            height_px,
            work_left,
            work_top,
            work_width,
            work_height,
            monitor_scale,
        ),
    };

    let anchor = compute_minihub_anchor(
        base_collapsed_x,
        collapsed_px,
        canvas_px,
        work_left,
        work_width,
    );
    let target_x = anchored_minihub_x(
        base_collapsed_x,
        collapsed_px,
        canvas_px,
        anchor,
        work_left,
        work_width,
    );
    let available_px =
        available_anchored_width_px(target_x, canvas_px, anchor, work_left, work_width);
    let max_work_width = (f64::from(available_px) / scale.max(0.25))
        .floor()
        .max(sanitized_collapsed.min(full_work_width))
        .max(160.0);
    let sanitized_extra = open_extra_width
        .max(0.0)
        .min((max_work_width - sanitized_collapsed).max(0.0));
    let open_extra_px =
        ((sanitized_extra * scale).ceil() as u32).min(available_px.saturating_sub(collapsed_px));

    Ok(PlannedMiniHubCanvas {
        target_x,
        base_y,
        collapsed_px,
        canvas_px,
        height_px,
        open_extra_px,
        sanitized_collapsed,
        sanitized_canvas,
        sanitized_height,
        sanitized_extra,
        layout_state: MiniHubLayoutState {
            anchor,
            max_work_width,
        },
    })
}
pub async fn sync_minihub_layout_async(
    app: AppHandle,
    collapsed_width: f64,
    canvas_width: f64,
    height: f64,
    open_extra_width: f64,
) -> Result<MiniHubLayoutState, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app_for_main = app.clone();
    app.run_on_main_thread(move || {
        schedule_minihub_layout_on_main(
            &app_for_main,
            collapsed_width,
            canvas_width,
            height,
            open_extra_width,
            tx,
        );
    })
    .map_err(|_| "OpenQuota MiniHub layout could not be scheduled.".to_owned())?;
    rx.await
        .map_err(|_| "OpenQuota MiniHub layout could not be completed.".to_owned())?
}

fn schedule_minihub_layout_on_main(
    app: &AppHandle,
    collapsed_width: f64,
    canvas_width: f64,
    height: f64,
    open_extra_width: f64,
    done: tokio::sync::oneshot::Sender<Result<MiniHubLayoutState, String>>,
) {
    let Some(window) = app.get_webview_window(MINIHUB_WINDOW) else {
        let _ = done.send(Ok(MiniHubLayoutState {
            anchor: MiniHubAnchorEdge::Left,
            max_work_width: 1920.0,
        }));
        return;
    };
    let session = app.state::<Arc<MiniHubSession>>().inner().clone();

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
    let planned = match plan_minihub_canvas_layout(
        &session,
        collapsed_width,
        canvas_width,
        height,
        open_extra_width,
        work_info.left,
        work_info.top,
        work_info.width,
        work_info.height,
        scale,
        work_info.scale,
    ) {
        Ok(planned) => planned,
        Err(deferred_state) => {
            let _ = done.send(Ok(deferred_state));
            return;
        }
    };
    let PlannedMiniHubCanvas {
        target_x,
        base_y,
        collapsed_px,
        canvas_px,
        height_px,
        open_extra_px,
        sanitized_collapsed,
        sanitized_canvas,
        sanitized_height,
        sanitized_extra,
        layout_state,
    } = planned;
    let anchor = layout_state.anchor;

    let enabled = app
        .try_state::<Arc<crate::settings::SettingsService>>()
        .is_some_and(|settings| settings.get().mini_hub_enabled);

    let desired_rect = (target_x, base_y, canvas_px, height_px, enabled);
    let needs_apply = if let Ok(mut geom) = session.geometry.lock() {
        let changed = geom.applied_rect != Some(desired_rect);
        geom.collapsed_width = sanitized_collapsed;
        geom.canvas_width = sanitized_canvas;
        geom.height = sanitized_height;
        geom.open_extra_width = sanitized_extra;
        geom.collapsed_width_px = collapsed_px;
        geom.canvas_width_px = canvas_px;
        geom.height_px = height_px;
        geom.open_extra_px = open_extra_px;
        geom.scale = scale;
        geom.anchor = anchor;
        if changed {
            geom.expected_programmatic_pos = Some((target_x, base_y));
        }
        changed
    } else {
        true
    };

    if !needs_apply {
        if enabled {
            let error_changed = session.set_sync_state(true, true, None);
            spawn_minihub_hit_test_watcher(&window, &session);
            let _ = done.send(Ok(layout_state));
            if error_changed {
                session.notify_state_changed(app);
            }
        } else {
            let error_changed = session.complete_hide();
            let _ = done.send(Ok(layout_state));
            if error_changed {
                session.notify_state_changed(app);
            }
        }
        return;
    }

    let app_for_commit = app.clone();
    let window_for_watcher = window.clone();
    let session_for_commit = session.clone();
    apply_minihub_rect_verified(
        &window,
        &session,
        target_x,
        base_y,
        canvas_px,
        height_px,
        enabled,
        move |apply_result| match apply_result {
            Ok(()) => {
                if let Ok(mut geom) = session_for_commit.geometry.lock() {
                    geom.applied_rect = Some(desired_rect);
                }
                let error_changed = if enabled {
                    session_for_commit.set_sync_state(true, true, None)
                } else {
                    session_for_commit.complete_hide()
                };
                crate::app_info!(
                    "minihub",
                    "applied canvas rect x={} y={} w={} h={} collapsed={} anchor={:?}",
                    target_x,
                    base_y,
                    canvas_px,
                    height_px,
                    collapsed_px,
                    anchor
                );
                if enabled {
                    spawn_minihub_hit_test_watcher(&window_for_watcher, &session_for_commit);
                }
                let _ = done.send(Ok(layout_state));
                if error_changed {
                    session_for_commit.notify_state_changed(&app_for_commit);
                }
            }
            Err(ApplyRectError {
                message,
                native_still_visible,
            }) => {
                let (error_changed, need_watcher) =
                    session_for_commit.reconcile_apply_rect_failure(enabled, native_still_visible);
                if need_watcher {
                    spawn_minihub_hit_test_watcher(&window_for_watcher, &session_for_commit);
                }
                crate::app_warn!("minihub", "{message}");
                let _ = done.send(Err(message));
                if error_changed {
                    session_for_commit.notify_state_changed(&app_for_commit);
                }
            }
        },
    );
}

pub async fn begin_minihub_drag(app: AppHandle) -> Result<(), String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let app_for_main = app.clone();
    app.run_on_main_thread(move || {
        let result = (|| -> Result<(), String> {
            let window = app_for_main
                .get_webview_window(MINIHUB_WINDOW)
                .ok_or_else(|| "OpenQuota MiniHub window is unavailable.".to_owned())?;
            let session = app_for_main.state::<Arc<MiniHubSession>>().inner().clone();
            let drag_id = session.begin_drag_session();
            let _ = set_minihub_cursor_ignore_on_main(&window, &session, false);
            if let Err(err) = window.start_dragging() {
                session.cancel_drag_session();
                return Err(format!("OpenQuota MiniHub drag could not start: {err}"));
            }
            spawn_minihub_drag_release_watcher(window, session, drag_id);
            Ok(())
        })();
        let _ = tx.send(result);
    })
    .map_err(|_| "OpenQuota MiniHub drag could not be scheduled.".to_owned())?;
    rx.await
        .map_err(|_| "OpenQuota MiniHub drag could not be completed.".to_owned())?
}

#[cfg(target_os = "windows")]
fn spawn_minihub_drag_release_watcher(
    window: WebviewWindow,
    session: Arc<MiniHubSession>,
    drag_id: u64,
) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(30));
        loop {
            if !session.is_drag_session_active(drag_id) {
                return;
            }
            if !is_primary_mouse_button_down() {
                thread::sleep(Duration::from_millis(25));
                if !is_primary_mouse_button_down() {
                    let settle_win = window.clone();
                    let settle_session = session.clone();
                    let _ = window.run_on_main_thread(move || {
                        if !settle_session.finish_drag_session_if_matching(drag_id) {
                            return;
                        }
                        settle_minihub_layout_from_state(&settle_win);
                    });
                    return;
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn spawn_minihub_drag_release_watcher(
    window: WebviewWindow,
    session: Arc<MiniHubSession>,
    drag_id: u64,
) {
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(160));
        let settle_win = window.clone();
        let _ = window.run_on_main_thread(move || {
            if session.finish_drag_session_if_matching(drag_id) {
                settle_minihub_layout_from_state(&settle_win);
            }
        });
    });
}

fn settle_minihub_layout_from_state(window: &WebviewWindow) {
    let app = window.app_handle().clone();
    let Some(session) = app.try_state::<Arc<MiniHubSession>>() else {
        return;
    };
    let (cw, mw, h, extra, prev_anchor) = match session.geometry.lock() {
        Ok(mut geom) => {
            geom.applied_rect = None;
            (
                geom.collapsed_width,
                geom.canvas_width,
                geom.height,
                geom.open_extra_width,
                geom.anchor,
            )
        }
        Err(_) => return,
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    schedule_minihub_layout_on_main(&app, cw, mw, h, extra, tx);
    tauri::async_runtime::spawn(async move {
        if let Ok(Ok(next_state)) = rx.await {
            if next_state.anchor != prev_anchor {
                let _ = app.emit("minihub-anchor-changed", next_state.anchor);
            }
            let _ = app.emit("minihub-layout-state", next_state);
        }
    });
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
fn sample_cursor_inside_pod(hwnd: *mut core::ffi::c_void, session: &MiniHubSession) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect};

    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut pt) == 0 {
            return true;
        }
        let mut win_rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut win_rect) == 0 {
            return false;
        }
        let actual_w = u32::try_from((win_rect.right - win_rect.left).max(1)).unwrap_or(560);
        let actual_h = u32::try_from((win_rect.bottom - win_rect.top).max(1)).unwrap_or(72);
        let hit = session.hit_rect_for_actual_window(actual_w, actual_h);
        let rel_x = pt.x.saturating_sub(win_rect.left);
        let rel_y = pt.y.saturating_sub(win_rect.top);
        rel_x >= hit.left_px
            && rel_x <= hit.right_px
            && rel_y >= hit.top_px
            && rel_y <= hit.bottom_px
    }
}

#[cfg(target_os = "windows")]
fn apply_sampled_cursor_state_on_main(
    window: &WebviewWindow,
    session: &Arc<MiniHubSession>,
    generation: u64,
    desired_ignore: bool,
) {
    if !session.is_cursor_watch_active(generation) {
        return;
    }
    if session.is_drag_active() && desired_ignore {
        return;
    }

    let style_differs = session
        .geometry
        .lock()
        .map(|g| g.ignoring_cursor != desired_ignore)
        .unwrap_or(false);

    let mut should_emit_left = false;
    if style_differs {
        if set_minihub_cursor_ignore_on_main(window, session, desired_ignore) && desired_ignore {
            should_emit_left = true;
        } else if !desired_ignore {
            return;
        } else {
            // `set_ignore_cursor_events(true)` failed: keep `ignoring_cursor = false` so the
            // next poll retries automatically.
            return;
        }
    }

    if desired_ignore {
        if let Ok(mut geom) = session.geometry.lock() {
            if geom.open_extra_px > 0 {
                geom.open_extra_width = 0.0;
                geom.open_extra_px = 0;
                should_emit_left = true;
            }
        }
    }

    if should_emit_left {
        let _ = window.emit("minihub-cursor-left", ());
    }
}

#[cfg(target_os = "windows")]
fn spawn_minihub_hit_test_watcher(window: &WebviewWindow, session: &Arc<MiniHubSession>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;

    let Some(generation) = session.ensure_cursor_watch() else {
        return;
    };
    let window_clone = window.clone();
    let session_clone = session.clone();
    thread::spawn(move || loop {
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

        let inside_pod =
            session_clone.is_drag_active() || sample_cursor_inside_pod(hwnd, &session_clone);
        let desired_ignore = !inside_pod;

        if session_clone.needs_cursor_state_transition(desired_ignore) {
            let main_win = window_clone.clone();
            let main_session = session_clone.clone();
            let _ = window_clone.run_on_main_thread(move || {
                apply_sampled_cursor_state_on_main(
                    &main_win,
                    &main_session,
                    generation,
                    desired_ignore,
                );
            });
        }

        thread::sleep(MINIHUB_POLL_INTERVAL);
    });
}

#[cfg(not(target_os = "windows"))]
fn spawn_minihub_hit_test_watcher(_window: &WebviewWindow, session: &Arc<MiniHubSession>) {
    let _ = session.ensure_cursor_watch();
    session.cancel_cursor_watch();
}

struct ApplyRectError {
    message: String,
    native_still_visible: bool,
}

#[cfg(target_os = "windows")]
#[allow(clippy::too_many_arguments)]
fn apply_minihub_rect_verified(
    window: &WebviewWindow,
    session: &Arc<MiniHubSession>,
    x: i32,
    y: i32,
    width_px: u32,
    height_px: u32,
    show: bool,
    on_done: impl FnOnce(Result<(), ApplyRectError>) + Send + 'static,
) {
    use windows::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindowVisible, SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
        SWP_NOZORDER,
    };

    let w_i32 = i32::try_from(width_px).unwrap_or(i32::MAX);
    let h_i32 = i32::try_from(height_px).unwrap_or(i32::MAX);
    let Ok(raw_hwnd) = window.hwnd() else {
        on_done(Err(ApplyRectError {
            message: "OpenQuota MiniHub native window is unavailable.".to_owned(),
            native_still_visible: session.is_window_visible(),
        }));
        return;
    };
    let hwnd = raw_hwnd.0 as _;
    let was_native_visible = session.is_window_visible() || unsafe { IsWindowVisible(hwnd) != 0 };

    let compensate_hide = |win: &WebviewWindow, currently_visible: bool| -> bool {
        if !currently_visible {
            return false;
        }
        win.hide().is_err()
    };

    let ok = session.with_suppressed_move(|| unsafe {
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            x,
            y,
            w_i32,
            h_i32,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    });
    if ok == 0 {
        let still_visible = compensate_hide(window, was_native_visible);
        on_done(Err(ApplyRectError {
            message: "OpenQuota MiniHub window could not be positioned.".to_owned(),
            native_still_visible: still_visible,
        }));
        return;
    }

    if !show {
        if let Err(err) = window.hide() {
            on_done(Err(ApplyRectError {
                message: format!("OpenQuota MiniHub window could not be hidden: {err}"),
                native_still_visible: true,
            }));
            return;
        }
    }

    let window_for_cb = window.clone();
    let window_for_sched_err = window.clone();
    let visible_before_webview = if show { was_native_visible } else { false };
    let shared_done = Arc::new(Mutex::new(Some(on_done)));
    let inner_done = shared_done.clone();
    let schedule_res = window.with_webview(move |webview| {
        let webview_res = (|| -> Result<(), String> {
            unsafe {
                let mut child_hwnd = windows::Win32::Foundation::HWND::default();
                webview
                    .controller()
                    .ParentWindow(&mut child_hwnd)
                    .map_err(|e| format!("MiniHub WebView parent handle unavailable: {e}"))?;
                if !child_hwnd.0.is_null() {
                    let child_ok = SetWindowPos(
                        child_hwnd.0 as _,
                        std::ptr::null_mut(),
                        0,
                        0,
                        w_i32,
                        h_i32,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
                    );
                    if child_ok == 0 {
                        return Err("MiniHub WebView container could not be resized.".to_owned());
                    }
                }
                let bounds = RECT {
                    left: 0,
                    top: 0,
                    right: w_i32,
                    bottom: h_i32,
                };
                webview
                    .controller()
                    .SetBounds(bounds)
                    .map_err(|e| format!("MiniHub WebView bounds could not be updated: {e}"))?;
                let _ = webview.controller().NotifyParentWindowPositionChanged();
                if show {
                    webview
                        .controller()
                        .SetIsVisible(true)
                        .map_err(|e| format!("MiniHub WebView visibility failed: {e}"))?;
                }
                Ok(())
            }
        })();

        // Only call native `window.show()` AFTER WebView2 bounds & controller visibility succeed.
        // If WebView2 update failed while the window was already visible, attempt compensating hide.
        let final_res = match webview_res {
            Ok(()) => {
                if show {
                    window_for_cb.show().map_err(|err| ApplyRectError {
                        message: format!("OpenQuota MiniHub window could not be shown: {err}"),
                        native_still_visible: visible_before_webview
                            && window_for_cb.hide().is_err(),
                    })
                } else {
                    Ok(())
                }
            }
            Err(message) => {
                let still_visible = visible_before_webview && window_for_cb.hide().is_err();
                Err(ApplyRectError {
                    message,
                    native_still_visible: still_visible,
                })
            }
        };

        if let Ok(mut slot) = inner_done.lock() {
            if let Some(cb) = slot.take() {
                cb(final_res);
            }
        }
    });

    if let Err(err) = schedule_res {
        let still_visible = visible_before_webview && window_for_sched_err.hide().is_err();
        if let Ok(mut slot) = shared_done.lock() {
            if let Some(cb) = slot.take() {
                cb(Err(ApplyRectError {
                    message: format!("MiniHub WebView update could not be scheduled: {err}"),
                    native_still_visible: still_visible,
                }));
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
#[allow(clippy::too_many_arguments)]
fn apply_minihub_rect_verified(
    window: &WebviewWindow,
    session: &Arc<MiniHubSession>,
    x: i32,
    y: i32,
    width_px: u32,
    height_px: u32,
    show: bool,
    on_done: impl FnOnce(Result<(), ApplyRectError>) + Send + 'static,
) {
    let was_visible = session.is_window_visible();
    let res = session.with_suppressed_move(|| -> Result<(), ApplyRectError> {
        window
            .set_size(tauri::PhysicalSize::new(width_px, height_px))
            .map_err(|e| ApplyRectError {
                message: format!("MiniHub size update failed: {e}"),
                native_still_visible: was_visible && window.hide().is_err(),
            })?;
        window
            .set_position(tauri::PhysicalPosition::new(x, y))
            .map_err(|e| ApplyRectError {
                message: format!("MiniHub position update failed: {e}"),
                native_still_visible: was_visible && window.hide().is_err(),
            })?;
        if show {
            window.show().map_err(|e| ApplyRectError {
                message: format!("MiniHub show failed: {e}"),
                native_still_visible: was_visible && window.hide().is_err(),
            })?;
        } else {
            window.hide().map_err(|e| ApplyRectError {
                message: format!("MiniHub hide failed: {e}"),
                native_still_visible: true,
            })?;
        }
        Ok(())
    });
    on_done(res);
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
            let live_scale = window.scale_factor().ok().filter(|v| *v > 0.0);
            let live_outer_width = window.outer_size().ok().map(|s| s.width);

            let maybe_collapsed_x = if let Ok(mut geom) = session.geometry.lock() {
                if !session.is_drag_active()
                    && geom.expected_programmatic_pos == Some((position.x, position.y))
                {
                    return;
                }
                geom.applied_rect = None;
                let s = live_scale.unwrap_or(geom.scale).max(0.25);
                geom.scale = s;
                let live_collapsed_px = (geom.collapsed_width * s).ceil() as u32;
                let live_canvas_px =
                    live_outer_width.unwrap_or((geom.canvas_width * s).ceil() as u32);
                geom.collapsed_width_px = live_collapsed_px;
                geom.canvas_width_px = live_canvas_px;
                let cx = match geom.anchor {
                    MiniHubAnchorEdge::Left => position.x,
                    MiniHubAnchorEdge::Right => {
                        position.x
                            + i32::try_from(live_canvas_px.saturating_sub(live_collapsed_px))
                                .unwrap_or(0)
                    }
                };
                Some(cx)
            } else {
                Some(position.x)
            };

            if let Some(collapsed_x) = maybe_collapsed_x {
                session.set_saved_position(collapsed_x, position.y);
            }
        }
        WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
            if !scale_factor.is_finite() || *scale_factor <= 0.0 {
                return;
            }
            let Some(session) = window.app_handle().try_state::<Arc<MiniHubSession>>() else {
                return;
            };
            if let Ok(mut geom) = session.geometry.lock() {
                geom.scale = *scale_factor;
                geom.collapsed_width_px = (geom.collapsed_width * *scale_factor).ceil() as u32;
                geom.canvas_width_px = (geom.canvas_width * *scale_factor).ceil() as u32;
                geom.height_px = (geom.height * *scale_factor).ceil() as u32;
                geom.open_extra_px = (geom.open_extra_width * *scale_factor).ceil() as u32;
                geom.applied_rect = None;
            }
            if !session.is_drag_active() {
                if let Some(webview) = window.app_handle().get_webview_window(MINIHUB_WINDOW) {
                    let settle_win = webview.clone();
                    let _ = webview.run_on_main_thread(move || {
                        settle_minihub_layout_from_state(&settle_win);
                    });
                }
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
            if window.hide().is_ok() {
                if let Some(session) = window.app_handle().try_state::<Arc<MiniHubSession>>() {
                    if session.complete_hide() {
                        session.notify_state_changed(window.app_handle());
                    }
                }
                if let Some(webview) = window.app_handle().get_webview_window(MINIHUB_WINDOW) {
                    let _ = webview.set_ignore_cursor_events(false);
                    crate::webview_memory::set_inactive(&webview, true);
                }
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
        anchored_minihub_x, available_anchored_width_px, clamp_minihub_y, compute_minihub_anchor,
        compute_minihub_hit_rect, minihub_session_integration_error,
        minihub_session_matches_desired, plan_minihub_canvas_layout, MiniHubAnchorEdge,
        MiniHubSession, MINIHUB_HIDE_ERROR, MINIHUB_UNAVAILABLE_ERROR,
    };
    use crate::storage::Storage;

    #[test]
    fn computes_left_or_right_anchor_from_canvas_overflow() {
        assert_eq!(
            compute_minihub_anchor(120, 240, 650, 0, 1920),
            MiniHubAnchorEdge::Left
        );
        assert_eq!(
            compute_minihub_anchor(1600, 240, 650, 0, 1920),
            MiniHubAnchorEdge::Right
        );
    }

    #[test]
    fn keeps_collapsed_pill_visually_pinned_inside_fixed_canvas() {
        assert_eq!(
            anchored_minihub_x(1660, 240, 650, MiniHubAnchorEdge::Right, 0, 1920),
            1250
        );
        assert_eq!(
            anchored_minihub_x(100, 240, 650, MiniHubAnchorEdge::Left, 0, 1920),
            100
        );
    }

    #[test]
    fn keeps_visible_collapsed_pod_on_screen_when_canvas_exceeds_narrow_work_area() {
        // 768px physical @ 200% DPI (< 520px logical): collapsed=480px, canvas=1040px.
        // Default right-aligned pod at x=248 (right edge 728 <= 768):
        let right_anchor = compute_minihub_anchor(248, 480, 1040, 0, 768);
        assert_eq!(right_anchor, MiniHubAnchorEdge::Right);
        let right_canvas_x = anchored_minihub_x(248, 480, 1040, right_anchor, 0, 768);
        assert_eq!(right_canvas_x, -312);
        let visible_right_edge = right_canvas_x + 1040;
        let visible_left_edge = visible_right_edge - 480;
        assert_eq!(visible_left_edge, 248);
        assert_eq!(visible_right_edge, 728);

        // User drags pod near left edge (x=20, 268px right room vs 20px left room):
        let left_anchor = compute_minihub_anchor(20, 480, 1040, 0, 768);
        assert_eq!(left_anchor, MiniHubAnchorEdge::Left);
        let left_canvas_x = anchored_minihub_x(20, 480, 1040, left_anchor, 0, 768);
        assert_eq!(left_canvas_x, 20);
    }

    #[test]
    fn constrains_eight_dial_pod_within_narrow_high_dpi_work_area() {
        // 8 dials unconstrained collapsed=950px on 768px physical @ 200% DPI work area:
        // effective_collapsed clamps to 768px so visible pod spans [0..768] without pushing
        // the right expand button past work_right=768.
        let right_canvas_x = anchored_minihub_x(600, 950, 1040, MiniHubAnchorEdge::Right, 0, 768);
        assert_eq!(right_canvas_x, -272);
        assert_eq!(right_canvas_x + 1040, 768);

        let left_canvas_x = anchored_minihub_x(40, 950, 1040, MiniHubAnchorEdge::Left, 0, 768);
        assert_eq!(left_canvas_x, 0);
    }

    #[test]
    fn computes_directional_available_width_for_mid_screen_narrow_placements() {
        // Right-anchored mid-screen placement on 384px work area (collapsed=187, saved_x=100, canvas=520):
        let r_anchor = compute_minihub_anchor(100, 187, 520, 0, 384);
        assert_eq!(r_anchor, MiniHubAnchorEdge::Right);
        let r_target_x = anchored_minihub_x(100, 187, 520, r_anchor, 0, 384);
        assert_eq!(r_target_x, -233);
        let r_avail = available_anchored_width_px(r_target_x, 520, r_anchor, 0, 384);
        assert_eq!(r_avail, 287);

        // Left-anchored mid-screen placement on 384px work area (collapsed=187, saved_x=90, canvas=520):
        let l_anchor = compute_minihub_anchor(90, 187, 520, 0, 384);
        assert_eq!(l_anchor, MiniHubAnchorEdge::Left);
        let l_target_x = anchored_minihub_x(90, 187, 520, l_anchor, 0, 384);
        assert_eq!(l_target_x, 90);
        let l_avail = available_anchored_width_px(l_target_x, 520, l_anchor, 0, 384);
        assert_eq!(l_avail, 294);
    }

    #[test]
    fn tracks_bidirectional_visibility_and_hide_failure_state() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        let session = MiniHubSession::new(storage);

        // Initially hidden with no error: matches desired=false, mismatches desired=true
        assert!(minihub_session_matches_desired(&session, false, false));
        assert!(!minihub_session_matches_desired(&session, false, true));

        // Enabling fails: records unavailable error, mismatches desired=true
        let _ = session.set_sync_state(false, false, Some(MINIHUB_UNAVAILABLE_ERROR.to_owned()));
        assert!(!minihub_session_matches_desired(&session, false, true));
        assert_eq!(
            minihub_session_integration_error(&session, false, true).as_deref(),
            Some(MINIHUB_UNAVAILABLE_ERROR)
        );

        // Retry succeeds: visible=true, ready=true, error=None
        let _ = session.set_sync_state(true, true, None);
        assert!(minihub_session_matches_desired(&session, true, true));
        assert_eq!(
            minihub_session_integration_error(&session, true, true),
            None
        );

        // Disabling fails (`window.hide()` failed): keeps visible=true AND surfaces hide error even when desired=false!
        let gen = session.ensure_cursor_watch().unwrap();
        let _ = session.set_sync_state(true, true, Some(MINIHUB_HIDE_ERROR.to_owned()));
        assert!(session.is_cursor_watch_active(gen));
        assert!(!minihub_session_matches_desired(&session, true, false));
        assert_eq!(
            minihub_session_integration_error(&session, true, false).as_deref(),
            Some(MINIHUB_HIDE_ERROR)
        );

        // Subsequent hide retry succeeds: completes cleanup cleanly
        let _ = session.complete_hide();
        assert!(!session.is_cursor_watch_active(gen));
        assert!(minihub_session_matches_desired(&session, true, false));
        assert_eq!(
            minihub_session_integration_error(&session, true, false),
            None
        );
    }

    #[test]
    fn reconciles_partial_show_webview_failure_with_and_without_compensating_hide() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        let session = MiniHubSession::new(storage);

        // Case A: WebView update fails and compensating `window.hide()` succeeded (`native_still_visible = false`).
        let gen = session.ensure_cursor_watch().unwrap();
        let (changed_a, need_watcher_a) = session.reconcile_apply_rect_failure(true, false);
        assert!(changed_a);
        assert!(!need_watcher_a);
        assert!(!session.is_window_visible());
        assert!(!session.is_webview_ready());
        assert!(!session.is_cursor_watch_active(gen));
        assert!(!minihub_session_matches_desired(&session, true, true));
        assert_eq!(
            minihub_session_integration_error(&session, true, true).as_deref(),
            Some(MINIHUB_UNAVAILABLE_ERROR)
        );

        // Case B: Window was already visible, WebView update fails, AND compensating `window.hide()` also failed!
        // Session MUST keep `window_visible=true`, `webview_ready=false`, surface error, AND request hit-test watcher!
        let _ = session.set_sync_state(true, true, None);
        let (changed_b, need_watcher_b) = session.reconcile_apply_rect_failure(true, true);
        assert!(changed_b);
        assert!(need_watcher_b);
        assert!(session.is_window_visible());
        assert!(!session.is_webview_ready());
        assert!(!minihub_session_matches_desired(&session, true, true));
        assert_eq!(
            minihub_session_integration_error(&session, true, true).as_deref(),
            Some(MINIHUB_UNAVAILABLE_ERROR)
        );
    }

    #[test]
    fn reset_defers_default_reposition_and_restores_saved_target_rect_on_rollback() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_minihub_position(420, 88).unwrap();
        let session = MiniHubSession::new(storage.clone());

        // Initial planned native rect uses saved position (420, 88)
        let before = plan_minihub_canvas_layout(
            &session, 240.0, 560.0, 72.0, 0.0, 0, 0, 2560, 1380, 1.25, 1.25,
        )
        .expect("planned before reset");
        assert_eq!((before.target_x, before.base_y), (420, 88));

        // 1. Begin reset -> reset_in_progress=true, saved_position=None
        let token = session.begin_position_reset().unwrap();
        assert!(session.is_reset_in_progress());
        assert_eq!(session.saved_position(), None);

        // 2. Concurrent layout request during uncommitted reset MUST defer native HWND move
        // rather than jumping to default top-right coordinates!
        let during = plan_minihub_canvas_layout(
            &session, 240.0, 560.0, 72.0, 0.0, 0, 0, 2560, 1380, 1.25, 1.25,
        );
        assert!(during.is_err());
        assert_eq!(session.saved_position(), None);

        // 3. Settings persist fails -> rollback restores saved position AND re-planning restores (420, 88)!
        assert!(session.rollback_position_reset(token).unwrap());
        assert!(!session.is_reset_in_progress());
        assert_eq!(session.saved_position(), Some((420, 88)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((420, 88)));

        let after_rollback = plan_minihub_canvas_layout(
            &session, 240.0, 560.0, 72.0, 0.0, 0, 0, 2560, 1380, 1.25, 1.25,
        )
        .expect("planned after rollback");
        assert_eq!((after_rollback.target_x, after_rollback.base_y), (420, 88));
    }

    #[test]
    fn computes_pod_hit_rect_for_left_and_right_anchors_leaving_empty_canvas_click_through() {
        let right_collapsed =
            compute_minihub_hit_rect(294, 650, 85, 0, 1.25, MiniHubAnchorEdge::Right);
        assert!(right_collapsed.left_px > 350);
        assert!(right_collapsed.right_px <= 650);

        let right_expanded =
            compute_minihub_hit_rect(294, 650, 85, 250, 1.25, MiniHubAnchorEdge::Right);
        assert!(right_expanded.left_px < right_collapsed.left_px);
        assert_eq!(right_expanded.right_px, right_collapsed.right_px);

        let left_collapsed =
            compute_minihub_hit_rect(294, 650, 85, 0, 1.25, MiniHubAnchorEdge::Left);
        assert!(left_collapsed.left_px <= 20);
        assert!(left_collapsed.right_px < 320);
    }

    #[test]
    fn drag_session_tracks_numbered_gesture_and_invalidates_cached_rect() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        let session = MiniHubSession::new(storage);
        session.geometry.lock().unwrap().applied_rect = Some((100, 50, 650, 85, true));

        let drag1 = session.begin_drag_session();
        assert!(session.is_drag_active());
        assert!(session.is_drag_session_active(drag1));
        assert_eq!(session.geometry.lock().unwrap().applied_rect, None);

        let drag2 = session.begin_drag_session();
        assert!(!session.is_drag_session_active(drag1));
        assert!(session.is_drag_session_active(drag2));
        assert!(!session.finish_drag_session_if_matching(drag1));
        assert!(session.finish_drag_session_if_matching(drag2));
        assert!(!session.is_drag_active());
    }

    #[test]
    fn clamps_vertical_position_within_monitor_work_area() {
        assert_eq!(clamp_minihub_y(-20, 64, 0, 1040), 0);
        assert_eq!(clamp_minihub_y(1200, 64, 0, 1040), 976);
    }

    #[test]
    fn persists_and_rolls_back_minihub_position() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_minihub_position(1420, 68).unwrap();

        let session = MiniHubSession::new(storage.clone());
        assert_eq!(session.saved_position(), Some((1420, 68)));

        let token = session.begin_position_reset().unwrap();
        assert_eq!(session.saved_position(), None);
        assert_eq!(storage.load_minihub_position().unwrap(), None);

        assert!(session.rollback_position_reset(token).unwrap());
        assert_eq!(session.saved_position(), Some((1420, 68)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((1420, 68)));
    }

    #[test]
    fn interleaved_position_reset_move_and_rollback_stay_consistent() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_minihub_position(1420, 68).unwrap();
        let session = MiniHubSession::new(storage.clone());

        // Case 1: queued pre-reset write (900, 40) must NOT overwrite rolled-back (1420, 68).
        let (tx1, rx1) = std::sync::mpsc::channel();
        storage.save_minihub_position(1420, 68).unwrap();
        session.set_saved_position_with_notify(
            900,
            40,
            Box::new(move || {
                let _ = tx1.send(());
            }),
        );
        // Reset while (900, 40) is still sitting in the 120ms debounce queue, then force-restore (1420, 68)
        storage.save_minihub_position(1420, 68).unwrap();
        session.position_state.lock().unwrap().position = Some((1420, 68));
        let token = session.begin_position_reset().unwrap();
        assert!(session.rollback_position_reset(token).unwrap());
        rx1.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(session.saved_position(), Some((1420, 68)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((1420, 68)));

        // Case 2: reset -> new position B enqueued -> rollback rejects stale token & DB keeps B!
        let token2 = session.begin_position_reset().unwrap();
        let (tx2, rx2) = std::sync::mpsc::channel();
        session.set_saved_position_with_notify(
            1180,
            92,
            Box::new(move || {
                let _ = tx2.send(());
            }),
        );
        assert!(!session.rollback_position_reset(token2).unwrap());
        rx2.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert_eq!(session.saved_position(), Some((1180, 92)));
        assert_eq!(storage.load_minihub_position().unwrap(), Some((1180, 92)));
    }

    #[test]
    fn failed_position_rollback_preserves_memory_and_reports_error() {
        let dir = tempdir().unwrap();
        let db_path = dir.path().join("openquota.db");
        let storage = Arc::new(Storage::open(&db_path).unwrap());
        storage.save_minihub_position(1420, 68).unwrap();
        let session = MiniHubSession::new(storage);

        let token = session.begin_position_reset().unwrap();
        assert_eq!(session.saved_position(), None);

        let raw = rusqlite::Connection::open(&db_path).unwrap();
        raw.execute("DROP TABLE minihub_window_position", [])
            .unwrap();
        drop(raw);

        let err = session.rollback_position_reset(token).unwrap_err();
        assert!(err.contains("MiniHub state could not be restored"));
        assert_eq!(session.saved_position(), None);
    }

    #[test]
    fn cursor_watch_stays_single_flight_and_rearms_after_cancel() {
        let dir = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&dir.path().join("openquota.db")).unwrap());
        let session = MiniHubSession::new(storage);

        let gen1 = session.ensure_cursor_watch().expect("starts watch");
        assert!(session.is_cursor_watch_active(gen1));
        assert_eq!(session.ensure_cursor_watch(), None);
        assert!(session.is_cursor_watch_active(gen1));

        session.cancel_cursor_watch();
        assert!(!session.is_cursor_watch_active(gen1));

        let gen2 = session.ensure_cursor_watch().expect("restarts watch");
        assert_ne!(gen1, gen2);
        assert!(session.is_cursor_watch_active(gen2));
    }
}
