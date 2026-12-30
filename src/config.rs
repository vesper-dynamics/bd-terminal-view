//! Configuration types for [`crate::TerminalView`].

use std::path::PathBuf;

use bd_pty::ShellProfile;
use ghostty_vt_ffi::CursorShape;

use crate::palette::TerminalPalette;

/// Terminal bell handling mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BellMode {
    /// Subtle visual border flash on BEL.
    #[default]
    Visual,
    /// Ignore BEL silently.
    Off,
}

/// Configuration for creating a [`crate::TerminalView`].
#[derive(Clone, Debug)]
pub struct TerminalConfig {
    /// Shell profile or explicit command to spawn.
    pub shell: ShellProfile,
    /// Optional initial working directory.
    pub working_directory: Option<PathBuf>,
    /// Monospace font family name.
    pub font_family: String,
    /// Font size in logical pixels.
    pub font_size: f32,
    /// Line-height multiplier relative to font size (default `1.25`).
    pub line_height_ratio: f32,
    /// Default cursor shape.
    pub cursor_shape: CursorShape,
    /// Whether the cursor blinks when focused.
    pub cursor_blink: bool,
    /// Scrollback history limit in lines.
    pub scrollback_lines: usize,
    /// Automatically scroll to bottom when the user types input.
    pub scroll_on_input: bool,
    /// Automatically scroll to bottom when new output arrives.
    pub scroll_on_output: bool,
    /// Background opacity (`0.5..=1.0`, default `1.0`).
    pub background_opacity: f32,
    /// Bell behavior.
    pub bell: BellMode,
    /// Color palette.
    pub palette: TerminalPalette,
    /// Inner padding in logical pixels around the terminal grid.
    pub padding_px: f32,
    /// Advertised `TERM` environment value (default `xterm-256color`).
    pub term: String,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: ShellProfile::Default,
            working_directory: None,
            font_family: "JetBrains Mono".to_string(),
            font_size: 13.5,
            line_height_ratio: 1.25,
            cursor_shape: CursorShape::Block,
            cursor_blink: true,
            scrollback_lines: 10_000,
            scroll_on_input: true,
            scroll_on_output: false,
            background_opacity: 1.0,
            bell: BellMode::Visual,
            palette: TerminalPalette::default(),
            padding_px: 10.0,
            term: "xterm-256color".to_string(),
        }
    }
}
