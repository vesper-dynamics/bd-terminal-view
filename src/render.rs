//! GPU-backed GPUI canvas renderer for [`ghostty_vt_ffi::RenderSnapshot`].
//!
//! Renders terminal state in batched passes without per-cell widget trees:
//! 1. Viewport background quad
//! 2. Batched non-default cell background runs
//! 3. Search highlight and selection overlay quads
//! 4. Retained per-row `ShapedLine` text runs (re-shaped only when a row's
//!    dirty generation or font metrics change)
//! 5. Cursor quad (block / bar / underline / hollow when unfocused)
//! 6. Subtle scrollback indicator bar and visual-bell border flash

use std::hash::{Hash, Hasher};

use bd_gui::ui::{
    App, BorderStyle, Bounds, Corners, Edges, Font, FontStyle, FontWeight, Hsla, PaintQuad, Pixels,
    Point, Rgba, ShapedLine, SharedString, Size, StrikethroughStyle, TextAlign, TextRun,
    UnderlineStyle, Window, fill, outline, point, px, size,
};
use ghostty_vt_ffi::{CursorShape, RenderSnapshot, Rgb, ScrollbarInfo, ViewportHighlight};

use crate::palette::TerminalPalette;
use crate::session::TerminalSize;

/// Measured monospace cell geometry in logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// Width of one narrow terminal cell in logical pixels.
    pub cell_width: f32,
    /// Height of one terminal row in logical pixels.
    pub cell_height: f32,
    /// Font size in logical pixels.
    pub font_size: f32,
}

impl Default for CellMetrics {
    fn default() -> Self {
        Self {
            cell_width: 8.2,
            cell_height: 17.0,
            font_size: 13.5,
        }
    }
}

impl CellMetrics {
    /// A grid of these cells, rounded to whole pixels.
    pub fn terminal_size(&self, cols: u16, rows: u16) -> TerminalSize {
        TerminalSize {
            cols,
            rows,
            cell_width: self.cell_width.round() as u32,
            cell_height: self.cell_height.round() as u32,
        }
    }
}

