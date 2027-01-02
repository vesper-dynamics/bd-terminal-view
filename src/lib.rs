//! Reusable GPU-rendered GPUI terminal view backed by `libghostty-vt` and `bd-pty`.
//!
//! Embed [`TerminalView`] directly inside any GPUI application (such as
//! `bd-ember` or Synweft) without importing a standalone terminal app.
//!
//! ```no_run
//! use bd_terminal_view::{SessionError, TerminalConfig, TerminalView};
//!
//! fn open(cx: &mut bd_gui::ui::App) -> Result<bd_gui::ui::Entity<TerminalView>, SessionError> {
//!     TerminalView::spawn(TerminalConfig::default(), cx)
//! }
//! ```
//!
//! [`TerminalSession`] is the same terminal without a window.

mod config;
mod links;
mod palette;
mod render;
mod session;
mod view;

pub use config::{BellMode, TerminalConfig};
pub use ghostty_vt_ffi::{
    CursorShape, RenderSnapshot, Rgb, RuntimeVersion, SearchState, VtError, runtime_version,
};
pub use links::is_safe_external_uri;
pub use palette::TerminalPalette;
pub use session::{SessionError, SessionState, TerminalSession, TerminalSize};
pub use view::{TerminalEvent, TerminalView};
