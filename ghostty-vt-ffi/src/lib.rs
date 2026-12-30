//! Narrow, audited safe Rust wrapper around `libghostty-vt` 1.1.0.
//!
//! # Ownership and Thread-Safety
//!
//! Every `libghostty-vt` handle allocated by [`VtTerminal`] is owned
//! exclusively by that instance and released in strict dependency order on
//! [`Drop`] (search and formatter first, then render-state helpers, encoders,
//! the terminal handle itself, and finally the pinned callback userdata box).
//!
//! `VtTerminal` is [`Send`] because all owned handles and callback state move
//! together and are never aliased across threads, and `!Sync` because
//! `libghostty-vt` requires external serialization for all operations on a
//! single terminal. Callers sharing a terminal between a PTY reader thread and
//! a UI thread must wrap `VtTerminal` in a `Mutex`.
//!
//! # Clipboard Security Policy
//!
//! This wrapper intentionally never installs `GHOSTTY_TERMINAL_OPT_CLIPBOARD_READ`
//! or `GHOSTTY_TERMINAL_OPT_CLIPBOARD_WRITE` callbacks. Terminal escape
//! sequences (such as OSC 52 or OSC 5522) therefore cannot silently read or
//! write the host clipboard.

mod sys;

use std::ffi::{c_char, c_void};
use std::fmt;

use sys::*;

/// Linked `libghostty-vt` runtime version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeVersion {
    /// Major ABI version.
    pub major: u32,
    /// Minor feature version.
    pub minor: u32,
    /// Patch version.
    pub patch: u32,
}

/// Errors returned by the `libghostty-vt` FFI wrapper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VtError {
    /// Linked `libghostty-vt` version is incompatible with this wrapper.
    IncompatibleVersion {
        /// Linked runtime version.
        found: RuntimeVersion,
    },
    /// A `libghostty-vt` C API call returned a non-success status code.
    Api {
        /// Name of the failing C function.
        call: &'static str,
        /// Numeric `GhosttyResult` code.
        code: i32,
    },
}

impl fmt::Display for VtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IncompatibleVersion { found } => write!(
                f,
                "incompatible libghostty-vt runtime {}.{}.{} (expected 1.1+)",
                found.major, found.minor, found.patch
            ),
            Self::Api { call, code } => write!(f, "{call} failed with GhosttyResult({code})"),
        }
    }
}

impl std::error::Error for VtError {}

/// Query the linked `libghostty-vt` runtime version.
pub fn runtime_version() -> Result<RuntimeVersion, VtError> {
    // SAFETY: `ghostty_version()` returns a static, non-NULL, NUL-terminated C string.
    let ptr = unsafe { ghostty_version() };
    if ptr.is_null() {
        return Err(VtError::Api {
            call: "ghostty_version",
            code: GHOSTTY_NO_VALUE,
        });
    }
    // SAFETY: Library guarantees NUL-terminated static UTF-8 version string.
    let s = unsafe { std::ffi::CStr::from_ptr(ptr) }.to_string_lossy();
    let core = s.split(['-', '+']).next().unwrap_or(&s);
    let mut parts = core.split('.');
    let major = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .unwrap_or(0);
    Ok(RuntimeVersion {
        major,
        minor,
        patch,
    })
}

/// RGB color tuple.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rgb {
    /// Red channel (0-255).
    pub r: u8,
    /// Green channel (0-255).
    pub g: u8,
    /// Blue channel (0-255).
    pub b: u8,
}

impl Rgb {
    /// Construct an RGB color.
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    fn to_sys(self) -> GhosttyColorRgb {
        GhosttyColorRgb {
            r: self.r,
            g: self.g,
            b: self.b,
        }
    }

    fn from_sys(c: GhosttyColorRgb) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
        }
    }
}

/// Generate a harmonious 256-color terminal palette from 16 ANSI colors plus
/// default background and foreground colors using `libghostty-vt`'s CIELAB
/// palette generator.
pub fn generate_256_palette(ansi16: [Rgb; 16], bg: Rgb, fg: Rgb) -> [Rgb; 256] {
    let mut base = [GhosttyColorRgb::default(); 256];
    for (i, c) in ansi16.iter().enumerate() {
        base[i] = c.to_sys();
    }
    let mut out = [GhosttyColorRgb::default(); 256];
    let bg_sys = bg.to_sys();
    let fg_sys = fg.to_sys();
    // SAFETY: `base` and `out` are valid 256-element arrays; `skip` is NULL.
    unsafe {
        ghostty_color_palette_generate(
            base.as_ptr(),
            std::ptr::null(),
            &bg_sys,
            &fg_sys,
            true,
            out.as_mut_ptr(),
        );
    }
    out.map(Rgb::from_sys)
}

/// Cursor visual shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CursorShape {
    /// Vertical bar cursor.
    Bar,
    /// Filled block cursor.
    #[default]
    Block,
    /// Horizontal underline cursor.
    Underline,
    /// Hollow block outline (typically shown when unfocused).
    BlockHollow,
}

impl CursorShape {
    fn to_sys(self) -> GhosttyCursorStyle {
        match self {
            Self::Bar => GHOSTTY_CURSOR_STYLE_BAR,
            Self::Block => GHOSTTY_CURSOR_STYLE_BLOCK,
            Self::Underline => GHOSTTY_CURSOR_STYLE_UNDERLINE,
            Self::BlockHollow => GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW,
        }
    }

    fn from_sys(v: GhosttyCursorStyle) -> Self {
        match v {
            GHOSTTY_CURSOR_STYLE_BAR => Self::Bar,
            GHOSTTY_CURSOR_STYLE_UNDERLINE => Self::Underline,
            GHOSTTY_CURSOR_STYLE_BLOCK_HOLLOW => Self::BlockHollow,
            _ => Self::Block,
        }
    }
}

/// Cursor snapshot for rendering.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CursorSnapshot {
    /// Whether the cursor is visible within the current viewport.
    pub in_viewport: bool,
    /// Zero-based column in viewport coordinates.
    pub col: u16,
    /// Zero-based row in viewport coordinates.
    pub row: u16,
    /// Whether the cursor is enabled by DECTCEM.
    pub visible: bool,
    /// Whether the cursor should blink.
    pub blinking: bool,
    /// Visual shape of the cursor.
    pub shape: CursorShape,
    /// Optional explicit cursor color override from OSC 12.
    pub color: Option<Rgb>,
}

/// Dirty state after updating a [`RenderSnapshot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirtyKind {
    /// Nothing changed; caller may skip repaint.
    None,
    /// Only a subset of rows changed.
    Partial,
    /// Full viewport redraw is needed.
    Full,
}

/// Styling flags packed for fast run comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellFlags {
    /// Bold text weight.
    pub bold: bool,
    /// Italic slant.
    pub italic: bool,
    /// Dim / faint opacity.
    pub faint: bool,
    /// Underline style (`0` = none, `1` = single, `2` = double, `3` = curly, `4` = dotted, `5` = dashed).
    pub underline: u8,
    /// Strikethrough decoration.
    pub strikethrough: bool,
    /// Hidden / invisible text.
    pub invisible: bool,
    /// Cell has an OSC 8 hyperlink attached.
    pub has_hyperlink: bool,
}

/// A contiguous horizontal background color span on a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BgRun {
    /// Starting column (inclusive).
    pub start_col: u16,
    /// Number of columns spanned.
    pub cols: u16,
    /// Resolved RGB background color.
    pub color: Rgb,
}

/// A contiguous styled text run on a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSpan {
    /// Starting column in the terminal grid.
    pub start_col: u16,
    /// Number of grid columns covered by this run.
    pub cols: u16,
    /// UTF-8 text of the run (spaces preserved for alignment).
    pub text: String,
    /// Resolved foreground RGB color.
    pub fg: Rgb,
    /// Style flags for this run.
    pub flags: CellFlags,
}

/// Cached render representation of a single viewport row.
#[derive(Clone, Debug, Default)]
pub struct RenderRow {
    /// Monotonic generation bumped whenever this row is rebuilt.
    pub generation: u64,
    /// Opaque row identity from `libghostty-vt`.
    pub row_id: [u64; 2],
    /// Non-default background spans for batched quad painting.
    pub bg_runs: Vec<BgRun>,
    /// Styled text spans for batched shaping and painting.
    pub text_spans: Vec<TextSpan>,
    /// Plain row text (one character/grapheme per cell, trailing spaces trimmed)
    /// used for lightweight URL hover detection.
    pub plain_text: String,
    /// Optional inclusive selected column range `(start_col, end_col)`.
    pub selection: Option<(u16, u16)>,
}

