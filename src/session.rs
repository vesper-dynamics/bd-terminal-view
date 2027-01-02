//! Interactive terminal session coupling `bd-pty` and `ghostty-vt-ffi`.
//!
//! A dedicated background reader thread drains the PTY master descriptor into
//! `VtTerminal` under a short mutex lock and signals the UI layer via a
//! coalesced wakeup channel so high-throughput output never blocks GPUI.

use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use bd_pty::{ExitStatus, PtyConfig, PtySize, PtyWriter};
use ghostty_vt_ffi::{
    KeyInput, MouseGeometry, MouseInput, RenderSnapshot, ScrollbarInfo, SearchState,
    ViewportScroll, VtError, VtTerminal,
};

use crate::config::TerminalConfig;
use crate::palette::TerminalPalette;

/// What the running program has reported so far.
#[derive(Clone, Debug, Default)]
pub struct SessionState {
    /// Latest window title reported via OSC 0/2.
    pub title: Option<String>,
    /// Latest working directory reported via OSC 7.
    pub working_directory: Option<PathBuf>,
    /// Monotonic bell counter incremented on BEL.
    pub bell_count: u64,
    /// Exit status once the child process terminates.
    pub exit_status: Option<ExitStatus>,
}

/// Errors produced when starting a terminal session.
#[derive(Debug)]
pub enum SessionError {
    /// The shell or its PTY could not be started.
    Pty(bd_pty::Error),
    /// The thread that reads terminal output could not be started.
    Reader(std::io::Error),
    /// `libghostty-vt` initialization failed.
    Vt(VtError),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Pty(e) => write!(f, "PTY error: {e}"),
            Self::Reader(e) => write!(f, "could not start the terminal reader: {e}"),
            Self::Vt(e) => write!(f, "VT error: {e}"),
        }
    }
}

impl std::error::Error for SessionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Pty(e) => Some(e),
            Self::Reader(e) => Some(e),
            Self::Vt(e) => Some(e),
        }
    }
}

/// Grid size in cells, with the pixel size of one cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalSize {
    /// Character columns.
    pub cols: u16,
    /// Character rows.
    pub rows: u16,
    /// Width of one cell in pixels.
    pub cell_width: u32,
    /// Height of one cell in pixels.
    pub cell_height: u32,
}

impl TerminalSize {
    fn pty(self) -> PtySize {
        let pixels = |cells: u16, cell: u32| {
            u16::try_from(u32::from(cells).saturating_mul(cell)).unwrap_or(u16::MAX)
        };
        PtySize {
            cols: self.cols,
            rows: self.rows,
            pixel_width: pixels(self.cols, self.cell_width),
            pixel_height: pixels(self.rows, self.cell_height),
        }
    }
}

/// Live PTY + `libghostty-vt` session. Dropping it ends the child process group.
pub struct TerminalSession {
    vt: Arc<Mutex<VtTerminal>>,
    state: Arc<Mutex<SessionState>>,
    pty: bd_pty::PtySession,
    writer: PtyWriter,
    dirty_flag: Arc<AtomicBool>,
    reader_eof: Arc<AtomicBool>,
}

