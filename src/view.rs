//! Embeddable GPUI [`TerminalView`] entity.
//!
//! Applications (such as `bd-ember` or Synweft) can instantiate `TerminalView`
//! directly in any GPUI layout without importing `bd-ember`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bd_pty::ExitStatus;
use ghostty_vt_ffi::{
    KeyCode, KeyInput, Modifiers, MouseActionKind, MouseButtonKind, MouseGeometry, MouseInput,
    RenderSnapshot, SearchState, ViewportScroll,
};
use gpui::{
    App, AppContext, Bounds, ClipboardItem, Context, CursorStyle, EventEmitter, FocusHandle,
    Focusable, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render, ScrollDelta, ScrollEvent,
    Styled, Window, canvas, div, px,
};

use crate::config::{BellMode, TerminalConfig};
use crate::links::{detect_link_at_col, is_safe_external_uri};
use crate::render::{
    CellMetrics, PaintParams, RowShapeCache, measure_cell_metrics, paint_terminal,
};
use crate::session::{SessionError, TerminalCore};

/// Events emitted by [`TerminalView`] to its embedding application.
#[derive(Clone, Debug)]
pub enum TerminalEvent {
    /// Terminal title changed via OSC 0/2.
    TitleChanged(String),
    /// Working directory changed via OSC 7.
    CwdChanged(PathBuf),
    /// Bell rang (BEL character).
    Bell,
    /// Child process exited.
    Exited(ExitStatus),
    /// User explicitly requested opening a link (e.g. `Ctrl+Click`).
    OpenLink(String),
    /// User right-clicked on the terminal surface at window position `(x, y)`
    /// with optional link under cursor.
    ContextMenuRequested {
        /// Window position of the right-click.
        position: Point<Pixels>,
        /// Link URL under the pointer, if any.
        link: Option<String>,
        /// Whether text is currently selected.
        has_selection: bool,
    },
    /// Search match count/selection changed.
    SearchUpdated(SearchState),
}

/// Embeddable GPU-rendered GPUI terminal widget backed by `libghostty-vt` and `bd-pty`.
pub struct TerminalView {
    config: TerminalConfig,
    core: TerminalCore,
    snapshot: RenderSnapshot,
    shape_cache: RowShapeCache,
    metrics: CellMetrics,
    last_bounds: Bounds<Pixels>,
    last_grid: (u16, u16),
    focus_handle: FocusHandle,
    was_focused: bool,
    cursor_blink_on: bool,
    last_title: Option<String>,
    last_cwd: Option<PathBuf>,
    last_bell_count: u64,
    bell_flash_until: Option<Instant>,
    exit_emitted: bool,
    eof_poll_ticks: u8,
    drag_anchor: Option<(u16, u16)>,
    mouse_down_button: Option<MouseButton>,
    hovered_link: Option<(u16, u16, u16, String)>,
    search_query: String,
    search_state: SearchState,
    _blink_task: Option<gpui::Task<()>>,
}

impl EventEmitter<TerminalEvent> for TerminalView {}

impl Focusable for TerminalView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TerminalView {
    /// Spawn a new interactive terminal view as a GPUI [`gpui::Entity`],
    /// returning [`SessionError`] without panicking if PTY or VT initialization fails.
    pub fn spawn_entity(
        config: TerminalConfig,
        cx: &mut App,
    ) -> Result<gpui::Entity<Self>, SessionError> {
        let initial_cols = 80u16;
        let initial_rows = 24u16;
        let metrics = CellMetrics::default();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let wakeup = Arc::new(move || {
            let _ = tx.send(());
        });
        let core = TerminalCore::spawn(
            &config,
            initial_cols,
            initial_rows,
            metrics.cell_width.round() as u32,
            metrics.cell_height.round() as u32,
            wakeup,
        )?;
        Ok(
            cx.new(|cx| {
                Self::from_parts(config, core, rx, initial_cols, initial_rows, metrics, cx)
            }),
        )
    }