/// Complete retained render snapshot updated incrementally from `libghostty-vt`.
#[derive(Clone, Debug, Default)]
pub struct RenderSnapshot {
    /// Viewport width in columns.
    pub cols: u16,
    /// Viewport height in rows.
    pub rows: u16,
    /// Active default background color.
    pub default_bg: Rgb,
    /// Active default foreground color.
    pub default_fg: Rgb,
    /// Active cursor state.
    pub cursor: CursorSnapshot,
    /// Viewport rows, length == `rows`.
    pub lines: Vec<RenderRow>,
    /// Monotonic counter incremented when any row updates.
    pub next_row_gen: u64,
}

/// Scrollbar geometry reported by `libghostty-vt`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollbarInfo {
    /// Total rows in scrollback + active area.
    pub total: u64,
    /// Top row offset of the current viewport.
    pub offset: u64,
    /// Visible viewport height in rows.
    pub len: u64,
}

/// Viewport scroll command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportScroll {
    /// Jump to top of scrollback.
    Top,
    /// Jump to bottom (live active area).
    Bottom,
    /// Scroll by a signed row delta (negative = up, positive = down).
    Delta(isize),
    /// Jump to an absolute row offset.
    Row(usize),
}

/// Side effects produced during a [`VtTerminal::write_vt`] call.
#[derive(Clone, Debug, Default)]
pub struct VtEffects {
    /// Bytes the terminal wants written back to the PTY (e.g. DSR/DA responses).
    pub pty_replies: Vec<u8>,
    /// New window title if changed by OSC 0/2.
    pub title: Option<String>,
    /// New working directory if reported by OSC 7.
    pub pwd: Option<String>,
    /// Number of BEL characters processed in this write.
    pub bells: u32,
}

/// Highlight range for a search match visible in the viewport.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportHighlight {
    /// Viewport row index.
    pub row: u16,
    /// Start column (inclusive).
    pub start_col: u16,
    /// End column (inclusive).
    pub end_col: u16,
    /// Whether this highlight belongs to the currently selected match.
    pub is_selected: bool,
}

/// Current search summary and visible viewport match highlights.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SearchState {
    /// Total matches across active screen and scrollback.
    pub total_matches: usize,
    /// Zero-based index of the currently selected match, if any.
    pub selected_index: Option<usize>,
    /// Highlights clipped to the current viewport.
    pub viewport_highlights: Vec<ViewportHighlight>,
}

/// Keyboard modifier bitmask for [`KeyInput`] and [`MouseInput`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    /// Shift modifier.
    pub shift: bool,
    /// Control modifier.
    pub ctrl: bool,
    /// Alt / Option modifier.
    pub alt: bool,
    /// Super / Meta modifier.
    pub super_key: bool,
}

impl Modifiers {
    fn to_sys(self) -> GhosttyMods {
        let mut m = 0u16;
        if self.shift {
            m |= GHOSTTY_MODS_SHIFT;
        }
        if self.ctrl {
            m |= GHOSTTY_MODS_CTRL;
        }
        if self.alt {
            m |= GHOSTTY_MODS_ALT;
        }
        if self.super_key {
            m |= GHOSTTY_MODS_SUPER;
        }
        m
    }
}

/// Logical key identifier mapped into `GhosttyKey`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyCode {
    /// Unidentified key (text-only fallback).
    Unidentified,
    /// Enter / Return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Escape.
    Escape,
    /// Space.
    Space,
    /// Delete.
    Delete,
    /// Insert.
    Insert,
    /// Home.
    Home,
    /// End.
    End,
    /// Page Up.
    PageUp,
    /// Page Down.
    PageDown,
    /// Arrow Up.
    Up,
    /// Arrow Down.
    Down,
    /// Arrow Left.
    Left,
    /// Arrow Right.
    Right,
    /// Function keys F1-F12 (1..=12).
    F(u8),
    /// ASCII letter `a`..=`z`.
    Letter(char),
    /// ASCII digit `0`..=`9`.
    Digit(char),
    /// Common punctuation key.
    Punct(char),
}

impl KeyCode {
    fn to_sys(self) -> GhosttyKey {
        match self {
            Self::Unidentified => GHOSTTY_KEY_UNIDENTIFIED,
            Self::Enter => GHOSTTY_KEY_ENTER,
            Self::Tab => GHOSTTY_KEY_TAB,
            Self::Backspace => GHOSTTY_KEY_BACKSPACE,
            Self::Escape => GHOSTTY_KEY_ESCAPE,
            Self::Space => GHOSTTY_KEY_SPACE,
            Self::Delete => GHOSTTY_KEY_DELETE,
            Self::Insert => GHOSTTY_KEY_INSERT,
            Self::Home => GHOSTTY_KEY_HOME,
            Self::End => GHOSTTY_KEY_END,
            Self::PageUp => GHOSTTY_KEY_PAGE_UP,
            Self::PageDown => GHOSTTY_KEY_PAGE_DOWN,
            Self::Up => GHOSTTY_KEY_ARROW_UP,
            Self::Down => GHOSTTY_KEY_ARROW_DOWN,
            Self::Left => GHOSTTY_KEY_ARROW_LEFT,
            Self::Right => GHOSTTY_KEY_ARROW_RIGHT,
            Self::F(n) if (1..=25).contains(&n) => GHOSTTY_KEY_F1 + i32::from(n - 1),
            Self::Letter(ch) if ch.is_ascii_alphabetic() => {
                GHOSTTY_KEY_A + i32::from(ch.to_ascii_lowercase() as u8 - b'a')
            }
            Self::Digit(ch) if ch.is_ascii_digit() => {
                GHOSTTY_KEY_DIGIT_0 + i32::from(ch as u8 - b'0')
            }
            Self::Punct('`') => GHOSTTY_KEY_BACKQUOTE,
            Self::Punct('\\') => GHOSTTY_KEY_BACKSLASH,
            Self::Punct('[') => GHOSTTY_KEY_BRACKET_LEFT,
            Self::Punct(']') => GHOSTTY_KEY_BRACKET_RIGHT,
            Self::Punct(',') => GHOSTTY_KEY_COMMA,
            Self::Punct('=') => GHOSTTY_KEY_EQUAL,
            Self::Punct('-') => GHOSTTY_KEY_MINUS,
            Self::Punct('.') => GHOSTTY_KEY_PERIOD,
            Self::Punct('\'') => GHOSTTY_KEY_QUOTE,
            Self::Punct(';') => GHOSTTY_KEY_SEMICOLON,
            Self::Punct('/') => GHOSTTY_KEY_SLASH,
            _ => GHOSTTY_KEY_UNIDENTIFIED,
        }
    }
}

/// Key event input to [`VtTerminal::encode_key`].
#[derive(Clone, Debug)]
pub struct KeyInput<'a> {
    /// Physical/logical key code.
    pub key: KeyCode,
    /// Active modifier keys.
    pub mods: Modifiers,
    /// UTF-8 text produced by the key, excluding C0 control characters.
    pub text: Option<&'a str>,
    /// Unshifted Unicode scalar value, if known.
    pub unshifted: Option<char>,
    /// Whether this event is a key repeat.
    pub repeat: bool,
}

/// Mouse button for [`MouseInput`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButtonKind {
    /// Left button.
    Left,
    /// Middle button.
    Middle,
    /// Right button.
    Right,
    /// Scroll wheel up (button 4).
    WheelUp,
    /// Scroll wheel down (button 5).
    WheelDown,
}

impl MouseButtonKind {
    fn to_sys(self) -> GhosttyMouseButton {
        match self {
            Self::Left => GHOSTTY_MOUSE_BUTTON_LEFT,
            Self::Middle => GHOSTTY_MOUSE_BUTTON_MIDDLE,
            Self::Right => GHOSTTY_MOUSE_BUTTON_RIGHT,
            Self::WheelUp => GHOSTTY_MOUSE_BUTTON_FOUR,
            Self::WheelDown => GHOSTTY_MOUSE_BUTTON_FIVE,
        }
    }
}

/// Mouse action for [`MouseInput`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseActionKind {
    /// Button pressed.
    Press,
    /// Button released.
    Release,
    /// Pointer moved.
    Motion,
}

impl MouseActionKind {
    fn to_sys(self) -> GhosttyMouseAction {
        match self {
            Self::Press => GHOSTTY_MOUSE_ACTION_PRESS,
            Self::Release => GHOSTTY_MOUSE_ACTION_RELEASE,
            Self::Motion => GHOSTTY_MOUSE_ACTION_MOTION,
        }
    }
}

/// Mouse event input to [`VtTerminal::encode_mouse`].
#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    /// Action kind.
    pub action: MouseActionKind,
    /// Optional button identity.
    pub button: Option<MouseButtonKind>,
    /// Active keyboard modifiers.
    pub mods: Modifiers,
    /// Pointer x in surface pixels.
    pub x: f32,
    /// Pointer y in surface pixels.
    pub y: f32,
    /// Whether any mouse button is currently held down.
    pub any_button_pressed: bool,
}