/// Measure exact monospace cell width and line height through GPUI's `TextSystem`.
pub fn measure_cell_metrics(
    font_family: &str,
    font_size: f32,
    line_height_ratio: f32,
    window: &Window,
) -> CellMetrics {
    let font_size = font_size.clamp(8.0, 48.0);
    let font = Font {
        family: SharedString::from(font_family.to_string()),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
        ..Default::default()
    };
    let run = TextRun {
        len: 1,
        font,
        color: Hsla::white(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped =
        window
            .text_system()
            .shape_line(SharedString::from("M"), px(font_size), &[run], None);
    let width_px: f32 = shaped.width.into();
    let cell_width = if width_px.is_finite() && width_px > 2.0 {
        width_px
    } else {
        (font_size * 0.6).max(4.0)
    };
    let cell_height = (font_size * line_height_ratio.clamp(1.0, 2.0))
        .round()
        .max(8.0);
    CellMetrics {
        cell_width,
        cell_height,
        font_size,
    }
}

#[derive(Clone)]
struct CachedRow {
    generation: u64,
    spans: Vec<(f32, ShapedLine)>,
}

/// Retained per-row shaped line cache so unchanged rows avoid re-shaping.
#[derive(Default)]
pub struct RowShapeCache {
    font_key: u64,
    rows: Vec<CachedRow>,
}

impl RowShapeCache {
    /// Drop all cached rows (for example after a font or palette change).
    pub fn clear(&mut self) {
        self.rows.clear();
    }

    fn sync_font_key(&mut self, font_family: &str, metrics: CellMetrics) {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        font_family.hash(&mut hasher);
        metrics.font_size.to_bits().hash(&mut hasher);
        metrics.cell_width.to_bits().hash(&mut hasher);
        let key = hasher.finish();
        if self.font_key != key {
            self.font_key = key;
            self.rows.clear();
        }
    }
}

/// Per-frame parameters supplied to [`paint_terminal`].
pub struct PaintParams<'a> {
    /// Retained VT render snapshot.
    pub snapshot: &'a RenderSnapshot,
    /// Active palette.
    pub palette: &'a TerminalPalette,
    /// Font family name.
    pub font_family: &'a str,
    /// Measured cell metrics.
    pub metrics: CellMetrics,
    /// Inner padding in logical pixels.
    pub padding_px: f32,
    /// Background opacity (`0.5..=1.0`).
    pub background_opacity: f32,
    /// Whether this terminal pane currently has keyboard focus.
    pub focused: bool,
    /// Whether the blinking cursor is currently in its visible phase.
    pub cursor_blink_on: bool,
    /// Viewport search match highlights.
    pub search_highlights: &'a [ViewportHighlight],
    /// Current scrollbar state.
    pub scrollbar: ScrollbarInfo,
    /// Optional hovered link span `(row, start_col, end_col)`.
    pub hovered_link: Option<(u16, u16, u16)>,
    /// Visual bell flash alpha (`0.0` when inactive).
    pub bell_flash_alpha: f32,
}

fn rgb_to_hsla(c: Rgb, alpha: f32) -> Hsla {
    Rgba {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: alpha,
    }
    .into()
}

/// Paint the entire terminal surface onto the GPUI canvas.
pub fn paint_terminal(
    bounds: Bounds<Pixels>,
    params: &PaintParams<'_>,
    cache: &mut RowShapeCache,
    window: &mut Window,
    cx: &mut App,
) {
    let snap = params.snapshot;
    let cw = params.metrics.cell_width;
    let ch = params.metrics.cell_height;
    let origin_x: f32 = bounds.origin.x.into();
    let origin_y: f32 = bounds.origin.y.into();
    let pad = params.padding_px;

    // 1. Background fill.
    let bg_color = rgb_to_hsla(snap.default_bg, params.background_opacity.clamp(0.5, 1.0));
    window.paint_quad(fill(bounds, bg_color));

    // 2. Batched non-default cell background runs.
    for (row_idx, row) in snap.lines.iter().enumerate() {
        let y = origin_y + pad + (row_idx as f32) * ch;
        for run in &row.bg_runs {
            let x = origin_x + pad + f32::from(run.start_col) * cw;
            let w = f32::from(run.cols) * cw;
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y)), size(px(w), px(ch))),
                rgb_to_hsla(run.color, 1.0),
            ));
        }
    }

    // 3. Search match highlights.
    for hl in params.search_highlights {
        if usize::from(hl.row) >= snap.lines.len() {
            continue;
        }
        let x = origin_x + pad + f32::from(hl.start_col) * cw;
        let y = origin_y + pad + f32::from(hl.row) * ch;
        let cols = hl.end_col.saturating_sub(hl.start_col).saturating_add(1);
        let color = if hl.is_selected {
            rgb_to_hsla(params.palette.search_active_bg, 0.55)
        } else {
            rgb_to_hsla(params.palette.search_bg, 0.42)
        };
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y)), size(px(f32::from(cols) * cw), px(ch))),
            color,
        ));
    }

    // 4. Selection overlays.
    let sel_color = rgb_to_hsla(params.palette.selection_bg, 0.55);
    for (row_idx, row) in snap.lines.iter().enumerate() {
        if let Some((start_x, end_x)) = row.selection {
            let x = origin_x + pad + f32::from(start_x) * cw;
            let y = origin_y + pad + (row_idx as f32) * ch;
            let cols = end_x.saturating_sub(start_x).saturating_add(1);
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y)), size(px(f32::from(cols) * cw), px(ch))),
                sel_color,
            ));
        }
    }

    // 5. Retained per-row shaped text spans.
    cache.sync_font_key(params.font_family, params.metrics);
    if cache.rows.len() != snap.lines.len() {
        cache.rows.resize(
            snap.lines.len(),
            CachedRow {
                generation: 0,
                spans: Vec::new(),
            },
        );
    }

    let family = SharedString::from(params.font_family.to_string());
    let font_size = px(params.metrics.font_size);
    let line_height = px(ch);

    for (row_idx, row) in snap.lines.iter().enumerate() {
        let cached = &mut cache.rows[row_idx];
        if cached.generation != row.generation {
            cached.generation = row.generation;
            cached.spans.clear();
            for span in &row.text_spans {
                if span.flags.invisible || span.text.is_empty() {
                    continue;
                }
                let alpha = if span.flags.faint { 0.62 } else { 1.0 };
                let fg = rgb_to_hsla(span.fg, alpha);
                let font = Font {
                    family: family.clone(),
                    weight: if span.flags.bold {
                        FontWeight::BOLD
                    } else {
                        FontWeight::NORMAL
                    },
                    style: if span.flags.italic {
                        FontStyle::Italic
                    } else {
                        FontStyle::Normal
                    },
                    ..Default::default()
                };
                let underline = if span.flags.underline != 0 {
                    Some(UnderlineStyle {
                        thickness: px(1.0),
                        color: Some(fg),
                        wavy: span.flags.underline == 3,
                    })
                } else {
                    None
                };
                let strikethrough = if span.flags.strikethrough {
                    Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(fg),
                    })
                } else {
                    None
                };
                let run = TextRun {
                    len: span.text.len(),
                    font,
                    color: fg,
                    background_color: None,
                    underline,
                    strikethrough,
                };
                let shaped = window.text_system().shape_line(
                    SharedString::from(span.text.clone()),
                    font_size,
                    &[run],
                    None,
                );
                cached.spans.push((f32::from(span.start_col) * cw, shaped));
            }
        }

        let y = origin_y + pad + (row_idx as f32) * ch;
        for (x_off, shaped) in &cached.spans {
            let pos: Point<Pixels> = point(px(origin_x + pad + *x_off), px(y));
            let _ = shaped.paint(pos, line_height, TextAlign::Left, None, window, cx);
        }
    }

    // 6. Hovered link underline (explicit Ctrl+Click cue).
    if let Some((row, start_col, end_col)) = params.hovered_link
        && usize::from(row) < snap.lines.len()
        && end_col > start_col
    {
        let x = origin_x + pad + f32::from(start_col) * cw;
        let y = origin_y + pad + (f32::from(row) + 1.0) * ch - 2.0;
        let w = f32::from(end_col - start_col) * cw;
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y)), size(px(w), px(1.5))),
            rgb_to_hsla(params.palette.cursor, 0.9),
        ));
    }

    // 7. Cursor.
    let cur = snap.cursor;
    let should_draw_cursor = cur.visible
        && cur.in_viewport
        && (!params.focused || !cur.blinking || params.cursor_blink_on);
    if should_draw_cursor {
        let cx_px = origin_x + pad + f32::from(cur.col) * cw;
        let cy_px = origin_y + pad + f32::from(cur.row) * ch;
        let cursor_rgb = cur.color.unwrap_or(params.palette.cursor);
        let cursor_color = rgb_to_hsla(cursor_rgb, if params.focused { 0.88 } else { 0.55 });
        let effective_shape = if !params.focused {
            CursorShape::BlockHollow
        } else {
            cur.shape
        };

        match effective_shape {
            CursorShape::Block => {
                window.paint_quad(fill(
                    Bounds::new(point(px(cx_px), px(cy_px)), size(px(cw), px(ch))),
                    cursor_color,
                ));
            }
            CursorShape::BlockHollow => {
                let b = Bounds::new(point(px(cx_px), px(cy_px)), size(px(cw), px(ch)));
                window.paint_quad(outline(b, cursor_color, BorderStyle::Solid));
            }
            CursorShape::Bar => {
                window.paint_quad(fill(
                    Bounds::new(point(px(cx_px), px(cy_px)), size(px(2.0), px(ch))),
                    cursor_color,
                ));
            }
            CursorShape::Underline => {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cx_px), px(cy_px + ch - 2.0)),
                        size(px(cw), px(2.0)),
                    ),
                    cursor_color,
                ));
            }
        }
    }

    // 8. Scrollback thumb indicator (only when scrollback exists and not at bottom).
    let sb = params.scrollbar;
    if sb.total > sb.len && sb.len > 0 {
        let track_h: f32 = bounds.size.height.into();
        let track_w: f32 = bounds.size.width.into();
        let usable_h = (track_h - 12.0).max(20.0);
        let thumb_h = ((sb.len as f32 / sb.total as f32) * usable_h).clamp(24.0, usable_h);
        let max_offset = sb.total.saturating_sub(sb.len).max(1);
        let ratio = (sb.offset as f32 / max_offset as f32).clamp(0.0, 1.0);
        let thumb_y = origin_y + 6.0 + ratio * (usable_h - thumb_h);
        let thumb_x = origin_x + track_w - 6.0;
        let thumb_alpha = if sb.offset < max_offset { 0.55 } else { 0.16 };
        window.paint_quad(PaintQuad {
            bounds: Bounds::new(
                point(px(thumb_x), px(thumb_y)),
                Size::new(px(4.0), px(thumb_h)),
            ),
            corner_radii: Corners::all(px(2.0)),
            background: rgb_to_hsla(params.palette.foreground, thumb_alpha).into(),
            border_widths: Edges::default(),
            border_color: Hsla::transparent_black(),
            border_style: BorderStyle::Solid,
        });
    }

    // 9. Subtle visual bell flash border.
    if params.bell_flash_alpha > 0.01 {
        let bell_color = rgb_to_hsla(params.palette.cursor, params.bell_flash_alpha * 0.65);
        window.paint_quad(outline(bounds, bell_color, BorderStyle::Solid));
    }
}
