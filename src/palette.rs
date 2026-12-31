//! Terminal color palettes integrated with `bd-theme` and Vesper Dusk.

use bd_theme::{Ink, Theme};
use ghostty_vt_ffi::{Rgb, generate_256_palette};

/// Complete terminal color palette (foreground, background, cursor, highlights,
/// and 256-color table).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalPalette {
    /// Default cell foreground color.
    pub foreground: Rgb,
    /// Default cell background color.
    pub background: Rgb,
    /// Default cursor color.
    pub cursor: Rgb,
    /// Selection overlay color (rendered translucent over cells).
    pub selection_bg: Rgb,
    /// Search match highlight color.
    pub search_bg: Rgb,
    /// Active (currently selected) search match highlight color.
    pub search_active_bg: Rgb,
    /// Full 256-color palette table passed to `libghostty-vt`.
    pub ansi256: [Rgb; 256],
}

impl Default for TerminalPalette {
    fn default() -> Self {
        Self::from_theme(Theme::Vesper)
    }
}

impl TerminalPalette {
    /// Build a cohesive terminal palette from a shared Baby Dragon [`Theme`].
    ///
    /// Vesper Dusk (`Theme::Vesper`) uses the signature charcoal-indigo
    /// background, crisp warm-white text, and soft violet/ember accents while
    /// preserving readable ANSI 16 colors.
    pub fn from_theme(theme: Theme) -> Self {
        let (fg, bg, cursor, selection_bg, search_bg, search_active_bg, ansi16) = match theme {
            Theme::Dragon => (
                Rgb::new(0xF5, 0xE9, 0xE9),
                Rgb::new(0x09, 0x07, 0x08),
                Rgb::new(0xEC, 0x73, 0x7D),
                Rgb::new(0x3E, 0x13, 0x1B),
                Rgb::new(0x52, 0x23, 0x2B),
                Rgb::new(0xEC, 0x73, 0x7D),
                DRAGON_ANSI16,
            ),
            Theme::Vesper => (
                Rgb::new(0xE8, 0xE6, 0xF0),
                Rgb::new(0x13, 0x13, 0x1A),
                Rgb::new(0xC8, 0xA8, 0xFF),
                Rgb::new(0x3B, 0x33, 0x5A),
                Rgb::new(0x52, 0x45, 0x7A),
                Rgb::new(0xD9, 0x8E, 0x32),
                VESPER_ANSI16,
            ),
            Theme::Ember => (
                Rgb::new(0xF1, 0xE9, 0xDF),
                Rgb::new(0x17, 0x14, 0x12),
                Rgb::new(0xF0, 0x9C, 0x48),
                Rgb::new(0x55, 0x38, 0x24),
                Rgb::new(0x63, 0x47, 0x2B),
                Rgb::new(0xF2, 0xA6, 0x49),
                EMBER_ANSI16,
            ),
            Theme::Dawn | Theme::Arctic => (
                Rgb::new(0x1F, 0x22, 0x2C),
                Rgb::new(0xF4, 0xF2, 0xEE),
                Rgb::new(0x6E, 0x4B, 0x9E),
                Rgb::new(0xD0, 0xC6, 0xE8),
                Rgb::new(0xE8, 0xD2, 0x96),
                Rgb::new(0xD9, 0x7B, 0x29),
                LIGHT_ANSI16,
            ),
            other => {
                let colors = other.colors();
                let fg = colors
                    .and_then(|c| Ink::Index(c.foreground).rgb())
                    .map(|[r, g, b]| Rgb::new(r, g, b))
                    .unwrap_or(Rgb::new(0xE8, 0xE6, 0xF0));
                let bg = colors
                    .and_then(|c| Ink::Index(c.background).rgb())
                    .map(|[r, g, b]| Rgb::new(r, g, b))
                    .unwrap_or(Rgb::new(0x13, 0x13, 0x1A));
                let accent = colors
                    .and_then(|c| Ink::Index(c.accent).rgb())
                    .map(|[r, g, b]| Rgb::new(r, g, b))
                    .unwrap_or(Rgb::new(0xC8, 0xA8, 0xFF));
                let sel = colors
                    .and_then(|c| Ink::Index(c.selected.1).rgb())
                    .map(|[r, g, b]| Rgb::new(r, g, b))
                    .unwrap_or(Rgb::new(0x3B, 0x33, 0x5A));
                (
                    fg,
                    bg,
                    accent,
                    sel,
                    Rgb::new(0x4E, 0x46, 0x6E),
                    accent,
                    VESPER_ANSI16,
                )
            }
        };

        let ansi256 = generate_256_palette(ansi16, bg, fg);
        Self {
            foreground: fg,
            background: bg,
            cursor,
            selection_bg,
            search_bg,
            search_active_bg,
            ansi256,
        }
    }
}