/// Surface geometry for mouse coordinate encoding.
#[derive(Clone, Copy, Debug)]
pub struct MouseGeometry {
    /// Full terminal surface width in pixels.
    pub screen_width: u32,
    /// Full terminal surface height in pixels.
    pub screen_height: u32,
    /// Cell width in pixels (clamped to >= 1).
    pub cell_width: u32,
    /// Cell height in pixels (clamped to >= 1).
    pub cell_height: u32,
    /// Padding in pixels.
    pub padding: u32,
}

struct CallbackState {
    pty_replies: Vec<u8>,
    title_dirty: bool,
    pwd_dirty: bool,
    bells: u32,
}

const XTVERSION_STR: &[u8] = b"bd-ember 0.1.0";

extern "C" fn on_write_pty(
    _term: GhosttyTerminal,
    userdata: *mut c_void,
    data: *const u8,
    len: usize,
) {
    if userdata.is_null() || data.is_null() || len == 0 {
        return;
    }
    // SAFETY: `userdata` points to the pinned `Box<CallbackState>` owned by `VtTerminal`,
    // and callbacks are only invoked synchronously inside serialized `VtTerminal` methods.
    unsafe {
        let state = &mut *(userdata as *mut CallbackState);
        let slice = std::slice::from_raw_parts(data, len);
        state.pty_replies.extend_from_slice(slice);
    }
}

extern "C" fn on_bell(_term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    // SAFETY: Same lifetime/serialization invariant as `on_write_pty`.
    unsafe {
        let state = &mut *(userdata as *mut CallbackState);
        state.bells = state.bells.saturating_add(1);
    }
}

extern "C" fn on_title_changed(_term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    // SAFETY: Same lifetime/serialization invariant as `on_write_pty`.
    unsafe {
        let state = &mut *(userdata as *mut CallbackState);
        state.title_dirty = true;
    }
}

extern "C" fn on_pwd_changed(_term: GhosttyTerminal, userdata: *mut c_void) {
    if userdata.is_null() {
        return;
    }
    // SAFETY: Same lifetime/serialization invariant as `on_write_pty`.
    unsafe {
        let state = &mut *(userdata as *mut CallbackState);
        state.pwd_dirty = true;
    }
}

extern "C" fn on_xtversion(_term: GhosttyTerminal, _userdata: *mut c_void) -> GhosttyString {
    GhosttyString {
        ptr: XTVERSION_STR.as_ptr(),
        len: XTVERSION_STR.len(),
    }
}

/// Safe RAII owner of a `libghostty-vt` terminal instance and its encoders,
/// render state, search engine, and formatter.
pub struct VtTerminal {
    terminal: GhosttyTerminal,
    render_state: GhosttyRenderState,
    row_iter: GhosttyRenderStateRowIterator,
    row_cells: GhosttyRenderStateRowCells,
    key_encoder: GhosttyKeyEncoder,
    key_event: GhosttyKeyEvent,
    mouse_encoder: GhosttyMouseEncoder,
    mouse_event: GhosttyMouseEvent,
    search: GhosttySearch,
    formatter: GhosttyFormatter,
    callbacks: Box<CallbackState>,
    search_active: bool,
}

// SAFETY: `VtTerminal` has unique ownership of all `libghostty-vt` handles and
// its boxed callback state; it does not implement `Sync`, so cross-thread
// access must be serialized (e.g. via `Mutex`).
unsafe impl Send for VtTerminal {}

fn check(call: &'static str, rc: GhosttyResult) -> Result<(), VtError> {
    if rc == GHOSTTY_SUCCESS {
        Ok(())
    } else {
        Err(VtError::Api { call, code: rc })
    }
}