    /// Spawn a new interactive terminal view with the given configuration.
    pub fn new(config: TerminalConfig, cx: &mut Context<Self>) -> Result<Self, SessionError> {
        let initial_cols = 80u16;
        let initial_rows = 24u16;
        let metrics = CellMetrics::default();

        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let wakeup = Arc::new(move || {
            let _ = tx.send(());
        });

        let core = TerminalCore::spawn(
            &config,
            initial_cols,
            initial_rows,
            metrics.cell_width.round() as u32,
            metrics.cell_height.round() as u32,
            wakeup,
        )?;
        Ok(Self::from_parts(
            config,
            core,
            rx,
            initial_cols,
            initial_rows,
            metrics,
            cx,
        ))
    }

    fn from_parts(
        config: TerminalConfig,
        core: TerminalCore,
        rx: std::sync::mpsc::Receiver<()>,
        initial_cols: u16,
        initial_rows: u16,
        metrics: CellMetrics,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut snapshot = RenderSnapshot::default();
        core.sync_snapshot(&mut snapshot);

        let focus_handle = cx.focus_handle();

        // Coalesced background wakeup + cursor blink driver.
        let blink_task = cx.spawn(async move |weak, cx| {
            let mut ticks: u32 = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                ticks = ticks.wrapping_add(1);

                let mut woke = false;
                while rx.try_recv().is_ok() {
                    woke = true;
                }
                let blink_tick = ticks.is_multiple_of(34); // ~540ms cursor blink cadence

                if woke || blink_tick || ticks.is_multiple_of(3) {
                    let keep_going = weak
                        .update(cx, |view, cx| {
                            if blink_tick && view.config.cursor_blink && view.was_focused {
                                view.cursor_blink_on = !view.cursor_blink_on;
                            }
                            if woke || (!view.exit_emitted && view.core.is_reader_eof()) {
                                view.refresh_from_core(cx);
                            } else if blink_tick
                                && (view.bell_flash_until.is_some()
                                    || (view.config.cursor_blink && view.was_focused))
                            {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !keep_going {
                        break;
                    }
                }
            }
        });

        Self {
            last_cwd: config.working_directory.clone(),
            config,
            core,
            snapshot,
            shape_cache: RowShapeCache::default(),
            metrics,
            last_bounds: Bounds::default(),
            last_grid: (initial_cols, initial_rows),
            focus_handle,
            was_focused: false,
            cursor_blink_on: true,
            last_title: None,
            last_bell_count: 0,
            bell_flash_until: None,
            exit_emitted: false,
            eof_poll_ticks: 0,
            drag_anchor: None,
            mouse_down_button: None,
            hovered_link: None,
            search_query: String::new(),
            search_state: SearchState::default(),
            _blink_task: Some(blink_task),
        }
    }

    fn refresh_from_core(&mut self, cx: &mut Context<Self>) {
        self.core.sync_snapshot(&mut self.snapshot);
        if !self.search_query.is_empty() {
            self.search_state = self.core.search_state();
        }

        let meta = self.core.poll_meta();
        if meta.title != self.last_title
            && let Some(t) = meta.title.clone()
        {
            self.last_title = Some(t.clone());
            cx.emit(TerminalEvent::TitleChanged(t));
        }
        if meta.cwd != self.last_cwd
            && let Some(cwd) = meta.cwd.clone()
        {
            self.last_cwd = Some(cwd.clone());
            cx.emit(TerminalEvent::CwdChanged(cwd));
        }
        if meta.bell_count > self.last_bell_count {
            self.last_bell_count = meta.bell_count;
            if self.config.bell == BellMode::Visual {
                self.bell_flash_until = Some(Instant::now() + Duration::from_millis(220));
            }
            cx.emit(TerminalEvent::Bell);
        }
        if !self.exit_emitted {
            if let Some(status) = meta.exit_status {
                self.exit_emitted = true;
                cx.emit(TerminalEvent::Exited(status));
            } else if self.core.is_reader_eof() {
                self.eof_poll_ticks = self.eof_poll_ticks.saturating_add(1);
                if self.eof_poll_ticks >= 6 {
                    self.exit_emitted = true;
                    cx.emit(TerminalEvent::Exited(ExitStatus {
                        code: None,
                        signal: None,
                    }));
                }
            }
        }
        cx.notify();
    }

    /// Current terminal title reported via OSC 0/2.
    pub fn title(&self) -> Option<&str> {
        self.last_title.as_deref()
    }

    /// Current working directory reported via OSC 7 or initial spawn directory.
    pub fn cwd(&self) -> Option<&PathBuf> {
        self.last_cwd.as_ref()
    }

    /// Return true if a foreground child process other than the root shell is running.
    pub fn has_foreground_process(&mut self) -> bool {
        self.core.has_foreground_process()
    }

    /// Return true if the child process has exited.
    pub fn has_exited(&self) -> bool {
        self.exit_emitted
    }

    /// Write raw bytes directly to the underlying PTY.
    pub fn send_bytes(&self, bytes: &[u8]) {
        self.core.write_bytes(bytes);
    }

    /// Copy the current selection to the host clipboard (explicit user action).
    pub fn copy_selection(&self, cx: &mut Context<Self>) -> bool {
        if let Some(text) = self.core.selected_text()
            && !text.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            return true;
        }
        false
    }

    /// Paste from the host clipboard into the PTY (explicit user action).
    pub fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            self.core.paste_text(&text, self.config.scroll_on_input);
            self.core.sync_snapshot(&mut self.snapshot);
            cx.notify();
        }
    }

    /// Select all content in the terminal.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if self.core.select_all() {
            self.core.sync_snapshot(&mut self.snapshot);
            cx.notify();
        }
    }

    /// Clear active selection.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        self.core.clear_selection();
        self.core.sync_snapshot(&mut self.snapshot);
        cx.notify();
    }

    /// Reset the terminal screen and modes (RIS).
    pub fn reset_terminal(&mut self, cx: &mut Context<Self>) {
        self.core.reset();
        self.core.sync_snapshot(&mut self.snapshot);
        cx.notify();
    }

    /// Scroll the viewport to the live bottom.
    pub fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.core.scroll_viewport(ViewportScroll::Bottom);
        self.core.sync_snapshot(&mut self.snapshot);
        cx.notify();
    }

    /// Update the scrollback search query.
    pub fn set_search_query(&mut self, query: &str, cx: &mut Context<Self>) -> SearchState {
        self.search_query = query.to_string();
        self.search_state = self.core.set_search_query(query);
        self.core.sync_snapshot(&mut self.snapshot);
        cx.emit(TerminalEvent::SearchUpdated(self.search_state.clone()));
        cx.notify();
        self.search_state.clone()
    }

    /// Jump to the next (older) search match.
    pub fn search_next(&mut self, cx: &mut Context<Self>) -> SearchState {
        self.search_state = self.core.search_next();
        self.core.sync_snapshot(&mut self.snapshot);
        cx.emit(TerminalEvent::SearchUpdated(self.search_state.clone()));
        cx.notify();
        self.search_state.clone()
    }

    /// Jump to the previous (newer) search match.
    pub fn search_prev(&mut self, cx: &mut Context<Self>) -> SearchState {
        self.search_state = self.core.search_prev();
        self.core.sync_snapshot(&mut self.snapshot);
        cx.emit(TerminalEvent::SearchUpdated(self.search_state.clone()));
        cx.notify();
        self.search_state.clone()
    }

    /// Clear search highlights.
    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_state = self.core.set_search_query("");
        self.core.sync_snapshot(&mut self.snapshot);
        cx.emit(TerminalEvent::SearchUpdated(self.search_state.clone()));
        cx.notify();
    }

    /// Apply updated appearance/behavior settings at runtime.
    pub fn apply_settings(&mut self, cfg: &TerminalConfig, cx: &mut Context<Self>) {
        self.config.font_family = cfg.font_family.clone();
        self.config.font_size = cfg.font_size.clamp(8.0, 40.0);
        self.config.cursor_shape = cfg.cursor_shape;
        self.config.cursor_blink = cfg.cursor_blink;
        self.config.background_opacity = cfg.background_opacity.clamp(0.5, 1.0);
        self.config.bell = cfg.bell;
        self.config.scrollback_lines = cfg.scrollback_lines;
        self.config.palette = cfg.palette.clone();
        self.core.apply_palette(&self.config.palette);
        self.core
            .set_default_cursor(cfg.cursor_shape, cfg.cursor_blink);
        self.core.set_scrollback_limit(cfg.scrollback_lines);
        self.shape_cache.clear();
        self.core.sync_snapshot(&mut self.snapshot);
        cx.notify();
    }

    /// Adjust font size by `delta` points (clamped to `8.0..=40.0`).
    pub fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        self.config.font_size = (self.config.font_size + delta).clamp(8.0, 40.0);
        self.shape_cache.clear();
        cx.notify();
    }

    /// Reset font size to a specific size.
    pub fn set_font_size(&mut self, size: f32, cx: &mut Context<Self>) {
        self.config.font_size = size.clamp(8.0, 40.0);
        self.shape_cache.clear();
        cx.notify();
    }

    /// Terminate the session explicitly.
    pub fn terminate(&mut self) {
        self.core.terminate();
    }

    fn point_to_cell(&self, pos: Point<Pixels>) -> (u16, u16) {
        let ox: f32 = self.last_bounds.origin.x.into();
        let oy: f32 = self.last_bounds.origin.y.into();
        let px_x: f32 = pos.x.into();
        let px_y: f32 = pos.y.into();
        let rel_x = (px_x - ox - self.config.padding_px).max(0.0);
        let rel_y = (px_y - oy - self.config.padding_px).max(0.0);
        let col = (rel_x / self.metrics.cell_width.max(1.0)).floor() as u16;
        let row = (rel_y / self.metrics.cell_height.max(1.0)).floor() as u16;
        (
            col.min(self.snapshot.cols.saturating_sub(1)),
            row.min(self.snapshot.rows.saturating_sub(1)),
        )
    }

    fn mouse_geometry(&self) -> MouseGeometry {
        let w: f32 = self.last_bounds.size.width.into();
        let h: f32 = self.last_bounds.size.height.into();
        MouseGeometry {
            screen_width: w.round().max(1.0) as u32,
            screen_height: h.round().max(1.0) as u32,
            cell_width: self.metrics.cell_width.round().max(1.0) as u32,
            cell_height: self.metrics.cell_height.round().max(1.0) as u32,
            padding: self.config.padding_px.round().max(0.0) as u32,
        }
    }

    fn link_at_cell(&self, col: u16, row: u16) -> Option<(u16, u16, u16, String)> {
        if let Some(uri) = self.core.hyperlink_at(col, row)
            && is_safe_external_uri(&uri)
        {
            return Some((row, col, col.saturating_add(1), uri));
        }
        let line = self.snapshot.lines.get(usize::from(row))?;
        let link = detect_link_at_col(&line.plain_text, col)?;
        if is_safe_external_uri(&link.url) {
            Some((row, link.start_col, link.end_col, link.url))
        } else {
            None
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let mods = Modifiers {
            shift: ks.modifiers.shift,
            ctrl: ks.modifiers.control,
            alt: ks.modifiers.alt,
            super_key: ks.modifiers.platform,
        };

        // Terminal-owned clipboard and scrollback shortcuts (explicit user actions).
        if mods.ctrl && mods.shift && !mods.alt && !mods.super_key {
            match ks.key.as_str() {
                "c" | "C" => {
                    self.copy_selection(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" | "V" => {
                    self.paste_from_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" | "A" => {
                    self.select_all(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }

        if mods.shift && !mods.ctrl && !mods.alt && !mods.super_key {
            let scroll = match ks.key.as_str() {
                "pageup" => Some(ViewportScroll::Delta(-(self.snapshot.rows.max(1) as isize))),
                "pagedown" => Some(ViewportScroll::Delta(self.snapshot.rows.max(1) as isize)),
                "home" => Some(ViewportScroll::Top),
                "end" => Some(ViewportScroll::Bottom),
                _ => None,
            };
            if let Some(s) = scroll {
                self.core.scroll_viewport(s);
                self.core.sync_snapshot(&mut self.snapshot);
                cx.notify();
                cx.stop_propagation();
                return;
            }
        }

        // Let host app handle Ctrl+Shift+* (tabs/splits/find) and Ctrl+, (settings).
        if (mods.ctrl && mods.shift)
            || (mods.ctrl && matches!(ks.key.as_str(), "," | "+" | "=" | "-" | "0"))
        {
            return;
        }

        let key = map_gpui_key(&ks.key);
        let text = ks
            .key_char
            .as_deref()
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b >= 0x20 && b != 0x7f));
        let unshifted = ks
            .key
            .chars()
            .next()
            .filter(|_| ks.key.chars().count() == 1);

        let sent = self.core.send_key(
            KeyInput {
                key,
                mods,
                text,
                unshifted,
                repeat: event.is_held,
            },
            self.config.scroll_on_input,
        );
        if sent {
            self.cursor_blink_on = true;
            self.core.clear_selection();
            self.core.sync_snapshot(&mut self.snapshot);
            cx.notify();
            cx.stop_propagation();
        }
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        let (col, row) = self.point_to_cell(event.position);
        let mods = Modifiers {
            shift: event.modifiers.shift,
            ctrl: event.modifiers.control,
            alt: event.modifiers.alt,
            super_key: event.modifiers.platform,
        };

        // Explicit Ctrl+Click opens a safe link under the cursor.
        if event.button == MouseButton::Left
            && event.modifiers.control
            && let Some((_, _, _, url)) = self.link_at_cell(col, row)
        {
            cx.emit(TerminalEvent::OpenLink(url));
            return;
        }

        // Right-click opens context menu unless the app captured mouse tracking without Shift.
        if event.button == MouseButton::Right
            && (event.modifiers.shift || !self.core.mouse_tracking_enabled())
        {
            let link = self.link_at_cell(col, row).map(|(_, _, _, u)| u);
            let has_selection = self.core.selected_text().is_some_and(|t| !t.is_empty());
            cx.emit(TerminalEvent::ContextMenuRequested {
                position: event.position,
                link,
                has_selection,
            });
            cx.stop_propagation();
            return;
        }

        // Forward to terminal mouse reporting when enabled (Shift bypasses for local selection).
        if !event.modifiers.shift && self.core.mouse_tracking_enabled() {
            let btn = match event.button {
                MouseButton::Left => Some(MouseButtonKind::Left),
                MouseButton::Middle => Some(MouseButtonKind::Middle),
                MouseButton::Right => Some(MouseButtonKind::Right),
                _ => None,
            };
            if btn.is_some() {
                self.mouse_down_button = Some(event.button);
                let ox: f32 = self.last_bounds.origin.x.into();
                let oy: f32 = self.last_bounds.origin.y.into();
                let px_x: f32 = event.position.x.into();
                let px_y: f32 = event.position.y.into();
                self.core.send_mouse(
                    MouseInput {
                        action: MouseActionKind::Press,
                        button: btn,
                        mods,
                        x: (px_x - ox).max(0.0),
                        y: (px_y - oy).max(0.0),
                        any_button_pressed: true,
                    },
                    self.mouse_geometry(),
                );
                return;
            }
        }

        if event.button == MouseButton::Left {
            self.mouse_down_button = Some(MouseButton::Left);
            match event.click_count {
                2 => {
                    self.drag_anchor = None;
                    self.core.select_word_at(col, row);
                }
                3.. => {
                    self.drag_anchor = None;
                    self.core.select_line_at(col, row);
                }
                _ => {
                    self.drag_anchor = Some((col, row));
                    self.core.clear_selection();
                }
            }
            self.core.sync_snapshot(&mut self.snapshot);
            cx.notify();
        }
    }

    fn handle_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (col, row) = self.point_to_cell(event.position);
        let mods = Modifiers {
            shift: event.modifiers.shift,
            ctrl: event.modifiers.control,
            alt: event.modifiers.alt,
            super_key: event.modifiers.platform,
        };

        if event.modifiers.control {
            let new_hover = self.link_at_cell(col, row);
            if new_hover != self.hovered_link {
                self.hovered_link = new_hover;
                cx.notify();
            }
        } else if self.hovered_link.is_some() {
            self.hovered_link = None;
            cx.notify();
        }

        if !event.modifiers.shift && self.core.mouse_tracking_enabled() {
            let ox: f32 = self.last_bounds.origin.x.into();
            let oy: f32 = self.last_bounds.origin.y.into();
            let px_x: f32 = event.position.x.into();
            let px_y: f32 = event.position.y.into();
            let btn = match self.mouse_down_button {
                Some(MouseButton::Left) => Some(MouseButtonKind::Left),
                Some(MouseButton::Middle) => Some(MouseButtonKind::Middle),
                Some(MouseButton::Right) => Some(MouseButtonKind::Right),
                _ => None,
            };
            self.core.send_mouse(
                MouseInput {
                    action: MouseActionKind::Motion,
                    button: btn,
                    mods,
                    x: (px_x - ox).max(0.0),
                    y: (px_y - oy).max(0.0),
                    any_button_pressed: self.mouse_down_button.is_some(),
                },
                self.mouse_geometry(),
            );
            return;
        }

        if let Some((ac, ar)) = self.drag_anchor
            && self.mouse_down_button == Some(MouseButton::Left)
        {
            self.core.select_cells(ac, ar, col, row);
            self.core.sync_snapshot(&mut self.snapshot);
            cx.notify();
        }
    }

    fn handle_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        let mods = Modifiers {
            shift: event.modifiers.shift,
            ctrl: event.modifiers.control,
            alt: event.modifiers.alt,
            super_key: event.modifiers.platform,
        };
        if !event.modifiers.shift && self.core.mouse_tracking_enabled() {
            let btn = match event.button {
                MouseButton::Left => Some(MouseButtonKind::Left),
                MouseButton::Middle => Some(MouseButtonKind::Middle),
                MouseButton::Right => Some(MouseButtonKind::Right),
                _ => None,
            };
            if btn.is_some() {
                let ox: f32 = self.last_bounds.origin.x.into();
                let oy: f32 = self.last_bounds.origin.y.into();
                let px_x: f32 = event.position.x.into();
                let px_y: f32 = event.position.y.into();
                self.core.send_mouse(
                    MouseInput {
                        action: MouseActionKind::Release,
                        button: btn,
                        mods,
                        x: (px_x - ox).max(0.0),
                        y: (px_y - oy).max(0.0),
                        any_button_pressed: false,
                    },
                    self.mouse_geometry(),
                );
            }
        }
        self.mouse_down_button = None;
        self.drag_anchor = None;
    }

    fn handle_scroll_wheel(
        &mut self,
        event: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let delta_lines: isize = match event.delta {
            ScrollDelta::Lines(pt) => {
                if pt.y > 0.0 {
                    -(pt.y.ceil() as isize).max(1)
                } else if pt.y < 0.0 {
                    ((-pt.y).ceil() as isize).max(1)
                } else {
                    0
                }
            }
            ScrollDelta::Pixels(pt) => {
                let y: f32 = pt.y.into();
                let lines = (y / self.metrics.cell_height.max(1.0)).round() as isize;
                -lines
            }
        };
        if delta_lines == 0 {
            return;
        }

        if !event.modifiers.shift && self.core.mouse_tracking_enabled() {
            let btn = if delta_lines < 0 {
                MouseButtonKind::WheelUp
            } else {
                MouseButtonKind::WheelDown
            };
            let ox: f32 = self.last_bounds.origin.x.into();
            let oy: f32 = self.last_bounds.origin.y.into();
            let px_x: f32 = event.position.x.into();
            let px_y: f32 = event.position.y.into();
            let mods = Modifiers {
                shift: event.modifiers.shift,
                ctrl: event.modifiers.control,
                alt: event.modifiers.alt,
                super_key: event.modifiers.platform,
            };
            self.core.send_mouse(
                MouseInput {
                    action: MouseActionKind::Press,
                    button: Some(btn),
                    mods,
                    x: (px_x - ox).max(0.0),
                    y: (px_y - oy).max(0.0),
                    any_button_pressed: false,
                },
                self.mouse_geometry(),
            );
            return;
        }

        if self.core.is_alternate_screen() {
            let seq = if delta_lines < 0 {
                b"\x1b[A"
            } else {
                b"\x1b[B"
            };
            for _ in 0..delta_lines.unsigned_abs().min(6) {
                self.core.write_bytes(seq);
            }
            return;
        }

        self.core
            .scroll_viewport(ViewportScroll::Delta(delta_lines * 3));
        self.core.sync_snapshot(&mut self.snapshot);
        cx.notify();
    }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        if focused != self.was_focused {
            self.was_focused = focused;
            self.cursor_blink_on = true;
            self.core.send_focus(focused);
        }

        self.metrics = measure_cell_metrics(
            &self.config.font_family,
            self.config.font_size,
            self.config.line_height_ratio,
            window,
        );

        let entity = cx.entity().clone();
        let cursor_style = if self.hovered_link.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::IBeam
        };

        div()
            .size_full()
            .track_focus(&self.focus_handle)
            .cursor(cursor_style)
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::handle_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::handle_mouse_down))
            .on_mouse_move(cx.listener(Self::handle_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::handle_mouse_up))
            .on_mouse_up(MouseButton::Right, cx.listener(Self::handle_mouse_up))
            .on_scroll(cx.listener(Self::handle_scroll_wheel))
            .child(
                canvas(
                    move |bounds, _window, cx| {
                        entity.update(cx, |view, _cx| {
                            view.last_bounds = bounds;
                            let w: f32 = bounds.size.width.into();
                            let h: f32 = bounds.size.height.into();
                            let inner_w = (w - view.config.padding_px * 2.0).max(16.0);
                            let inner_h = (h - view.config.padding_px * 2.0).max(16.0);
                            let cols = (inner_w / view.metrics.cell_width.max(1.0))
                                .floor()
                                .clamp(2.0, 500.0) as u16;
                            let rows = (inner_h / view.metrics.cell_height.max(1.0))
                                .floor()
                                .clamp(1.0, 200.0) as u16;
                            if (cols, rows) != view.last_grid {
                                view.last_grid = (cols, rows);
                                view.core.resize(
                                    cols,
                                    rows,
                                    view.metrics.cell_width.round() as u32,
                                    view.metrics.cell_height.round() as u32,
                                );
                                view.core.sync_snapshot(&mut view.snapshot);
                            }
                        });
                        bounds
                    },
                    {
                        let entity = cx.entity().clone();
                        move |bounds, _prepaint, window, cx| {
                            entity.update(cx, |view, cx| {
                                let scrollbar = view.core.scrollbar();
                                let bell_flash_alpha = view
                                    .bell_flash_until
                                    .map(|until| {
                                        let now = Instant::now();
                                        if now >= until {
                                            0.0
                                        } else {
                                            (until - now).as_secs_f32() / 0.22
                                        }
                                    })
                                    .unwrap_or(0.0);
                                if bell_flash_alpha <= 0.0 {
                                    view.bell_flash_until = None;
                                }
                                let hovered =
                                    view.hovered_link.as_ref().map(|(r, s, e, _)| (*r, *s, *e));
                                let params = PaintParams {
                                    snapshot: &view.snapshot,
                                    palette: &view.config.palette,
                                    font_family: &view.config.font_family,
                                    metrics: view.metrics,
                                    padding_px: view.config.padding_px,
                                    background_opacity: view.config.background_opacity,
                                    focused,
                                    cursor_blink_on: view.cursor_blink_on,
                                    search_highlights: &view.search_state.viewport_highlights,
                                    scrollbar,
                                    hovered_link: hovered,
                                    bell_flash_alpha,
                                };
                                paint_terminal(bounds, &params, &mut view.shape_cache, window, cx);
                            });
                        }
                    },
                )
                .size_full()
                .min_h(px(32.0)),
            )
    }
}

fn map_gpui_key(key: &str) -> KeyCode {
    match key {
        "enter" => KeyCode::Enter,
        "tab" => KeyCode::Tab,
        "backspace" => KeyCode::Backspace,
        "escape" => KeyCode::Escape,
        "space" => KeyCode::Space,
        "delete" => KeyCode::Delete,
        "insert" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "f1" => KeyCode::F(1),
        "f2" => KeyCode::F(2),
        "f3" => KeyCode::F(3),
        "f4" => KeyCode::F(4),
        "f5" => KeyCode::F(5),
        "f6" => KeyCode::F(6),
        "f7" => KeyCode::F(7),
        "f8" => KeyCode::F(8),
        "f9" => KeyCode::F(9),
        "f10" => KeyCode::F(10),
        "f11" => KeyCode::F(11),
        "f12" => KeyCode::F(12),
        s if s.len() == 1 => match s.as_bytes()[0] as char {
            c if c.is_ascii_alphabetic() => KeyCode::Letter(c),
            c if c.is_ascii_digit() => KeyCode::Digit(c),
            c => KeyCode::Punct(c),
        },
        _ => KeyCode::Unidentified,
    }
}
