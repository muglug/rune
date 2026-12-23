//! Decoration geometry, pill-chip placement helpers, and underline/culling utilities.

use std::ops::{Deref, DerefMut, Range};

use rune_core::color::Color;
use rune_motion::{AnimPlayback, AnimRate};

use super::engine::BrokenParagraph;
use super::icon::Icon;
use super::measurer::CustomTextLayout;
use super::span::PillChip;
use super::styles::SpanBoxRun;
use crate::{LinkPaint, UnderlineGeom};
use super::views::{GlyphRunView, LineView};

#[path = "../layout/decorations/gaps.rs"]
mod gaps;
#[doc(hidden)]
pub use gaps::{InkGaps, settle_link_underlines, split_ink_gaps};

pub use rune_text_types::span::SPAN_RADIUS;

#[derive(Clone, Copy, Debug)]
pub struct Deco {
    pub rect: [f32; 4],
    pub color: Color,
    pub radius: f32,
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecoPattern {
    pub mode: f32,
    pub thickness: f32,
    pub period: f32,
    pub aux: f32,
    pub phase: f32,
}

impl DecoPattern {
    pub const DOTTED: f32 = 1.0;
    pub const DASHED: f32 = 2.0;
    pub const WAVY: f32 = 3.0;
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintedDecoKind {
    SpanBackground,
    Highlight,
    Line,
    Underline,
}

#[doc(hidden)]
#[derive(Clone)]
pub struct PaintedDeco {
    pub deco: Deco,
    pub ring: Option<(Color, f32)>,
    pub ring_sides: Option<[f32; 4]>,
    pub corners: Option<[f32; 4]>,
    pub pattern: Option<DecoPattern>,
    pub byte: u32,
    pub start_byte: u32,
    pub end_byte: u32,
    pub line_index: u32,
    pub kind: PaintedDecoKind,
    pub ink_gaps: Option<InkGaps>,
    pub own_place: bool,
}

impl PaintedDeco {
    pub fn with_corners(deco: Deco, ring: Option<(Color, f32)>, corners: [f32; 4], byte: u32) -> Self {
        Self {
            deco,
            ring,
            ring_sides: None,
            corners: Some(corners),
            pattern: None,
            byte,
            start_byte: 0,
            end_byte: byte,
            line_index: 0,
            kind: PaintedDecoKind::SpanBackground,
            ink_gaps: None,
            own_place: false,
        }
    }
    pub fn with_pattern(deco: Deco, pattern: DecoPattern, byte: u32) -> Self {
        Self {
            deco,
            ring: None,
            ring_sides: None,
            corners: None,
            pattern: Some(pattern),
            byte,
            start_byte: 0,
            end_byte: byte,
            line_index: 0,
            kind: PaintedDecoKind::Line,
            ink_gaps: None,
            own_place: false,
        }
    }
    pub fn with_text_range(mut self, start_byte: u32, end_byte: u32) -> Self {
        self.start_byte = start_byte;
        self.end_byte = end_byte;
        self
    }
    pub fn with_ring_sides(mut self, sides: [f32; 4]) -> Self { self.ring_sides = Some(sides); self }
    pub fn with_line(mut self, line_index: u32) -> Self { self.line_index = line_index; self }
    pub fn as_line(mut self) -> Self { self.kind = PaintedDecoKind::Line; self }
    pub fn as_highlight(mut self) -> Self { self.kind = PaintedDecoKind::Highlight; self }
    pub fn as_underline(mut self) -> Self { self.kind = PaintedDecoKind::Underline; self }
    pub fn is_line(&self) -> bool { matches!(self.kind, PaintedDecoKind::Line | PaintedDecoKind::Underline) }
    pub fn is_underline(&self) -> bool { self.kind == PaintedDecoKind::Underline }
    pub(crate) fn nothing() -> Self {
        Self::with_corners(Deco { rect: [0.0; 4], color: Color::TRANSPARENT, radius: 0.0 }, None, [0.0; 4], 0).as_underline()
    }
    pub fn is_span_bg(&self) -> bool { self.kind == PaintedDecoKind::SpanBackground }
}

impl Deref for PaintedDeco {
    type Target = Deco;
    fn deref(&self) -> &Deco { &self.deco }
}

impl DerefMut for PaintedDeco {
    fn deref_mut(&mut self) -> &mut Deco { &mut self.deco }
}

#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct PillIcon {
    pub icon: &'static Icon,
    pub px: u32,
    pub at: [f32; 2],
    pub fg: Option<Color>,
    pub rate: Option<AnimRate>,
    pub playback: Option<AnimPlayback>,
    pub start: u32,
}

#[doc(hidden)]
pub fn wrapped_edge_pads(
    _line: &LineView<'_>,
    _range_start: usize,
    _range_end: usize,
    _default_rtl: bool,
    pad: f32,
) -> (f32, f32) {
    (pad, pad)
}

#[doc(hidden)]
pub fn snap_range_to_clusters(_layout: &BrokenParagraph, a: usize, b: usize) -> (usize, usize) {
    (a, b)
}

#[doc(hidden)]
pub fn snap_custom_range(_custom: &CustomTextLayout, a: usize, b: usize) -> (usize, usize) {
    (a, b)
}

#[doc(hidden)]
pub fn line_fragment_byte_range(
    _layout: &BrokenParagraph,
    _line: &LineView<'_>,
    a: usize,
    b: usize,
    _bx0: f32,
    _bx1: f32,
) -> Option<Range<usize>> {
    Some(a..b)
}

#[doc(hidden)]
pub fn custom_fragment_byte_range(
    _custom: &CustomTextLayout,
    _line_idx: usize,
    a: usize,
    b: usize,
    _bx0: f32,
    _bx1: f32,
) -> Range<usize> {
    a..b
}

#[doc(hidden)]
pub fn span_box_decorations(
    _layout: &BrokenParagraph,
    _span_boxes: &[SpanBoxRun],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _out: &mut Vec<PaintedDeco>,
) {}

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn span_box_decorations_in_lines(
    _layout: &BrokenParagraph,
    _lines: Range<usize>,
    _span_boxes: &[SpanBoxRun],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _out: &mut Vec<PaintedDeco>,
) {}

#[doc(hidden)]
pub fn bare_icons(
    _layout: &BrokenParagraph,
    _pills: &[PillChip],
    _scale: f32,
    _origin: [f32; 2],
    _out: &mut Vec<(usize, [f32; 2], [f32; 2])>,
) {}

#[doc(hidden)]
pub fn bare_icons_in_lines(
    _layout: &BrokenParagraph,
    _lines: Range<usize>,
    _pills: &[PillChip],
    _scale: f32,
    _origin: [f32; 2],
    _out: &mut Vec<(usize, [f32; 2], [f32; 2])>,
) {}

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn pill_chips(
    _layout: &BrokenParagraph,
    _pills: &[PillChip],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _bg: Color,
    _out: &mut Vec<PaintedDeco>,
    _icons: &mut Vec<(&'static Icon, u32, [f32; 2], Option<Color>)>,
) {}

#[allow(clippy::too_many_arguments)]
pub fn pill_chips_with_images(
    _layout: &BrokenParagraph,
    _pills: &[PillChip],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _bg: Color,
    _out: &mut Vec<PaintedDeco>,
    _icons: &mut Vec<PillIcon>,
    _images: &mut Vec<(rune_image::pixels::Pixels, f32, [f32; 2])>,
) {}

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn pill_chips_with_images_in_lines(
    _layout: &BrokenParagraph,
    _lines: Range<usize>,
    _pills: &[PillChip],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _bg: Color,
    _out: &mut Vec<PaintedDeco>,
    _icons: &mut Vec<PillIcon>,
    _images: &mut Vec<(rune_image::pixels::Pixels, f32, [f32; 2], u32)>,
) {}

#[doc(hidden)]
pub fn pill_chip_boxes(
    _layout: &BrokenParagraph,
    _lines: Range<usize>,
    _pills: &[PillChip],
    _size: f32,
    _scale: f32,
    _origin: [f32; 2],
    _out: &mut Vec<(usize, [f32; 4])>,
) {}

#[doc(hidden)]
pub fn line_end(line: &LineView<'_>) -> f32 {
    line.offset() + line.advance()
}

/// What an underline sets for itself, in points; the text's size decides the rest.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UnderlineStyle {
    pub offset: Option<f32>,
    pub thickness: Option<f32>,
}

impl From<&LinkPaint> for UnderlineStyle {
    fn from(p: &LinkPaint) -> Self {
        Self { offset: p.underline_offset, thickness: p.underline_thickness }
    }
}

/// The size and baseline underlines on one visual line are placed by.
#[doc(hidden)]
pub struct UnderlineLine {
    end: f32,
    font_px: f32,
    baseline: f32,
}

impl UnderlineLine {
    pub fn new(line: &LineView<'_>) -> Self {
        Self { end: line_end(line), font_px: line.em_px(), baseline: line.baseline() }
    }
    pub fn end(&self) -> f32 { self.end }
}

/// The underline of one stretch of text on one visual line. System text has no outlines here to
/// break around, so it never has gaps.
#[doc(hidden)]
pub struct LineUnderline {
    baseline: f32,
    geom: UnderlineGeom,
}

impl LineUnderline {
    pub fn new(
        _layout: &BrokenParagraph, _line: &LineView<'_>, _li: usize, sizes: &UnderlineLine, _bytes: (u32, u32), scale: f32, style: UnderlineStyle,
    ) -> Self {
        Self { baseline: sizes.baseline, geom: UnderlineGeom::new(sizes.font_px, scale, style.offset, style.thickness) }
    }
    pub fn top(&self, origin_y: f32) -> f32 { self.geom.top(origin_y + self.baseline) }
    pub fn thickness(&self) -> f32 { self.geom.thickness }
    pub fn ink_gaps(&self, _origin_x: f32) -> Option<InkGaps> { None }
}

#[doc(hidden)]
pub fn underline_edges_with_end(end: f32, origin_x: f32, a: f32, b: f32) -> (f32, f32) {
    let lo = a.min(end);
    let hi = b.min(end).max(lo);
    (origin_x + lo, origin_x + hi)
}

#[doc(hidden)]
pub fn underline_edges(line: &LineView<'_>, origin_x: f32, a: f32, b: f32) -> (f32, f32) {
    underline_edges_with_end(line_end(line), origin_x, a, b)
}

#[doc(hidden)]
pub fn mono_center_shift_px(_brush: u32, _font_size_px: f32) -> f32 { 0.0 }

#[doc(hidden)]
pub fn ltr_units(text: &str) -> Vec<Range<usize>> {
    if text.is_empty() { Vec::new() } else { vec![0..text.len()] }
}

#[doc(hidden)]
pub fn band_glyphs_exceed(_layout: &BrokenParagraph, _lines: Range<usize>, _limit: usize) -> bool {
    false
}

#[doc(hidden)]
pub fn certified_run_x_limits(
    _glyph_run: &GlyphRunView<'_>,
    _k: f32,
    _extra_pad: f32,
    _x_band: &Range<f32>,
) -> Option<(f32, f32)> {
    None
}