impl VtTerminal {
    /// Create a new terminal emulator backed by `libghostty-vt`.
    pub fn new(cols: u16, rows: u16, scrollback_lines: usize) -> Result<Self, VtError> {
        let ver = runtime_version()?;
        if ver.major != 1 || ver.minor < 1 {
            return Err(VtError::IncompatibleVersion { found: ver });
        }

        let cols = cols.max(2);
        let rows = rows.max(1);

        let mut terminal: GhosttyTerminal = std::ptr::null_mut();
        let mut render_state: GhosttyRenderState = std::ptr::null_mut();
        let mut row_iter: GhosttyRenderStateRowIterator = std::ptr::null_mut();
        let mut row_cells: GhosttyRenderStateRowCells = std::ptr::null_mut();
        let mut key_encoder: GhosttyKeyEncoder = std::ptr::null_mut();
        let mut key_event: GhosttyKeyEvent = std::ptr::null_mut();
        let mut mouse_encoder: GhosttyMouseEncoder = std::ptr::null_mut();
        let mut mouse_event: GhosttyMouseEvent = std::ptr::null_mut();
        let mut search: GhosttySearch = std::ptr::null_mut();
        let mut formatter: GhosttyFormatter = std::ptr::null_mut();

        // SAFETY: All pointers are valid local out-parameters and checked immediately.
        let init_result = unsafe {
            check(
                "ghostty_terminal_new",
                ghostty_terminal_new(std::ptr::null(), &mut terminal, cols, rows),
            )
            .and_then(|()| {
                check(
                    "ghostty_render_state_new",
                    ghostty_render_state_new(std::ptr::null(), &mut render_state),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_render_state_row_iterator_new",
                    ghostty_render_state_row_iterator_new(std::ptr::null(), &mut row_iter),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_render_state_row_cells_new",
                    ghostty_render_state_row_cells_new(std::ptr::null(), &mut row_cells),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_key_encoder_new",
                    ghostty_key_encoder_new(std::ptr::null(), &mut key_encoder),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_key_event_new",
                    ghostty_key_event_new(std::ptr::null(), &mut key_event),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_mouse_encoder_new",
                    ghostty_mouse_encoder_new(std::ptr::null(), &mut mouse_encoder),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_mouse_event_new",
                    ghostty_mouse_event_new(std::ptr::null(), &mut mouse_event),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_search_new",
                    ghostty_search_new(std::ptr::null(), &mut search, terminal),
                )
            })
            .and_then(|()| {
                check(
                    "ghostty_formatter_terminal_new",
                    ghostty_formatter_terminal_new(std::ptr::null(), &mut formatter, terminal),
                )
            })
        };

        if let Err(err) = init_result {
            // SAFETY: Every `ghostty_*_free` accepts NULL safely.
            unsafe {
                ghostty_formatter_free(formatter);
                ghostty_search_free(search);
                ghostty_mouse_event_free(mouse_event);
                ghostty_mouse_encoder_free(mouse_encoder);
                ghostty_key_event_free(key_event);
                ghostty_key_encoder_free(key_encoder);
                ghostty_render_state_row_cells_free(row_cells);
                ghostty_render_state_row_iterator_free(row_iter);
                ghostty_render_state_free(render_state);
                ghostty_terminal_free(terminal);
            }
            return Err(err);
        }

        let mut callbacks = Box::new(CallbackState {
            pty_replies: Vec::new(),
            title_dirty: false,
            pwd_dirty: false,
            bells: 0,
        });
        let userdata_ptr = (&mut *callbacks as *mut CallbackState).cast::<c_void>();

        // SAFETY: `terminal` and `mouse_encoder` are valid, and `userdata_ptr` points to
        // the heap allocation inside `callbacks` which outlives `terminal`.
        unsafe {
            let _ = ghostty_terminal_set(terminal, GHOSTTY_TERMINAL_OPT_USERDATA, userdata_ptr);
            let write_cb: GhosttyTerminalWritePtyFn = on_write_pty;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_WRITE_PTY,
                write_cb as *const c_void,
            );
            let bell_cb: GhosttyTerminalBellFn = on_bell;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_BELL,
                bell_cb as *const c_void,
            );
            let title_cb: GhosttyTerminalTitleChangedFn = on_title_changed;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_TITLE_CHANGED,
                title_cb as *const c_void,
            );
            let pwd_cb: GhosttyTerminalPwdChangedFn = on_pwd_changed;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_PWD_CHANGED,
                pwd_cb as *const c_void,
            );
            let xtver_cb: GhosttyTerminalXtversionFn = on_xtversion;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_XTVERSION,
                xtver_cb as *const c_void,
            );

            // Bound scrollback both by line count and by a safe memory ceiling (32 MiB)
            // so rapid output cannot exhaust memory.
            let lines = scrollback_lines.max(100);
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&lines as *const usize).cast(),
            );
            let max_bytes: usize = 32 * 1024 * 1024;
            let _ = ghostty_terminal_set(
                terminal,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_BYTES,
                (&max_bytes as *const usize).cast(),
            );

            let track_last = true;
            let _ = ghostty_mouse_encoder_set(
                mouse_encoder,
                GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL,
                (&track_last as *const bool).cast(),
            );
        }

        Ok(Self {
            terminal,
            render_state,
            row_iter,
            row_cells,
            key_encoder,
            key_event,
            mouse_encoder,
            mouse_event,
            search,
            formatter,
            callbacks,
            search_active: false,
        })
    }

    /// Apply default foreground, background, cursor, and 256-color palette.
    pub fn set_palette(&mut self, fg: Rgb, bg: Rgb, cursor: Rgb, palette: &[Rgb; 256]) {
        let fg_sys = fg.to_sys();
        let bg_sys = bg.to_sys();
        let cur_sys = cursor.to_sys();
        let pal_sys: [GhosttyColorRgb; 256] = palette.map(Rgb::to_sys);
        // SAFETY: All pointers point to stack values of the exact documented C types.
        unsafe {
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_COLOR_FOREGROUND,
                (&fg_sys as *const GhosttyColorRgb).cast(),
            );
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_COLOR_BACKGROUND,
                (&bg_sys as *const GhosttyColorRgb).cast(),
            );
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_COLOR_CURSOR,
                (&cur_sys as *const GhosttyColorRgb).cast(),
            );
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_COLOR_PALETTE,
                pal_sys.as_ptr().cast(),
            );
        }
    }

    /// Configure the default cursor shape and blink state.
    pub fn set_default_cursor(&mut self, shape: CursorShape, blink: bool) {
        let style = shape.to_sys();
        // SAFETY: `style` and `blink` match the documented option value types.
        unsafe {
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_STYLE,
                (&style as *const GhosttyCursorStyle).cast(),
            );
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_DEFAULT_CURSOR_BLINK,
                (&blink as *const bool).cast(),
            );
        }
    }

    /// Configure the scrollback line limit.
    pub fn set_scrollback_limit(&mut self, lines: usize) {
        let lines = lines.max(100);
        // SAFETY: `lines` matches `size_t` for `GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES`.
        unsafe {
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_SCROLLBACK_MAX_LINES,
                (&lines as *const usize).cast(),
            );
        }
    }

    /// Resize the terminal grid and pixel cell dimensions.
    pub fn resize(
        &mut self,
        cols: u16,
        rows: u16,
        cell_width_px: u32,
        cell_height_px: u32,
    ) -> Result<(), VtError> {
        let cols = cols.max(2);
        let rows = rows.max(1);
        // SAFETY: `self.terminal` is a valid terminal handle.
        let rc = unsafe {
            ghostty_terminal_resize(
                self.terminal,
                cols,
                rows,
                cell_width_px.max(1),
                cell_height_px.max(1),
            )
        };
        check("ghostty_terminal_resize", rc)
    }

    /// Feed raw PTY output bytes into the VT parser and collect side effects.
    pub fn write_vt(&mut self, bytes: &[u8]) -> VtEffects {
        if bytes.is_empty() {
            return VtEffects::default();
        }
        // SAFETY: `bytes` is a valid readable slice and `self.terminal` is serialized.
        unsafe {
            ghostty_terminal_vt_write(self.terminal, bytes.as_ptr(), bytes.len());
        }

        let mut effects = VtEffects {
            pty_replies: std::mem::take(&mut self.callbacks.pty_replies),
            bells: std::mem::take(&mut self.callbacks.bells),
            ..VtEffects::default()
        };

        if std::mem::take(&mut self.callbacks.title_dirty) {
            effects.title = self.title();
        }
        if std::mem::take(&mut self.callbacks.pwd_dirty) {
            effects.pwd = self.pwd();
        }
        effects
    }

    /// Perform a full terminal reset (RIS).
    pub fn reset(&mut self) {
        // SAFETY: `self.terminal` is valid.
        unsafe {
            ghostty_terminal_reset(self.terminal);
        }
    }

    /// Current terminal title (set by OSC 0/2), if any.
    pub fn title(&mut self) -> Option<String> {
        let mut s = GhosttyString::default();
        // SAFETY: `s` is a valid `GhosttyString` out-parameter.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_TITLE,
                (&mut s as *mut GhosttyString).cast(),
            )
        };
        if rc != GHOSTTY_SUCCESS || s.ptr.is_null() || s.len == 0 {
            return None;
        }
        // SAFETY: `libghostty-vt` borrows valid bytes until the next terminal mutation.
        let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    /// Current working directory reported via OSC 7, if any.
    pub fn pwd(&mut self) -> Option<String> {
        let mut s = GhosttyString::default();
        // SAFETY: `s` is a valid `GhosttyString` out-parameter.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_PWD,
                (&mut s as *mut GhosttyString).cast(),
            )
        };
        if rc != GHOSTTY_SUCCESS || s.ptr.is_null() || s.len == 0 {
            return None;
        }
        // SAFETY: `libghostty-vt` borrows valid bytes until the next terminal mutation.
        let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
        let raw = String::from_utf8_lossy(bytes);
        Some(decode_osc7_path(&raw))
    }

    /// Scroll the viewport.
    pub fn scroll_viewport(&mut self, scroll: ViewportScroll) {
        let behavior = match scroll {
            ViewportScroll::Top => GhosttyTerminalScrollViewport {
                tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_TOP,
                value: GhosttyTerminalScrollViewportValue { _padding: [0; 2] },
            },
            ViewportScroll::Bottom => GhosttyTerminalScrollViewport {
                tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_BOTTOM,
                value: GhosttyTerminalScrollViewportValue { _padding: [0; 2] },
            },
            ViewportScroll::Delta(delta) => GhosttyTerminalScrollViewport {
                tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_DELTA,
                value: GhosttyTerminalScrollViewportValue { delta },
            },
            ViewportScroll::Row(row) => GhosttyTerminalScrollViewport {
                tag: GHOSTTY_TERMINAL_SCROLL_VIEWPORT_ROW,
                value: GhosttyTerminalScrollViewportValue { row },
            },
        };
        // SAFETY: `self.terminal` is valid.
        unsafe {
            let _ = ghostty_terminal_scroll_viewport(self.terminal, behavior);
        }
    }

    /// Read current scrollbar metrics.
    pub fn scrollbar(&mut self) -> ScrollbarInfo {
        let mut sb = GhosttyTerminalScrollbar::default();
        // SAFETY: `sb` matches `GhosttyTerminalScrollbar`.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_SCROLLBAR,
                (&mut sb as *mut GhosttyTerminalScrollbar).cast(),
            )
        };
        if rc != GHOSTTY_SUCCESS {
            return ScrollbarInfo::default();
        }
        ScrollbarInfo {
            total: sb.total,
            offset: sb.offset,
            len: sb.len,
        }
    }

    /// Return true when the alternate screen buffer is active.
    pub fn is_alternate_screen(&mut self) -> bool {
        let mut screen: i32 = GHOSTTY_TERMINAL_SCREEN_PRIMARY;
        // SAFETY: `screen` matches `GhosttyTerminalScreen`.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_ACTIVE_SCREEN,
                (&mut screen as *mut i32).cast(),
            )
        };
        rc == GHOSTTY_SUCCESS && screen == GHOSTTY_TERMINAL_SCREEN_ALTERNATE
    }

    /// Return true when the running application requested mouse reporting.
    pub fn mouse_tracking_enabled(&mut self) -> bool {
        let mut tracking = false;
        // SAFETY: `tracking` matches `bool` for `GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING`.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_MOUSE_TRACKING,
                (&mut tracking as *mut bool).cast(),
            )
        };
        rc == GHOSTTY_SUCCESS && tracking
    }

    /// Query whether a DEC private (`ansi = false`) or ANSI (`ansi = true`) mode is active.
    pub fn is_mode_enabled(&mut self, mode_num: u16, ansi: bool) -> bool {
        let mut cfg = GhosttyTerminalModeConfig {
            mode: ghostty_mode_new(mode_num, ansi),
            value: false,
        };
        // SAFETY: `cfg` matches `GhosttyTerminalModeConfig`.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_MODE,
                (&mut cfg as *mut GhosttyTerminalModeConfig).cast(),
            )
        };
        rc == GHOSTTY_SUCCESS && cfg.value
    }

    /// Encode a keyboard event using the terminal's active keyboard modes.
    pub fn encode_key(&mut self, input: KeyInput<'_>) -> Vec<u8> {
        let mut buf = [0u8; 128];
        let mut written = 0usize;
        let text_bytes = input.text.unwrap_or("").as_bytes();
        let utf8 = GhosttyString {
            ptr: if text_bytes.is_empty() {
                std::ptr::null()
            } else {
                text_bytes.as_ptr()
            },
            len: text_bytes.len(),
        };
        // SAFETY: `key_encoder`, `key_event`, and `terminal` are valid handles; `utf8`
        // borrows `text_bytes` only for the duration of this call and is cleared afterwards.
        unsafe {
            let _ = ghostty_key_encoder_set_from_terminal(self.key_encoder, self.terminal);
            let _ = ghostty_key_event_set_action(
                self.key_event,
                if input.repeat {
                    GHOSTTY_KEY_ACTION_REPEAT
                } else {
                    GHOSTTY_KEY_ACTION_PRESS
                },
            );
            let _ = ghostty_key_event_set_key(self.key_event, input.key.to_sys());
            let _ = ghostty_key_event_set_mods(self.key_event, input.mods.to_sys());
            let _ = ghostty_key_event_set_utf8(self.key_event, utf8);
            let _ = ghostty_key_event_set_unshifted_codepoint(
                self.key_event,
                input.unshifted.map_or(0, u32::from),
            );
            let rc = ghostty_key_encoder_encode(
                self.key_encoder,
                self.key_event,
                buf.as_mut_ptr(),
                buf.len(),
                &mut written,
            );
            let _ = ghostty_key_event_set_utf8(self.key_event, GhosttyString::default());
            if rc == GHOSTTY_SUCCESS {
                buf[..written].to_vec()
            } else {
                Vec::new()
            }
        }
    }

    /// Encode a mouse event when mouse reporting is active.
    pub fn encode_mouse(&mut self, input: MouseInput, geom: MouseGeometry) -> Vec<u8> {
        let mut buf = [0u8; 128];
        let mut written = 0usize;
        let size = GhosttyMouseEncoderSize {
            size: std::mem::size_of::<GhosttyMouseEncoderSize>(),
            screen_width: geom.screen_width.max(1),
            screen_height: geom.screen_height.max(1),
            cell_width: geom.cell_width.max(1),
            cell_height: geom.cell_height.max(1),
            padding_top: geom.padding,
            padding_bottom: geom.padding,
            padding_right: geom.padding,
            padding_left: geom.padding,
        };
        let any_pressed = input.any_button_pressed;
        // SAFETY: `mouse_encoder`, `mouse_event`, and `terminal` are valid handles.
        unsafe {
            let _ = ghostty_mouse_encoder_set_from_terminal(self.mouse_encoder, self.terminal);
            let _ = ghostty_mouse_encoder_set(
                self.mouse_encoder,
                GHOSTTY_MOUSE_ENCODER_OPT_SIZE,
                (&size as *const GhosttyMouseEncoderSize).cast(),
            );
            let _ = ghostty_mouse_encoder_set(
                self.mouse_encoder,
                GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED,
                (&any_pressed as *const bool).cast(),
            );
            let _ = ghostty_mouse_event_set_action(self.mouse_event, input.action.to_sys());
            if let Some(btn) = input.button {
                let _ = ghostty_mouse_event_set_button(self.mouse_event, btn.to_sys());
            } else {
                let _ = ghostty_mouse_event_clear_button(self.mouse_event);
            }
            let _ = ghostty_mouse_event_set_mods(self.mouse_event, input.mods.to_sys());
            let _ = ghostty_mouse_event_set_position(
                self.mouse_event,
                GhosttyMousePosition {
                    x: input.x,
                    y: input.y,
                },
            );
            let rc = ghostty_mouse_encoder_encode(
                self.mouse_encoder,
                self.mouse_event,
                buf.as_mut_ptr(),
                buf.len(),
                &mut written,
            );
            if rc == GHOSTTY_SUCCESS {
                buf[..written].to_vec()
            } else {
                Vec::new()
            }
        }
    }

    /// Encode text for pasting according to bracketed paste mode (DEC mode 2004).
    ///
    /// Unsafe control bytes (NUL, ESC, DEL) are sanitized by `libghostty-vt`.
    pub fn encode_paste(&mut self, text: &str) -> Vec<u8> {
        if text.is_empty() {
            return Vec::new();
        }
        let bracketed = self.is_mode_enabled(2004, false);
        let mut data = text.as_bytes().to_vec();
        let mut needed = 0usize;
        // SAFETY: `data` is mutable for in-place sanitization by `ghostty_paste_encode`.
        unsafe {
            let rc = ghostty_paste_encode(
                data.as_mut_ptr().cast::<c_char>(),
                data.len(),
                bracketed,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
            if rc == GHOSTTY_SUCCESS && needed == 0 {
                return Vec::new();
            }
            if rc != GHOSTTY_OUT_OF_SPACE {
                return Vec::new();
            }
            let mut out = vec![0u8; needed];
            let mut written = 0usize;
            let rc2 = ghostty_paste_encode(
                data.as_mut_ptr().cast::<c_char>(),
                data.len(),
                bracketed,
                out.as_mut_ptr(),
                out.len(),
                &mut written,
            );
            if rc2 == GHOSTTY_SUCCESS {
                out.truncate(written);
                out
            } else {
                Vec::new()
            }
        }
    }

    /// Encode a focus-in / focus-out report when DEC mode 1004 is enabled.
    pub fn encode_focus(&mut self, focused: bool) -> Vec<u8> {
        if !self.is_mode_enabled(1004, false) {
            return Vec::new();
        }
        let mut buf = [0u8; 16];
        let mut written = 0usize;
        let ev = if focused {
            GHOSTTY_FOCUS_GAINED
        } else {
            GHOSTTY_FOCUS_LOST
        };
        // SAFETY: `buf` is a 16-byte stack buffer, larger than `\x1b[I` / `\x1b[O`.
        let rc = unsafe {
            ghostty_focus_encode(
                ev,
                buf.as_mut_ptr().cast::<c_char>(),
                buf.len(),
                &mut written,
            )
        };
        if rc == GHOSTTY_SUCCESS {
            buf[..written].to_vec()
        } else {
            Vec::new()
        }
    }

    fn viewport_grid_ref(&self, col: u16, row: u16) -> Option<GhosttyGridRef> {
        let pt = GhosttyPoint {
            tag: GHOSTTY_POINT_TAG_VIEWPORT,
            value: GhosttyPointValue {
                coordinate: GhosttyPointCoordinate {
                    x: col,
                    y: u32::from(row),
                },
            },
        };
        let mut r = GhosttyGridRef::default();
        // SAFETY: `self.terminal` is valid and `r` is a valid out-parameter.
        let rc = unsafe { ghostty_terminal_grid_ref(self.terminal, pt, &mut r) };
        if rc == GHOSTTY_SUCCESS && !r.node.is_null() {
            Some(r)
        } else {
            None
        }
    }

    /// Set a cell-granular selection in viewport coordinates.
    pub fn select_cells(&mut self, start_col: u16, start_row: u16, end_col: u16, end_row: u16) {
        let (Some(start), Some(end)) = (
            self.viewport_grid_ref(start_col, start_row),
            self.viewport_grid_ref(end_col, end_row),
        ) else {
            return;
        };
        let sel = GhosttySelection {
            start,
            end,
            rectangle: false,
        };
        // SAFETY: Both `start` and `end` were freshly created from `self.terminal`.
        unsafe {
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_SELECTION,
                (&sel as *const GhosttySelection).cast(),
            );
        }
    }

    /// Select the word under viewport cell `(col, row)`.
    pub fn select_word_at(&mut self, col: u16, row: u16) -> bool {
        let Some(r) = self.viewport_grid_ref(col, row) else {
            return false;
        };
        let opts = GhosttyTerminalSelectWordOptions {
            size: std::mem::size_of::<GhosttyTerminalSelectWordOptions>(),
            r#ref: r,
            boundary_codepoints: std::ptr::null(),
            boundary_codepoints_len: 0,
        };
        let mut sel = GhosttySelection::default();
        // SAFETY: `r` is a fresh ref from `self.terminal`.
        unsafe {
            if ghostty_terminal_select_word(self.terminal, &opts, &mut sel) == GHOSTTY_SUCCESS {
                let _ = ghostty_terminal_set(
                    self.terminal,
                    GHOSTTY_TERMINAL_OPT_SELECTION,
                    (&sel as *const GhosttySelection).cast(),
                );
                return true;
            }
        }
        false
    }

    /// Select the line under viewport cell `(col, row)`.
    pub fn select_line_at(&mut self, col: u16, row: u16) -> bool {
        let Some(r) = self.viewport_grid_ref(col, row) else {
            return false;
        };
        let opts = GhosttyTerminalSelectLineOptions {
            size: std::mem::size_of::<GhosttyTerminalSelectLineOptions>(),
            r#ref: r,
            whitespace: std::ptr::null(),
            whitespace_len: 0,
            semantic_prompt_boundary: false,
        };
        let mut sel = GhosttySelection::default();
        // SAFETY: `r` is a fresh ref from `self.terminal`.
        unsafe {
            if ghostty_terminal_select_line(self.terminal, &opts, &mut sel) == GHOSTTY_SUCCESS {
                let _ = ghostty_terminal_set(
                    self.terminal,
                    GHOSTTY_TERMINAL_OPT_SELECTION,
                    (&sel as *const GhosttySelection).cast(),
                );
                return true;
            }
        }
        false
    }

    /// Select all content in the terminal (including scrollback).
    pub fn select_all(&mut self) -> bool {
        let mut sel = GhosttySelection::default();
        // SAFETY: `self.terminal` is valid.
        unsafe {
            if ghostty_terminal_select_all(self.terminal, &mut sel) == GHOSTTY_SUCCESS {
                let _ = ghostty_terminal_set(
                    self.terminal,
                    GHOSTTY_TERMINAL_OPT_SELECTION,
                    (&sel as *const GhosttySelection).cast(),
                );
                return true;
            }
        }
        false
    }

    /// Clear any active selection.
    pub fn clear_selection(&mut self) {
        // SAFETY: Passing NULL clears `GHOSTTY_TERMINAL_OPT_SELECTION`.
        unsafe {
            let _ = ghostty_terminal_set(
                self.terminal,
                GHOSTTY_TERMINAL_OPT_SELECTION,
                std::ptr::null(),
            );
        }
    }

    /// Return the currently selected text, unwrapped and right-trimmed like Ghostty.
    pub fn selected_text(&mut self) -> Option<String> {
        let mut sel = GhosttySelection::default();
        // SAFETY: `sel` matches `GhosttySelection`.
        let rc = unsafe {
            ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_SELECTION,
                (&mut sel as *mut GhosttySelection).cast(),
            )
        };
        if rc != GHOSTTY_SUCCESS {
            return None;
        }
        self.format_text(Some(&sel))
    }

    /// Return the entire terminal content as plain text (for tests and diagnostics).
    pub fn plain_text(&mut self) -> String {
        self.format_text(None).unwrap_or_default()
    }

    fn format_text(&mut self, selection: Option<&GhosttySelection>) -> Option<String> {
        let fmt_plain = GHOSTTY_FORMATTER_FORMAT_PLAIN;
        let unwrap = true;
        let trim = true;
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut len: usize = 0;
        // SAFETY: `self.formatter` is bound to `self.terminal`, and `ptr` is freed via `ghostty_free`.
        unsafe {
            let _ = ghostty_formatter_set(
                self.formatter,
                GHOSTTY_FORMATTER_OPT_EMIT,
                (&fmt_plain as *const GhosttyFormatterFormat).cast(),
            );
            let _ = ghostty_formatter_set(
                self.formatter,
                GHOSTTY_FORMATTER_OPT_UNWRAP,
                (&unwrap as *const bool).cast(),
            );
            let _ = ghostty_formatter_set(
                self.formatter,
                GHOSTTY_FORMATTER_OPT_TRIM,
                (&trim as *const bool).cast(),
            );
            let sel_ptr = selection
                .map(|s| (s as *const GhosttySelection).cast::<c_void>())
                .unwrap_or(std::ptr::null());
            let _ = ghostty_formatter_set(self.formatter, GHOSTTY_FORMATTER_OPT_SELECTION, sel_ptr);

            let rc = ghostty_formatter_format_alloc(
                self.formatter,
                std::ptr::null(),
                &mut ptr,
                &mut len,
            );
            let _ = ghostty_formatter_set(
                self.formatter,
                GHOSTTY_FORMATTER_OPT_SELECTION,
                std::ptr::null(),
            );
            if rc != GHOSTTY_SUCCESS {
                return None;
            }
            if ptr.is_null() || len == 0 {
                ghostty_free(std::ptr::null(), ptr, len);
                return Some(String::new());
            }
            let bytes = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf8_lossy(bytes).into_owned();
            ghostty_free(std::ptr::null(), ptr, len);
            Some(text)
        }
    }

    /// Return the OSC 8 hyperlink URI at viewport cell `(col, row)`, if any.
    pub fn hyperlink_at(&mut self, col: u16, row: u16) -> Option<String> {
        let r = self.viewport_grid_ref(col, row)?;
        let mut needed = 0usize;
        // SAFETY: `r` is a fresh ref from `self.terminal`.
        unsafe {
            let rc = ghostty_grid_ref_hyperlink_uri(&r, std::ptr::null_mut(), 0, &mut needed);
            if rc != GHOSTTY_OUT_OF_SPACE || needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed];
            let mut written = 0usize;
            if ghostty_grid_ref_hyperlink_uri(&r, buf.as_mut_ptr(), buf.len(), &mut written)
                == GHOSTTY_SUCCESS
            {
                buf.truncate(written);
                return Some(String::from_utf8_lossy(&buf).into_owned());
            }
        }
        None
    }

    /// Set or clear the search query and run search across screen + scrollback.
    pub fn set_search_query(&mut self, query: &str) -> SearchState {
        if query.is_empty() {
            self.search_active = false;
            // SAFETY: NULL clears the needle.
            unsafe {
                let _ =
                    ghostty_search_set(self.search, GHOSTTY_SEARCH_OPT_NEEDLE, std::ptr::null());
            }
            return SearchState::default();
        }
        self.search_active = true;
        let needle = GhosttyString {
            ptr: query.as_bytes().as_ptr(),
            len: query.len(),
        };
        // SAFETY: `needle` is copied by `ghostty_search_set`.
        unsafe {
            let _ = ghostty_search_set(
                self.search,
                GHOSTTY_SEARCH_OPT_NEEDLE,
                (&needle as *const GhosttyString).cast(),
            );
            let _ = ghostty_search_run(self.search);
            let _ = ghostty_search_select_next(self.search);
        }
        self.search_state()
    }

    /// Jump to the next (older) search match.
    pub fn search_next(&mut self) -> SearchState {
        if !self.search_active {
            return SearchState::default();
        }
        // SAFETY: `self.search` is valid.
        unsafe {
            let _ = ghostty_search_select_next(self.search);
        }
        self.search_state()
    }

    /// Jump to the previous (newer) search match.
    pub fn search_prev(&mut self) -> SearchState {
        if !self.search_active {
            return SearchState::default();
        }
        // SAFETY: `self.search` is valid.
        unsafe {
            let _ = ghostty_search_select_prev(self.search);
        }
        self.search_state()
    }

    /// Read current search totals and viewport-clipped highlight ranges.
    pub fn search_state(&mut self) -> SearchState {
        if !self.search_active {
            return SearchState::default();
        }
        let mut total = 0usize;
        let mut selected_idx = 0usize;
        let mut has_selected = false;
        let mut selected_match = GhosttySelection::default();
        let mut cols = 0u16;
        let mut rows = 0u16;

        // SAFETY: All output pointers match their documented C types.
        unsafe {
            let _ = ghostty_search_run(self.search);
            let _ = ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_COLS,
                (&mut cols as *mut u16).cast(),
            );
            let _ = ghostty_terminal_get(
                self.terminal,
                GHOSTTY_TERMINAL_DATA_ROWS,
                (&mut rows as *mut u16).cast(),
            );
            let _ = ghostty_search_get(
                self.search,
                GHOSTTY_SEARCH_DATA_TOTAL_MATCHES,
                (&mut total as *mut usize).cast(),
            );
            if ghostty_search_get(
                self.search,
                GHOSTTY_SEARCH_DATA_SELECTED_INDEX,
                (&mut selected_idx as *mut usize).cast(),
            ) == GHOSTTY_SUCCESS
            {
                has_selected = true;
                let _ = ghostty_search_get(
                    self.search,
                    GHOSTTY_SEARCH_DATA_SELECTED_MATCH,
                    (&mut selected_match as *mut GhosttySelection).cast(),
                );
            }
        }

        let mut highlights = Vec::new();
        let mut sel_buf = GhosttySelectionBuffer {
            ptr: std::ptr::null_mut(),
            cap: 0,
            len: 0,
        };
        // SAFETY: First call queries required capacity, second fills owned `Vec`.
        unsafe {
            let rc = ghostty_search_get(
                self.search,
                GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES,
                (&mut sel_buf as *mut GhosttySelectionBuffer).cast(),
            );
            if rc == GHOSTTY_OUT_OF_SPACE && sel_buf.len > 0 {
                let mut matches = vec![GhosttySelection::default(); sel_buf.len];
                sel_buf.ptr = matches.as_mut_ptr();
                sel_buf.cap = matches.len();
                if ghostty_search_get(
                    self.search,
                    GHOSTTY_SEARCH_DATA_VIEWPORT_MATCHES,
                    (&mut sel_buf as *mut GhosttySelectionBuffer).cast(),
                ) == GHOSTTY_SUCCESS
                {
                    let sel_coords = if has_selected {
                        self.selection_viewport_bounds(&selected_match, rows)
                    } else {
                        None
                    };
                    for m in &matches[..sel_buf.len] {
                        if let Some((sy, sx, ey, ex)) = self.selection_viewport_bounds(m, rows) {
                            let is_selected = sel_coords == Some((sy, sx, ey, ex));
                            for r in sy..=ey {
                                let start_col = if r == sy { sx } else { 0 };
                                let end_col = if r == ey { ex } else { cols.saturating_sub(1) };
                                highlights.push(ViewportHighlight {
                                    row: r,
                                    start_col,
                                    end_col,
                                    is_selected,
                                });
                            }
                        }
                    }
                }
            }
        }

        SearchState {
            total_matches: total,
            selected_index: has_selected.then_some(selected_idx),
            viewport_highlights: highlights,
        }
    }

    fn selection_viewport_bounds(
        &self,
        sel: &GhosttySelection,
        rows: u16,
    ) -> Option<(u16, u16, u16, u16)> {
        let mut start = GhosttyPointCoordinate::default();
        let mut end = GhosttyPointCoordinate::default();
        // SAFETY: `sel` holds fresh refs from the current terminal state.
        let (rc1, rc2) = unsafe {
            (
                ghostty_terminal_point_from_grid_ref(
                    self.terminal,
                    &sel.start,
                    GHOSTTY_POINT_TAG_VIEWPORT,
                    &mut start,
                ),
                ghostty_terminal_point_from_grid_ref(
                    self.terminal,
                    &sel.end,
                    GHOSTTY_POINT_TAG_VIEWPORT,
                    &mut end,
                ),
            )
        };
        if rc1 != GHOSTTY_SUCCESS || rc2 != GHOSTTY_SUCCESS {
            return None;
        }
        if start.y >= u32::from(rows) || end.y >= u32::from(rows) {
            return None;
        }
        let a = (start.y as u16, start.x);
        let b = (end.y as u16, end.x);
        let ((sy, sx), (ey, ex)) = if a <= b { (a, b) } else { (b, a) };
        Some((sy, sx, ey, ex))
    }

    /// Incrementally update `snapshot` from `libghostty-vt`'s render state.
    ///
    /// Clean rows are skipped when `libghostty-vt` reports
    /// `GHOSTTY_RENDER_STATE_DIRTY_PARTIAL`. Every updated row gets a fresh
    /// monotonic `generation` so the GPUI renderer can cache shaped lines per row.
    pub fn update_render_snapshot(
        &mut self,
        snapshot: &mut RenderSnapshot,
    ) -> Result<DirtyKind, VtError> {
        // SAFETY: `self.render_state` and `self.terminal` are valid handles.
        unsafe {
            check(
                "ghostty_render_state_update",
                ghostty_render_state_update(self.render_state, self.terminal),
            )?;
        }

        let mut dirty_raw: GhosttyRenderStateDirty = GHOSTTY_RENDER_STATE_DIRTY_FALSE;
        let mut cols: u16 = 0;
        let mut rows: u16 = 0;
        let mut colors = GhosttyRenderStateColors::default();
        let mut cursor = GhosttyRenderStateCursor::default();

        // SAFETY: All output pointers match their documented `GhosttyRenderStateData` types.
        unsafe {
            let _ = ghostty_render_state_get(
                self.render_state,
                GHOSTTY_RENDER_STATE_DATA_DIRTY,
                (&mut dirty_raw as *mut GhosttyRenderStateDirty).cast(),
            );
            let _ = ghostty_render_state_get(
                self.render_state,
                GHOSTTY_RENDER_STATE_DATA_COLS,
                (&mut cols as *mut u16).cast(),
            );
            let _ = ghostty_render_state_get(
                self.render_state,
                GHOSTTY_RENDER_STATE_DATA_ROWS,
                (&mut rows as *mut u16).cast(),
            );
            let _ = ghostty_render_state_get(
                self.render_state,
                GHOSTTY_RENDER_STATE_DATA_COLORS,
                (&mut colors as *mut GhosttyRenderStateColors).cast(),
            );
            let _ = ghostty_render_state_get(
                self.render_state,
                GHOSTTY_RENDER_STATE_DATA_CURSOR,
                (&mut cursor as *mut GhosttyRenderStateCursor).cast(),
            );
        }

        let default_bg = Rgb::from_sys(colors.background);
        let default_fg = Rgb::from_sys(colors.foreground);
        let new_cursor = CursorSnapshot {
            in_viewport: cursor.viewport_has_value,
            col: cursor.viewport_x,
            row: cursor.viewport_y,
            visible: cursor.visible,
            blinking: cursor.blinking,
            shape: CursorShape::from_sys(cursor.visual_style),
            color: cursor.viewport_has_value.then_some(()).and_then(|()| {
                colors
                    .cursor_has_value
                    .then(|| Rgb::from_sys(colors.cursor))
            }),
        };

        let size_changed = snapshot.cols != cols || snapshot.rows != rows;
        let colors_changed = snapshot.default_bg != default_bg || snapshot.default_fg != default_fg;
        let cursor_changed = snapshot.cursor != new_cursor;

        snapshot.cols = cols;
        snapshot.rows = rows;
        snapshot.default_bg = default_bg;
        snapshot.default_fg = default_fg;
        snapshot.cursor = new_cursor;

        if snapshot.lines.len() != usize::from(rows) {
            snapshot
                .lines
                .resize_with(usize::from(rows), RenderRow::default);
        }

        let dirty_kind = if size_changed || colors_changed {
            DirtyKind::Full
        } else {
            match dirty_raw {
                GHOSTTY_RENDER_STATE_DIRTY_FALSE => {
                    if cursor_changed {
                        DirtyKind::Partial
                    } else {
                        DirtyKind::None
                    }
                }
                GHOSTTY_RENDER_STATE_DIRTY_PARTIAL => DirtyKind::Partial,
                _ => DirtyKind::Full,
            }
        };

        if dirty_raw != GHOSTTY_RENDER_STATE_DIRTY_FALSE || size_changed || colors_changed {
            // SAFETY: `self.row_iter` is populated from `self.render_state` and only read
            // before the next `ghostty_render_state_update`.
            unsafe {
                let _ = ghostty_render_state_get(
                    self.render_state,
                    GHOSTTY_RENDER_STATE_DATA_ROW_ITERATOR,
                    (&mut self.row_iter as *mut GhosttyRenderStateRowIterator).cast(),
                );
                let mut y = 0u16;
                while ghostty_render_state_row_iterator_next_dirty(self.row_iter, &mut y) {
                    if usize::from(y) < snapshot.lines.len() {
                        snapshot.next_row_gen = snapshot.next_row_gen.wrapping_add(1).max(1);
                        let row_gen = snapshot.next_row_gen;
                        self.extract_row(
                            &mut snapshot.lines[usize::from(y)],
                            row_gen,
                            default_fg,
                            default_bg,
                        );
                    }
                }
                let _ = ghostty_render_state_clean(self.render_state);
            }
        }

        Ok(dirty_kind)
    }

    /// Extract a single row's background runs, styled text spans, plain text,
    /// and selection range from the currently positioned `self.row_iter`.
    ///
    /// # Safety
    /// `self.row_iter` must currently be positioned on a valid row from
    /// `ghostty_render_state_row_iterator_next_dirty`.
    unsafe fn extract_row(
        &mut self,
        row: &mut RenderRow,
        generation: u64,
        default_fg: Rgb,
        default_bg: Rgb,
    ) {
        row.generation = generation;
        row.bg_runs.clear();
        row.text_spans.clear();
        row.plain_text.clear();
        row.selection = None;

        let mut row_id = GhosttyRenderStateRowId::default();
        // SAFETY: Caller guarantees `self.row_iter` is positioned on a valid row.
        unsafe {
            if ghostty_render_state_row_get(
                self.row_iter,
                GHOSTTY_RENDER_STATE_ROW_DATA_ID,
                (&mut row_id as *mut GhosttyRenderStateRowId).cast(),
            ) == GHOSTTY_SUCCESS
            {
                row.row_id = row_id.bits;
            }

            let mut row_sel = GhosttyRenderStateRowSelection {
                size: std::mem::size_of::<GhosttyRenderStateRowSelection>(),
                start_x: 0,
                end_x: 0,
            };
            if ghostty_render_state_row_get(
                self.row_iter,
                GHOSTTY_RENDER_STATE_ROW_DATA_SELECTION,
                (&mut row_sel as *mut GhosttyRenderStateRowSelection).cast(),
            ) == GHOSTTY_SUCCESS
            {
                row.selection = Some((row_sel.start_x, row_sel.end_x));
            }

            if ghostty_render_state_row_get(
                self.row_iter,
                GHOSTTY_RENDER_STATE_ROW_DATA_CELLS,
                (&mut self.row_cells as *mut GhosttyRenderStateRowCells).cast(),
            ) != GHOSTTY_SUCCESS
            {
                return;
            }
        }

        let mut col: u16 = 0;
        let mut utf8_stack = [0u8; 64];
        let mut current_span: Option<TextSpan> = None;

        // SAFETY: `self.row_cells` was just populated for the active row.
        while unsafe { ghostty_render_state_row_cells_next(self.row_cells) } {
            let mut raw_cell: GhosttyCell = 0;
            let mut wide: GhosttyCellWide = GHOSTTY_CELL_WIDE_NARROW;
            let mut has_styling = false;
            let mut has_hyperlink = false;
            let mut style = GhosttyStyle::default();
            let mut fg_raw = GhosttyColorRgb::default();
            let mut bg_raw = GhosttyColorRgb::default();
            let mut has_fg = false;
            let mut has_bg = false;

            // SAFETY: `self.row_cells` is positioned on a valid cell.
            unsafe {
                let _ = ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_RAW,
                    (&mut raw_cell as *mut GhosttyCell).cast(),
                );
                let _ = ghostty_cell_get(
                    raw_cell,
                    GHOSTTY_CELL_DATA_WIDE,
                    (&mut wide as *mut GhosttyCellWide).cast(),
                );
                let _ = ghostty_cell_get(
                    raw_cell,
                    GHOSTTY_CELL_DATA_HAS_HYPERLINK,
                    (&mut has_hyperlink as *mut bool).cast(),
                );
                let _ = ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_HAS_STYLING,
                    (&mut has_styling as *mut bool).cast(),
                );
                if has_styling {
                    let _ = ghostty_render_state_row_cells_get(
                        self.row_cells,
                        GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_STYLE,
                        (&mut style as *mut GhosttyStyle).cast(),
                    );
                }
                if ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_FG_COLOR,
                    (&mut fg_raw as *mut GhosttyColorRgb).cast(),
                ) == GHOSTTY_SUCCESS
                {
                    has_fg = true;
                }
                if ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_BG_COLOR,
                    (&mut bg_raw as *mut GhosttyColorRgb).cast(),
                ) == GHOSTTY_SUCCESS
                {
                    has_bg = true;
                }
            }

            let mut fg = if has_fg {
                Rgb::from_sys(fg_raw)
            } else {
                default_fg
            };
            let mut bg = if has_bg {
                Rgb::from_sys(bg_raw)
            } else {
                default_bg
            };
            let inverse = (style.flags & GHOSTTY_STYLE_FLAG_INVERSE) != 0;
            if inverse {
                std::mem::swap(&mut fg, &mut bg);
            }

            // Batch adjacent non-default background cells into a single quad run.
            if bg != default_bg {
                if let Some(last) = row.bg_runs.last_mut()
                    && last.color == bg
                    && last.start_col + last.cols == col
                {
                    last.cols = last.cols.saturating_add(1);
                } else {
                    row.bg_runs.push(BgRun {
                        start_col: col,
                        cols: 1,
                        color: bg,
                    });
                }
            }

            // Wide spacer tails do not emit text; their width is accounted for by the lead cell.
            if wide == GHOSTTY_CELL_WIDE_SPACER_TAIL {
                col = col.saturating_add(1);
                continue;
            }

            let cell_width: u16 = if wide == GHOSTTY_CELL_WIDE_WIDE { 2 } else { 1 };

            let mut gbuf = GhosttyBuffer {
                ptr: utf8_stack.as_mut_ptr(),
                cap: utf8_stack.len(),
                len: 0,
            };
            let heap_text: Option<String>;
            let cell_str: &str = unsafe {
                let rc = ghostty_render_state_row_cells_get(
                    self.row_cells,
                    GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                    (&mut gbuf as *mut GhosttyBuffer).cast(),
                );
                if rc == GHOSTTY_SUCCESS && gbuf.len > 0 {
                    std::str::from_utf8(&utf8_stack[..gbuf.len]).unwrap_or(" ")
                } else if rc == GHOSTTY_OUT_OF_SPACE && gbuf.len > 0 {
                    let mut v = vec![0u8; gbuf.len];
                    let mut gbuf2 = GhosttyBuffer {
                        ptr: v.as_mut_ptr(),
                        cap: v.len(),
                        len: 0,
                    };
                    if ghostty_render_state_row_cells_get(
                        self.row_cells,
                        GHOSTTY_RENDER_STATE_ROW_CELLS_DATA_GRAPHEMES_UTF8,
                        (&mut gbuf2 as *mut GhosttyBuffer).cast(),
                    ) == GHOSTTY_SUCCESS
                    {
                        v.truncate(gbuf2.len);
                        heap_text = Some(String::from_utf8_lossy(&v).into_owned());
                        heap_text.as_deref().unwrap_or(" ")
                    } else {
                        " "
                    }
                } else {
                    " "
                }
            };

            row.plain_text.push_str(cell_str);

            let underline = ((style.flags & GHOSTTY_STYLE_UNDERLINE_MASK)
                >> GHOSTTY_STYLE_UNDERLINE_SHIFT) as u8;
            let strikethrough = (style.flags & GHOSTTY_STYLE_FLAG_STRIKETHROUGH) != 0;
            let is_blank_unstyled =
                cell_str == " " && underline == 0 && !strikethrough && !has_hyperlink;

            let flags = CellFlags {
                bold: (style.flags & GHOSTTY_STYLE_FLAG_BOLD) != 0,
                italic: (style.flags & GHOSTTY_STYLE_FLAG_ITALIC) != 0,
                faint: (style.flags & GHOSTTY_STYLE_FLAG_FAINT) != 0,
                underline,
                strikethrough,
                invisible: (style.flags & GHOSTTY_STYLE_FLAG_INVISIBLE) != 0,
                has_hyperlink,
            };

            if is_blank_unstyled && current_span.is_none() {
                col = col.saturating_add(1);
                continue;
            }

            let can_extend = current_span
                .as_ref()
                .is_some_and(|s| s.fg == fg && s.flags == flags && s.start_col + s.cols == col);

            if can_extend {
                if let Some(span) = current_span.as_mut() {
                    span.text.push_str(cell_str);
                    span.cols = span.cols.saturating_add(cell_width);
                }
            } else {
                if let Some(mut prev) = current_span.take() {
                    trim_trailing_unadorned_spaces(&mut prev);
                    if !prev.text.is_empty() {
                        row.text_spans.push(prev);
                    }
                }
                if !is_blank_unstyled {
                    current_span = Some(TextSpan {
                        start_col: col,
                        cols: cell_width,
                        text: cell_str.to_string(),
                        fg,
                        flags,
                    });
                }
            }

            col = col.saturating_add(1);
        }

        if let Some(mut prev) = current_span.take() {
            trim_trailing_unadorned_spaces(&mut prev);
            if !prev.text.is_empty() {
                row.text_spans.push(prev);
            }
        }
        let trimmed_len = row.plain_text.trim_end_matches(' ').len();
        row.plain_text.truncate(trimmed_len);
    }
}

