//! Reusable GPU-rendered GPUI terminal view backed by `libghostty-vt` and `bd-pty`.
//!
//! Embed [`TerminalView`] directly inside any GPUI application (such as
//! `bd-ember` or Synweft) without importing a standalone terminal app.
//!
//! ```no_run
//! use bd_terminal_view::{TerminalConfig, TerminalView};
//! // Inside a GPUI view constructor:
//! // let term = cx.new(|cx| TerminalView::new(TerminalConfig::default(), cx).unwrap());
//! ```

pub mod config;
pub mod links;
pub mod palette;
pub mod render;
pub mod session;
pub mod view;

pub use config::{BellMode, TerminalConfig};
pub use ghostty_vt_ffi::{
    CursorShape, DirtyKind, KeyCode, KeyInput, Modifiers, RenderSnapshot, Rgb, RuntimeVersion,
    SearchState, ViewportScroll, VtError, VtTerminal, runtime_version,
};
pub use links::{DetectedLink, detect_link_at_col, detect_links_in_row, is_safe_external_uri};
pub use palette::TerminalPalette;
pub use session::{SessionError, SessionMeta, TerminalCore};
pub use view::{TerminalEvent, TerminalView};