const VESPER_ANSI16: [Rgb; 16] = [
    Rgb::new(0x1E, 0x1E, 0x2B), // 0 black
    Rgb::new(0xE0, 0x6C, 0x75), // 1 red
    Rgb::new(0x8E, 0xCC, 0x8F), // 2 green
    Rgb::new(0xE5, 0xC0, 0x7B), // 3 yellow
    Rgb::new(0x7B, 0xA6, 0xF0), // 4 blue
    Rgb::new(0xC6, 0x8E, 0xE6), // 5 magenta
    Rgb::new(0x6C, 0xC4, 0xCC), // 6 cyan
    Rgb::new(0xD2, 0xD0, 0xDF), // 7 white
    Rgb::new(0x5A, 0x58, 0x72), // 8 bright black
    Rgb::new(0xF0, 0x84, 0x8D), // 9 bright red
    Rgb::new(0xA8, 0xE0, 0xA9), // 10 bright green
    Rgb::new(0xF2, 0xD4, 0x94), // 11 bright yellow
    Rgb::new(0x98, 0xBE, 0xFA), // 12 bright blue
    Rgb::new(0xDA, 0xA8, 0xF5), // 13 bright magenta
    Rgb::new(0x8A, 0xDB, 0xE3), // 14 bright cyan
    Rgb::new(0xF5, 0xF4, 0xFA), // 15 bright white
];

// Keep standard ANSI hues distinguishable; only the neutral/red identity
// follows the wallpaper rather than making syntax monochromatic.
const DRAGON_ANSI16: [Rgb; 16] = [
    Rgb::new(0x09, 0x07, 0x08),
    Rgb::new(0xEC, 0x73, 0x7D),
    Rgb::new(0x8B, 0xD9, 0xAE),
    Rgb::new(0xEA, 0xB8, 0x73),
    Rgb::new(0x8B, 0xB5, 0xF1),
    Rgb::new(0xC6, 0x8E, 0xE6),
    Rgb::new(0x6C, 0xC4, 0xCC),
    Rgb::new(0xD8, 0xCA, 0xCB),
    Rgb::new(0x9A, 0x84, 0x87),
    Rgb::new(0xFF, 0x9F, 0x9F),
    Rgb::new(0xB2, 0xEE, 0xC6),
    Rgb::new(0xF2, 0xD4, 0x94),
    Rgb::new(0xB1, 0xCC, 0xF8),
    Rgb::new(0xDA, 0xA8, 0xF5),
    Rgb::new(0x8A, 0xDB, 0xE3),
    Rgb::new(0xF5, 0xE9, 0xE9),
];

const EMBER_ANSI16: [Rgb; 16] = [
    Rgb::new(0x26, 0x21, 0x1E),
    Rgb::new(0xE6, 0x68, 0x5A),
    Rgb::new(0x9B, 0xC8, 0x7A),
    Rgb::new(0xF0, 0xB8, 0x5E),
    Rgb::new(0x7A, 0xA6, 0xD8),
    Rgb::new(0xD4, 0x8A, 0xB8),
    Rgb::new(0x70, 0xBD, 0xB2),
    Rgb::new(0xDF, 0xD6, 0xCA),
    Rgb::new(0x6A, 0x5E, 0x56),
    Rgb::new(0xF5, 0x82, 0x74),
    Rgb::new(0xB4, 0xDE, 0x94),
    Rgb::new(0xFA, 0xCC, 0x7A),
    Rgb::new(0x96, 0xBE, 0xEA),
    Rgb::new(0xE6, 0xA4, 0xCE),
    Rgb::new(0x8C, 0xD6, 0xCC),
    Rgb::new(0xFA, 0xF5, 0xEE),
];

const LIGHT_ANSI16: [Rgb; 16] = [
    Rgb::new(0x2C, 0x2E, 0x3A),
    Rgb::new(0xB8, 0x32, 0x3E),
    Rgb::new(0x2C, 0x7A, 0x45),
    Rgb::new(0x9A, 0x67, 0x0A),
    Rgb::new(0x29, 0x5C, 0xB8),
    Rgb::new(0x7D, 0x3A, 0xA8),
    Rgb::new(0x1D, 0x7A, 0x85),
    Rgb::new(0xCE, 0xCC, 0xD8),
    Rgb::new(0x68, 0x6A, 0x7C),
    Rgb::new(0xD4, 0x42, 0x4E),
    Rgb::new(0x38, 0x94, 0x56),
    Rgb::new(0xB8, 0x7E, 0x14),
    Rgb::new(0x3C, 0x74, 0xD4),
    Rgb::new(0x96, 0x4E, 0xC4),
    Rgb::new(0x28, 0x94, 0xA0),
    Rgb::new(0xFF, 0xFF, 0xFF),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragon_matches_the_default_desktop_identity_without_collapsing_ansi_hues() {
        let p = TerminalPalette::from_theme(Theme::Dragon);
        assert_eq!(p.background, Rgb::new(0x09, 0x07, 0x08));
        assert_eq!(p.cursor, Rgb::new(0xEC, 0x73, 0x7D));
        assert_eq!(p.selection_bg, Rgb::new(0x3E, 0x13, 0x1B));
        assert_ne!(p.ansi256[1], p.ansi256[2]);
        assert_ne!(p.background, TerminalPalette::default().background);
    }
}
