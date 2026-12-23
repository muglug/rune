//! Underlines on whole device pixels: their edges, and the one place each stretch of text gets its
//! underline's height, thickness and gaps from.

use std::rc::Rc;

use rune_core::SmallVec;

use crate::layout::decorations::{InkGaps, ink};
use crate::{BrokenParagraph, LinkPaint, LineView, PositionedItem, TextDecoration, UnderlineGeom, is_hidden_size};

#[cfg(test)]
thread_local! {
    static LINE_END_ITEM_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn take_line_end_item_visits() -> usize {
    LINE_END_ITEM_VISITS.with(|c| c.replace(0))
}

/// Rightmost glyph-run edge on `line` in layout device px.
#[doc(hidden)]
pub fn line_end(line: &LineView<'_>) -> f32 {
    let end = line.items().fold(f32::NEG_INFINITY, |e, item| match item {
        PositionedItem::GlyphRun(gr) => {
            #[cfg(test)]
            LINE_END_ITEM_VISITS.with(|c| c.set(c.get() + 1));
            e.max(gr.offset() + gr.advance())
        }
        PositionedItem::InlineBox(_) => e,
    });
    if end.is_finite() { end } else { 0.0 }
}

/// [`underline_edges`] given a precomputed [`line_end`] for `line`.
#[doc(hidden)]
pub fn underline_edges_with_end(end: f32, origin_x: f32, a: f32, b: f32) -> (f32, f32) {
    let r = if b >= end - 0.01 { b } else { b.round() };
    ((origin_x + a.round()).round(), (origin_x + r).round())
}

/// An underline's left and right edges (device px) under layout x `a..b` of `line`, its text
/// starting at `origin_x`. Both are on whole pixels, so runs that touch share an edge, and one
/// that ends its line runs on to where it ends, rounded as the next text box's start rounds (a
/// text box is as wide as its text to a 64th of a pixel and starts at its exact place): a link
/// split into a text element a word meets the next word's line with no gap or overlap at the space.
#[doc(hidden)]
pub fn underline_edges(line: &LineView<'_>, origin_x: f32, a: f32, b: f32) -> (f32, f32) {
    underline_edges_with_end(line_end(line), origin_x, a, b)
}

/// What an underline sets for itself, in points; the text's size decides the rest.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default)]
pub struct UnderlineStyle {
    pub offset: Option<f32>,
    pub thickness: Option<f32>,
    /// Drawn straight through glyph ink rather than broken around it.
    pub through_ink: bool,
}

impl From<&LinkPaint> for UnderlineStyle {
    fn from(p: &LinkPaint) -> Self {
        Self { offset: p.underline_offset, thickness: p.underline_thickness, through_ink: p.underline_through_ink }
    }
}

impl From<&TextDecoration> for UnderlineStyle {
    fn from(d: &TextDecoration) -> Self {
        Self { offset: d.decoration_offset(), thickness: d.decoration_thickness(), through_ink: !d.decoration_skip_ink() }
    }
}

#[derive(Clone, Copy, Default)]
struct SizedRun {
    start: u32,
    end: u32,
    font_px: f32,
    baseline: f32,
}

/// The sizes and baselines along one visual line, for placing the underlines on it. A line in one
/// size on one baseline keeps a single entry.
#[doc(hidden)]
pub struct UnderlineLine {
    end: f32,
    baseline: f32,
    runs: SmallVec<SizedRun, 4>,
}

impl UnderlineLine {
    pub fn new(line: &LineView<'_>) -> Self {
        let mut runs: SmallVec<SizedRun, 4> = SmallVec::new();
        let (mut end, mut uniform) = (f32::NEG_INFINITY, true);
        for item in line.items() {
            let PositionedItem::GlyphRun(gr) = item else { continue };
            #[cfg(test)]
            LINE_END_ITEM_VISITS.with(|c| c.set(c.get() + 1));
            end = end.max(gr.offset() + gr.advance());
            if is_hidden_size(gr.font_size()) {
                continue;
            }
            let r = gr.text_range();
            let run = SizedRun { start: r.start as u32, end: r.end as u32, font_px: gr.font_size(), baseline: gr.baseline() };
            uniform &= runs.as_slice().first().is_none_or(|f| f.font_px == run.font_px && f.baseline == run.baseline);
            runs.push(run);
        }
        if uniform {
            runs.truncate(1);
        }
        Self { end: if end.is_finite() { end } else { 0.0 }, baseline: line.metrics().baseline, runs }
    }

    /// The line's [`line_end`].
    pub fn end(&self) -> f32 {
        self.end
    }

    /// The font size (device px) and baseline that most of the bytes `a..b` on this line have, the
    /// first of them on a tie, so a line under mixed sizes keeps one height.
    fn dominant(&self, a: u32, b: u32) -> (f32, f32) {
        let runs = self.runs.as_slice();
        if let [only] = runs {
            return (only.font_px, only.baseline);
        }
        let mut tally: SmallVec<(f32, f32, u32), 4> = SmallVec::new();
        for r in runs {
            let bytes = r.end.min(b).saturating_sub(r.start.max(a));
            if bytes == 0 {
                continue;
            }
            match tally.as_mut_slice().iter_mut().find(|t| t.0 == r.font_px && t.1 == r.baseline) {
                Some(t) => t.2 += bytes,
                None => tally.push((r.font_px, r.baseline, bytes)),
            }
        }
        let best = tally.as_slice().iter().fold(None, |best: Option<&(f32, f32, u32)>, t| if best.is_none_or(|b| t.2 > b.2) { Some(t) } else { best });
        best.map_or((runs.first().map_or(0.0, |r| r.font_px), self.baseline), |t| (t.0, t.1))
    }
}

/// The underline of one stretch of text on one visual line. Span, link and
/// [`TextDecoration`](crate::TextDecoration) underlines all come from here, so the same bytes get
/// the same rows and the same gaps.
#[doc(hidden)]
pub struct LineUnderline {
    baseline: f32,
    geom: UnderlineGeom,
    gaps: Option<Rc<[[f32; 2]]>>,
}

impl LineUnderline {
    /// The single solid underline of `bytes` on visual line `li`.
    pub fn new(
        layout: &BrokenParagraph, line: &LineView<'_>, li: usize, sizes: &UnderlineLine, bytes: (u32, u32), scale: f32, style: UnderlineStyle,
    ) -> Self {
        let this = Self::unbroken(sizes, bytes, scale, style);
        if style.through_ink { this } else { this.broken(layout, line, li, bytes) }
    }

    /// This underline moved to the same place under text on `baseline`.
    pub(crate) fn on_baseline(mut self, baseline: f32) -> Self {
        self.baseline = baseline;
        self
    }

    /// This underline broken around the ink of `bytes`.
    pub(crate) fn broken(mut self, layout: &BrokenParagraph, line: &LineView<'_>, li: usize, bytes: (u32, u32)) -> Self {
        let band = [self.geom.gap, self.geom.gap + self.geom.thickness];
        self.gaps = ink::line_gaps(layout, line, li, on_line(line, bytes), self.baseline, band, ink::clearance(self.geom.thickness));
        self
    }

    /// The underline's place without its gaps, for one whose strokes reach past one thickness.
    pub(crate) fn unbroken(sizes: &UnderlineLine, bytes: (u32, u32), scale: f32, style: UnderlineStyle) -> Self {
        let (font_px, baseline) = sizes.dominant(bytes.0, bytes.1);
        Self { baseline, geom: UnderlineGeom::new(font_px, scale, style.offset, style.thickness), gaps: None }
    }

    /// The top edge of the line in device px for a layout placed at `origin_y`.
    pub fn top(&self, origin_y: f32) -> f32 {
        self.geom.top(origin_y + self.baseline)
    }

    pub(crate) fn baseline(&self) -> f32 {
        self.baseline
    }

    pub(crate) fn geom(&self) -> UnderlineGeom {
        self.geom
    }

    pub fn thickness(&self) -> f32 {
        self.geom.thickness
    }

    /// Where the line breaks for text that starts at `origin_x`.
    pub fn ink_gaps(&self, origin_x: f32) -> Option<InkGaps> {
        self.gaps.clone().map(|gaps| InkGaps { origin_x, gaps })
    }
}

/// The part of `bytes` on `line`, so a range that wraps shares its cached gaps with one that does
/// not reach past the line.
pub(crate) fn on_line(line: &LineView<'_>, bytes: (u32, u32)) -> [u32; 2] {
    let r = line.text_range();
    [bytes.0.max(r.start as u32), bytes.1.min(r.end as u32)]
}

#[cfg(test)]
#[path = "underline_tests.rs"]
pub(crate) mod tests;