fn trim_trailing_unadorned_spaces(span: &mut TextSpan) {
    if span.flags.underline != 0 || span.flags.strikethrough || span.flags.has_hyperlink {
        return;
    }
    let trimmed = span.text.trim_end_matches(' ').len();
    let removed = span.text.len() - trimmed;
    if removed > 0 {
        span.text.truncate(trimmed);
        span.cols = span.cols.saturating_sub(removed as u16);
    }
}

/// Decode an OSC 7 `file://host/path` URI into a local filesystem path when possible.
fn decode_osc7_path(raw: &str) -> String {
    let rest = if let Some(after) = raw.strip_prefix("file://") {
        // Strip optional hostname up to the first '/'.
        if let Some(idx) = after.find('/') {
            &after[idx..]
        } else {
            return raw.to_string();
        }
    } else {
        raw
    };
    percent_decode(rest)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl Drop for VtTerminal {
    fn drop(&mut self) {
        // SAFETY: Free in strict reverse dependency order so borrowed references
        // (`formatter`, `search`) are released before `terminal`, and `callbacks`
        // is dropped only after `terminal` is freed.
        unsafe {
            ghostty_formatter_free(self.formatter);
            ghostty_search_free(self.search);
            ghostty_mouse_event_free(self.mouse_event);
            ghostty_mouse_encoder_free(self.mouse_encoder);
            ghostty_key_event_free(self.key_event);
            ghostty_key_encoder_free(self.key_encoder);
            ghostty_render_state_row_cells_free(self.row_cells);
            ghostty_render_state_row_iterator_free(self.row_iter);
            ghostty_render_state_free(self.render_state);
            ghostty_terminal_free(self.terminal);
        }
    }
}