impl TerminalSession {
    /// Spawn a new interactive session and start draining PTY output in the background.
    ///
    /// `on_wakeup` is called at most once per coalesced batch of PTY output or
    /// child exit so the UI thread can schedule a redraw without flooding.
    pub fn spawn(
        config: &TerminalConfig,
        size: TerminalSize,
        on_wakeup: Arc<dyn Fn() + Send + Sync>,
    ) -> Result<Self, SessionError> {
        let mut vt = VtTerminal::new(size.cols, size.rows, config.scrollback_lines)
            .map_err(SessionError::Vt)?;
        vt.set_palette(
            config.palette.foreground,
            config.palette.background,
            config.palette.cursor,
            &config.palette.ansi256,
        );
        vt.set_default_cursor(config.cursor_shape, config.cursor_blink);
        let _ = vt.resize(size.cols, size.rows, size.cell_width, size.cell_height);

        let pty_cfg = PtyConfig {
            shell: config.shell.clone(),
            working_directory: config.working_directory.clone(),
            env: Vec::new(),
            term: config.term.clone(),
            size: size.pty(),
        };

        let (pty, mut reader) = bd_pty::PtySession::spawn(pty_cfg).map_err(SessionError::Pty)?;
        let writer = pty.writer();

        let vt = Arc::new(Mutex::new(vt));
        let state = Arc::new(Mutex::new(SessionState {
            working_directory: config.working_directory.clone(),
            ..SessionState::default()
        }));
        let dirty_flag = Arc::new(AtomicBool::new(true));
        let reader_eof = Arc::new(AtomicBool::new(false));

        let vt_bg = Arc::clone(&vt);
        let state_bg = Arc::clone(&state);
        let dirty_bg = Arc::clone(&dirty_flag);
        let eof_bg = Arc::clone(&reader_eof);
        let reply_writer = writer.clone();
        let scroll_on_output = config.scroll_on_output;

        // Detached: its read ends when the child side of the PTY closes.
        thread::Builder::new()
            .name("bd-pty-reader".to_string())
            .spawn(move || {
                let mut buf = [0u8; 32 * 1024];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let effects = {
                                let Ok(mut guard) = vt_bg.lock() else {
                                    break;
                                };
                                let eff = guard.write_vt(&buf[..n]);
                                if scroll_on_output {
                                    guard.scroll_viewport(ViewportScroll::Bottom);
                                }
                                eff
                            };

                            if !effects.pty_replies.is_empty() {
                                let _ = reply_writer.write_all(&effects.pty_replies);
                            }

                            if (effects.title.is_some()
                                || effects.pwd.is_some()
                                || effects.bells > 0)
                                && let Ok(mut m) = state_bg.lock()
                            {
                                if let Some(t) = effects.title {
                                    m.title = Some(t);
                                }
                                if let Some(p) = effects.pwd {
                                    m.working_directory = Some(PathBuf::from(p));
                                }
                                m.bell_count =
                                    m.bell_count.saturating_add(u64::from(effects.bells));
                            }

                            if !dirty_bg.swap(true, Ordering::AcqRel) {
                                on_wakeup();
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
                eof_bg.store(true, Ordering::Release);
                dirty_bg.store(true, Ordering::Release);
                on_wakeup();
            })
            .map_err(SessionError::Reader)?;

        Ok(Self {
            vt,
            state,
            pty,
            writer,
            dirty_flag,
            reader_eof,
        })
    }

    /// Write raw bytes to the PTY.
    pub fn write_bytes(&self, bytes: &[u8]) {
        if !bytes.is_empty() {
            let _ = self.writer.write_all(bytes);
        }
    }

    /// Encode and send a keyboard event to the PTY.
    pub(crate) fn send_key(&self, input: KeyInput<'_>, scroll_on_input: bool) -> bool {
        let bytes = {
            let Ok(mut vt) = self.vt.lock() else {
                return false;
            };
            let encoded = vt.encode_key(input);
            if !encoded.is_empty() && scroll_on_input {
                vt.scroll_viewport(ViewportScroll::Bottom);
            }
            encoded
        };
        if bytes.is_empty() {
            return false;
        }
        self.write_bytes(&bytes);
        true
    }

    /// Encode and send a mouse event if mouse tracking is active.
    pub(crate) fn send_mouse(&self, input: MouseInput, geom: MouseGeometry) -> bool {
        let bytes = {
            let Ok(mut vt) = self.vt.lock() else {
                return false;
            };
            if !vt.mouse_tracking_enabled() {
                return false;
            }
            vt.encode_mouse(input, geom)
        };
        if !bytes.is_empty() {
            self.write_bytes(&bytes);
        }
        true
    }

    /// Encode and send pasted text (honoring DEC mode 2004 bracketed paste).
    pub fn paste_text(&self, text: &str, scroll_on_input: bool) {
        let bytes = {
            let Ok(mut vt) = self.vt.lock() else {
                return;
            };
            let encoded = vt.encode_paste(text);
            if !encoded.is_empty() && scroll_on_input {
                vt.scroll_viewport(ViewportScroll::Bottom);
            }
            encoded
        };
        self.write_bytes(&bytes);
    }

    /// Send focus-in / focus-out report if DEC mode 1004 is enabled.
    pub fn send_focus(&self, focused: bool) {
        let bytes = {
            let Ok(mut vt) = self.vt.lock() else {
                return;
            };
            vt.encode_focus(focused)
        };
        self.write_bytes(&bytes);
    }

    /// Resize both the VT grid and the PTY window size (`TIOCSWINSZ` + `SIGWINCH`).
    pub fn resize(&mut self, size: TerminalSize) {
        let size = TerminalSize {
            cols: size.cols.max(2),
            rows: size.rows.max(1),
            ..size
        };
        if let Ok(mut vt) = self.vt.lock() {
            let _ = vt.resize(size.cols, size.rows, size.cell_width, size.cell_height);
        }
        let _ = self.pty.resize(size.pty());
        self.dirty_flag.store(true, Ordering::Release);
    }

    /// Apply a new terminal palette at runtime.
    pub fn apply_palette(&self, palette: &TerminalPalette) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.set_palette(
                palette.foreground,
                palette.background,
                palette.cursor,
                &palette.ansi256,
            );
        }
        self.dirty_flag.store(true, Ordering::Release);
    }

    /// Update default cursor shape and blink.
    pub fn set_default_cursor(&self, shape: ghostty_vt_ffi::CursorShape, blink: bool) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.set_default_cursor(shape, blink);
        }
        self.dirty_flag.store(true, Ordering::Release);
    }

    /// Update scrollback line limit.
    pub fn set_scrollback_limit(&self, lines: usize) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.set_scrollback_limit(lines);
        }
    }

    /// Scroll the viewport.
    pub(crate) fn scroll_viewport(&self, scroll: ViewportScroll) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.scroll_viewport(scroll);
        }
        self.dirty_flag.store(true, Ordering::Release);
    }

    /// Reset the terminal state (RIS).
    pub fn reset(&self) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.reset();
        }
        self.dirty_flag.store(true, Ordering::Release);
    }

    /// Select viewport cells from `(sc, sr)` to `(ec, er)`.
    pub fn select_cells(&self, sc: u16, sr: u16, ec: u16, er: u16) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.select_cells(sc, sr, ec, er);
        }
    }

    /// Select the word at viewport cell `(col, row)`.
    pub fn select_word_at(&self, col: u16, row: u16) -> bool {
        self.vt
            .lock()
            .map(|mut vt| vt.select_word_at(col, row))
            .unwrap_or(false)
    }

    /// Select the line at viewport cell `(col, row)`.
    pub fn select_line_at(&self, col: u16, row: u16) -> bool {
        self.vt
            .lock()
            .map(|mut vt| vt.select_line_at(col, row))
            .unwrap_or(false)
    }

    /// Select all content.
    pub fn select_all(&self) -> bool {
        self.vt
            .lock()
            .map(|mut vt| vt.select_all())
            .unwrap_or(false)
    }

    /// Clear active selection.
    pub fn clear_selection(&self) {
        if let Ok(mut vt) = self.vt.lock() {
            vt.clear_selection();
        }
    }

    /// Copy the currently selected text, if any.
    pub fn selected_text(&self) -> Option<String> {
        self.vt.lock().ok().and_then(|mut vt| vt.selected_text())
    }

    /// Query OSC 8 hyperlink URI at viewport cell `(col, row)`.
    pub fn hyperlink_at(&self, col: u16, row: u16) -> Option<String> {
        self.vt
            .lock()
            .ok()
            .and_then(|mut vt| vt.hyperlink_at(col, row))
    }

    /// Set the scrollback search query. An empty query clears the search.
    pub fn set_search_query(&self, query: &str) -> SearchState {
        self.vt
            .lock()
            .map(|mut vt| vt.set_search_query(query))
            .unwrap_or_default()
    }

    /// Jump to next (older) match.
    pub fn search_next(&self) -> SearchState {
        self.vt
            .lock()
            .map(|mut vt| vt.search_next())
            .unwrap_or_default()
    }

    /// Jump to previous (newer) match.
    pub fn search_prev(&self) -> SearchState {
        self.vt
            .lock()
            .map(|mut vt| vt.search_prev())
            .unwrap_or_default()
    }

    /// Refresh current search highlights for the viewport.
    pub fn search_state(&self) -> SearchState {
        self.vt
            .lock()
            .map(|mut vt| vt.search_state())
            .unwrap_or_default()
    }

    /// Return whether mouse reporting is active.
    pub fn mouse_tracking_enabled(&self) -> bool {
        self.vt
            .lock()
            .map(|mut vt| vt.mouse_tracking_enabled())
            .unwrap_or(false)
    }

    /// Return whether the alternate screen is active.
    pub fn is_alternate_screen(&self) -> bool {
        self.vt
            .lock()
            .map(|mut vt| vt.is_alternate_screen())
            .unwrap_or(false)
    }

    /// Return current scrollbar state.
    pub(crate) fn scrollbar(&self) -> ScrollbarInfo {
        self.vt
            .lock()
            .map(|mut vt| vt.scrollbar())
            .unwrap_or_default()
    }

    /// Synchronize the retained [`RenderSnapshot`] from `libghostty-vt`.
    pub fn sync_snapshot(&self, snapshot: &mut RenderSnapshot) {
        self.dirty_flag.store(false, Ordering::Release);
        let Ok(mut vt) = self.vt.lock() else {
            return;
        };
        let _ = vt.update_render_snapshot(snapshot);
    }

    /// Poll child exit status and return latest [`SessionState`].
    pub fn poll_state(&mut self) -> SessionState {
        if let Ok(Some(status)) = self.pty.try_wait()
            && let Ok(mut m) = self.state.lock()
        {
            m.exit_status = Some(status);
        }
        self.state.lock().map(|m| m.clone()).unwrap_or_default()
    }

    /// Return true once the PTY reader thread has hit EOF/close.
    pub fn is_reader_eof(&self) -> bool {
        self.reader_eof.load(Ordering::Acquire)
    }

    /// Return true if a foreground child process other than the root shell is running.
    pub fn has_foreground_process(&mut self) -> bool {
        self.pty.has_foreground_process()
    }

    /// Explicitly terminate the session's process group.
    pub fn terminate(&mut self) {
        self.pty.terminate();
    }
}
