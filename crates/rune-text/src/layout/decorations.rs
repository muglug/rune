//! Rects drawn under or over text: span backgrounds, underlines, strikethroughs, highlights
//! and link rings.

use crate::*;
use rune_core::HashMap as FxHashMap;

pub use rune_text_types::span::SPAN_RADIUS;

/// A rect drawn under or over text: span backgrounds and underlines (device px).
#[derive(Clone, Copy, Debug)]
pub struct Deco {
    pub rect: [f32; 4],
    pub color: Color,
    pub radius: f32,
}

mod gaps;
mod highlight;
pub(crate) mod ink;
mod range;
mod span_index;
mod styled;

use super::underline::{LineUnderline, UnderlineLine, UnderlineStyle, on_line};
#[cfg(test)]
use span_index::deco_id_at;
use span_index::{DecoIndex, emit_split_run_decos};

#[doc(hidden)]
pub use gaps::{InkGaps, settle_link_underlines, split_ink_gaps};
#[doc(hidden)]
pub use highlight::wrapped_edge_pads;
#[doc(hidden)]
pub use range::{
    custom_fragment_byte_range, line_fragment_byte_range, snap_custom_range,
    snap_range_to_clusters,
};

/// Analytic pattern encoded onto `KIND_DASHED` (`uv.w > 0.5`) for 1-quad styled text decorations.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecoPattern {
    /// Shader mode: [`Self::DOTTED`], [`Self::DASHED`], or [`Self::WAVY`].
    pub mode: f32,
    /// Stroke thickness in device px (`params.x`).
    pub thickness: f32,
    /// Repeating horizontal period in device px (`uv.x`).
    pub period: f32,
    /// Mode parameter in device px (`uv.y`): `0.0` dotted, dash length dashed, amplitude wavy.
    pub aux: f32,
    /// Horizontal phase offset in device px (`uv.z`).
    pub phase: f32,
}

impl DecoPattern {
    pub const DOTTED: f32 = 1.0;
    pub const DASHED: f32 = 2.0;
    pub const WAVY: f32 = 3.0;
}

/// Semantic kind of a [`PaintedDeco`] entry, keeping span backgrounds, highlights, and
/// line-stroke decorations distinct regardless of corner radius.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintedDecoKind {
    SpanBackground,
    Highlight,
    /// A strikethrough or overline.
    Line,
    /// One stroke of an underline.
    Underline,
}

/// Internal paint metadata: keep the public `Deco` literal unchanged.
#[doc(hidden)]
#[derive(Clone)]
pub struct PaintedDeco {
    pub deco: Deco,
    pub ring: Option<(Color, f32)>,
    /// Optional per-side ring widths `[top, right, bottom, left]` in device px. When `Some`,
    /// overrides the uniform `ring` width (`ring`'s width carries the widest side).
    pub ring_sides: Option<[f32; 4]>,
    /// Optional per-corner radii `[tl, tr, br, bl]` in device px (takes precedence over `deco.radius`).
    pub corners: Option<[f32; 4]>,
    /// Optional analytic 1-quad line pattern (dotted/dashed/wavy) in device px.
    pub pattern: Option<DecoPattern>,
    /// Reveal-fade byte offset (trailing byte of the owning decoration/highlight).
    pub byte: u32,
    /// Inclusive start UTF-8 byte offset within the owning layout/piece for this visual fragment.
    pub start_byte: u32,
    /// Exclusive end UTF-8 byte offset within the owning layout/piece for this visual fragment.
    pub end_byte: u32,
    /// 0-based visual line index within the owning layout/piece (adjusted by paragraph offset for
    /// multi-paragraph flows).
    pub line_index: u32,
    /// Semantic kind distinguishing span backgrounds, highlights, and line strokes.
    pub kind: PaintedDecoKind,
    /// Where the line breaks around glyph ink, until [`split_ink_gaps`] cuts it there.
    pub ink_gaps: Option<InkGaps>,
    /// A link effect's underline with an offset or thickness of its own.
    pub own_place: bool,
}

impl PaintedDeco {
    #[doc(hidden)]
    pub fn with_corners(deco: Deco, ring: Option<(Color, f32)>, corners: [f32; 4], byte: u32) -> Self {
        Self { deco, ring, ring_sides: None, corners: Some(corners), pattern: None, byte, start_byte: byte, end_byte: byte, line_index: 0, kind: PaintedDecoKind::SpanBackground, ink_gaps: None, own_place: false }
    }

    #[doc(hidden)]
    pub fn with_pattern(deco: Deco, pattern: DecoPattern, byte: u32) -> Self {
        Self { deco, ring: None, ring_sides: None, corners: None, pattern: Some(pattern), byte, start_byte: byte, end_byte: byte, line_index: 0, kind: PaintedDecoKind::Line, ink_gaps: None, own_place: false }
    }

    #[doc(hidden)]
    #[inline]
    pub fn with_text_range(mut self, start_byte: u32, end_byte: u32) -> Self {
        self.start_byte = start_byte;
        self.end_byte = end_byte.max(start_byte);
        self
    }

    #[doc(hidden)]
    #[inline]
    pub fn with_ring_sides(mut self, sides: [f32; 4]) -> Self {
        self.ring_sides = Some(sides);
        self
    }

    #[doc(hidden)]
    #[inline]
    pub fn with_line(mut self, line_index: u32) -> Self {
        self.line_index = line_index;
        self
    }

    #[doc(hidden)]
    #[inline]
    pub fn as_line(mut self) -> Self {
        self.kind = PaintedDecoKind::Line;
        self
    }

    #[doc(hidden)]
    #[inline]
    pub fn as_highlight(mut self) -> Self {
        self.kind = PaintedDecoKind::Highlight;
        self
    }

    #[doc(hidden)]
    #[inline]
    pub fn as_underline(mut self) -> Self {
        self.kind = PaintedDecoKind::Underline;
        self
    }

    /// Whether this is a stroke of an underline, strikethrough or overline.
    #[doc(hidden)]
    #[inline]
    pub fn is_line(&self) -> bool {
        matches!(self.kind, PaintedDecoKind::Line | PaintedDecoKind::Underline)
    }

    #[doc(hidden)]
    #[inline]
    pub fn is_underline(&self) -> bool {
        self.kind == PaintedDecoKind::Underline
    }

    /// A stand-in that draws nothing, for a slot about to be filled or dropped.
    pub(crate) fn nothing() -> Self {
        Self::new(Deco { rect: [0.0; 4], color: Color::TRANSPARENT, radius: 0.0 }, None, 0).as_underline()
    }

    #[doc(hidden)]
    #[inline]
    pub fn is_span_bg(&self) -> bool {
        self.kind == PaintedDecoKind::SpanBackground
    }
}

impl std::ops::Deref for PaintedDeco {
    type Target = Deco;
    fn deref(&self) -> &Deco { &self.deco }
}
impl std::ops::DerefMut for PaintedDeco {
    fn deref_mut(&mut self) -> &mut Deco { &mut self.deco }
}

pub(crate) trait Decoration {
    fn new(deco: Deco, ring: Option<(Color, f32)>, byte: u32) -> Self;
    fn new_on_line(deco: Deco, ring: Option<(Color, f32)>, byte: u32, start: u32, end: u32, line_index: u32) -> Self where Self: Sized {
        let mut this = Self::new(deco, ring, byte);
        this.set_text_range(start, end);
        this.set_line(line_index);
        this
    }
    fn set_text_range(&mut self, _start: u32, _end: u32) {}
    fn set_line(&mut self, _line_index: u32) {}
    fn paint(&mut self) -> (&mut Deco, Option<(Color, f32)>);
    fn extend_to(&mut self, _byte: u32) {}
    fn extend_text_range(&mut self, _start: u32, _end: u32) {}
}
impl Decoration for Deco {
    fn new(deco: Deco, _: Option<(Color, f32)>, _: u32) -> Self { deco }
    fn paint(&mut self) -> (&mut Deco, Option<(Color, f32)>) { (self, None) }
}
impl Decoration for PaintedDeco {
    fn new(deco: Deco, ring: Option<(Color, f32)>, byte: u32) -> Self { Self { deco, ring, ring_sides: None, corners: None, pattern: None, byte, start_byte: byte, end_byte: byte, line_index: 0, kind: PaintedDecoKind::SpanBackground, ink_gaps: None, own_place: false } }
    fn set_text_range(&mut self, start: u32, end: u32) { self.start_byte = start; self.end_byte = end.max(start); }
    fn set_line(&mut self, line_index: u32) { self.line_index = line_index; }
    fn paint(&mut self) -> (&mut Deco, Option<(Color, f32)>) { (&mut self.deco, self.ring) }
    fn extend_to(&mut self, byte: u32) { self.byte = self.byte.max(byte); }
    fn extend_text_range(&mut self, start: u32, end: u32) { self.start_byte = self.start_byte.min(start); self.end_byte = self.end_byte.max(end); }
}

macro_rules! impl_line_deco_pair {
    ($(#[$doc:meta])* $full:ident, $in_lines:ident, $kind:expr) => {
        $(#[$doc])*
        #[allow(clippy::too_many_arguments)]
        #[doc(hidden)]
        pub fn $full(
            &self, layout: &BrokenParagraph, spans: &[Span], ranges: &[(u32, u32, Option<Color>)],
            default_color: Color, scale: f32, origin: [f32; 2], out: &mut Vec<PaintedDeco>,
        ) {
            self.line_decorations(layout, 0..layout.len(), spans, ranges, default_color, scale, origin, $kind, out);
        }

        #[allow(clippy::too_many_arguments)]
        #[doc(hidden)]
        pub fn $in_lines(
            &self, layout: &BrokenParagraph, lines: std::ops::Range<usize>, spans: &[Span], ranges: &[(u32, u32, Option<Color>)],
            default_color: Color, scale: f32, origin: [f32; 2], out: &mut Vec<PaintedDeco>,
        ) {
            self.line_decorations(layout, lines, spans, ranges, default_color, scale, origin, $kind, out);
        }
    };
}

/// Gives `strokes`, one decoration's lines over `bytes` of visual line `li`, the gaps that clear the
/// ink crossing any of their rows, so a double line breaks as one.
#[allow(clippy::too_many_arguments)]
fn break_around_ink(
    strokes: &mut [PaintedDeco], layout: &BrokenParagraph, line: &LineView<'_>, li: usize, bytes: (u32, u32),
    origin: [f32; 2], baseline: f32,
) {
    let (mut top, mut bottom, mut thickness) = (f32::INFINITY, f32::NEG_INFINITY, 0.0f32);
    for d in strokes.iter() {
        (top, bottom) = (top.min(d.rect[1]), bottom.max(d.rect[1] + d.rect[3]));
        thickness = thickness.max(d.pattern.map_or(d.rect[3], |p| p.thickness));
    }
    let on = (origin[1] + baseline).round();
    let pad = ink::clearance(thickness);
    let Some(gaps) = ink::line_gaps(layout, line, li, on_line(line, bytes), baseline, [top - on, bottom - on], pad) else { return };
    for d in strokes {
        d.ink_gaps = Some(InkGaps { origin_x: origin[0], gaps: gaps.clone() });
    }
}

enum DecoSink<'a> { Plain(&'a mut Vec<Deco>), Painted(&'a mut Vec<PaintedDeco>) }
impl TextSystem {
    /// Backgrounds and underlines for `spans` (device px, layout top-left at `origin`). Touching
    /// runs with the same background merge into one rect rounded by [`SPAN_RADIUS`].
    pub fn decorations(&self, layout: &BrokenParagraph, spans: &[Span], scale: f32, origin: [f32; 2], out: &mut Vec<Deco>) {
        self.decorations_into(layout, 0..layout.len(), spans, &[], SPAN_RADIUS, scale, origin, DecoSink::Plain(out));
    }

    /// [`Self::decorations`] with backgrounds rounded by `radius` points, plus inset border
    /// `rings` (`(start_byte, end_byte, color, width_pt)`).
    #[allow(clippy::too_many_arguments)]
    #[doc(hidden)]
    pub fn decorations_with_rings(
        &self, layout: &BrokenParagraph, spans: &[Span], rings: &[(u32, u32, Color, f32)],
        radius: f32, scale: f32, origin: [f32; 2], out: &mut Vec<PaintedDeco>,
    ) {
        self.decorations_into(layout, 0..layout.len(), spans, rings, radius, scale, origin, DecoSink::Painted(out));
    }

    /// Like [`Self::decorations_with_rings`], restricted to visual lines inside `lines`.
    #[allow(clippy::too_many_arguments)]
    #[doc(hidden)]
    pub fn decorations_with_rings_in_lines(
        &self, layout: &BrokenParagraph, lines: std::ops::Range<usize>, spans: &[Span], rings: &[(u32, u32, Color, f32)],
        radius: f32, scale: f32, origin: [f32; 2], out: &mut Vec<PaintedDeco>,
    ) {
        self.decorations_into(layout, lines, spans, rings, radius, scale, origin, DecoSink::Painted(out));
    }

    #[allow(clippy::too_many_arguments)]
    fn decorations_into(
        &self, layout: &BrokenParagraph, lines: std::ops::Range<usize>, spans: &[Span], rings: &[(u32, u32, Color, f32)],
        radius: f32, scale: f32, origin: [f32; 2], mut out: DecoSink<'_>,
    ) {
        if lines.is_empty() {
            return;
        }
        let Some(mut deco_spans) = DecoIndex::new(spans) else { return };
        let mut ring_lookup = RingLookup::new(rings);
        let chains = deco_spans.underline_chains(spans);
        let radius = radius * scale;
        let is_rtl_layout = layout.is_rtl();
        for li in lines.start..lines.end.min(layout.len()) {
            let Some(line) = layout.get(li) else { continue };
            let mut last_bg: Option<(usize, f32, f32)> = None;
            let mut ul_line = None;
            let mut last_ul: Option<((u32, u32), f32, LineUnderline)> = None;
            for item in line.items() {
                let PositionedItem::GlyphRun(gr) = item else { continue };
                let gr_r = gr.text_range();
                let (gr_s, gr_e) = (gr_r.start as u32, gr_r.end as u32);
                if gr_s >= gr_e { continue; }
                let window = deco_spans.overlap(gr_s, gr_e);
                if window.is_empty() { continue; }
                let run_base = gr.baseline();
                let mut emit = |ink: u32, sub_off: f32, w: f32, seg_s: u32, seg_e: u32| {
                    let s = &spans[ink as usize - 1];
                    let x0 = origin[0] + sub_off;
                    let start = seg_s.max(s.start).min(s.end);
                    let end = seg_e.min(s.end).max(start);
                    let byte = seg_e.min(s.end).saturating_sub(1);
                    if let Some(bg) = s.bg {
                        let ring = ring_lookup.get(ink, s.start, s.end, scale);
                        let pad = s.bg_pad * scale;
                        let (pad_l, pad_r) = if pad > 0.0 {
                            highlight::wrapped_edge_pads(&line, s.start as usize, s.end as usize, is_rtl_layout, pad)
                        } else { (pad, pad) };
                        let fm = gr.metrics();
                        let cap = fm.cap_height.unwrap_or(gr.font_size() * 0.7);
                        let base = origin[1] + run_base;
                        let (top, bot) = if s.mono {
                            (base.round() - fm.ascent.round(), base.round() + fm.descent.round())
                        } else { ((base - cap * 1.35).round(), (base + cap * 0.55).round()) };
                        let (l, r) = ((x0 - pad_l).round(), (x0 + w + pad_r).round());
                        let rect = [l, top, r - l, bot - top];
                        let merge_idx = last_bg.and_then(|(i, last_base, prev_x1)| {
                            let (d, old_ring) = match &mut out { DecoSink::Plain(v) => v[i].paint(), DecoSink::Painted(v) => v[i].paint() };
                            ((last_base - run_base).abs() < 0.5 && d.color == bg && old_ring == ring
                                && (d.radius - radius).abs() < 1e-3 && d.rect[1] < bot
                                && top < d.rect[1] + d.rect[3] && (prev_x1 - x0).abs() < 1.5)
                                .then_some(i)
                        });
                        if let Some(prev_idx) = merge_idx {
                            let (d, _) = match &mut out { DecoSink::Plain(v) => v[prev_idx].paint(), DecoSink::Painted(v) => v[prev_idx].paint() };
                            if rect[2] > d.rect[2] { (d.rect[1], d.rect[3]) = (rect[1], rect[3]); }
                            d.rect[2] = rect[0] + rect[2] - d.rect[0];
                            if let DecoSink::Painted(v) = &mut out { v[prev_idx].extend_to(byte); v[prev_idx].extend_text_range(start, end); }
                            last_bg = Some((prev_idx, run_base, x0 + w));
                        } else {
                            let deco = Deco { rect, color: bg, radius };
                            let idx = match &out { DecoSink::Plain(v) => v.len(), DecoSink::Painted(v) => v.len() };
                            last_bg = Some((idx, run_base, x0 + w));
                            match &mut out { DecoSink::Plain(v) => v.push(deco), DecoSink::Painted(v) => v.push(PaintedDeco::new_on_line(deco, ring, byte, start, end, li as u32)) }
                        }
                    }
                    if let Some(uc) = s.underline.filter(|c| c.a > 0.0) {
                        let ul_line = &*ul_line.get_or_insert_with(|| UnderlineLine::new(&line));
                        let chain = chains.around(start);
                        // One height for the chain, but raised or lowered text takes its line with it.
                        if last_ul.as_ref().is_none_or(|(c, base, _)| *c != chain || *base != run_base) {
                            let ul = LineUnderline::unbroken(ul_line, chain, scale, UnderlineStyle::default()).on_baseline(run_base);
                            last_ul = Some((chain, run_base, ul.broken(layout, &line, li, chain)));
                        }
                        let Some((_, _, ul)) = &last_ul else { return };
                        let (l, r) = super::underline::underline_edges_with_end(ul_line.end(), origin[0], sub_off, sub_off + w);
                        let deco = Deco { rect: [l, ul.top(origin[1]), r - l, ul.thickness()], color: uc, radius: 0.0 };
                        let ink_gaps = ul.ink_gaps(origin[0]);
                        match &mut out {
                            DecoSink::Plain(v) => match ink_gaps {
                                Some(gaps) => gaps.for_each_piece(l, r, |x0, x1| v.push(Deco { rect: [x0, deco.rect[1], x1 - x0, deco.rect[3]], ..deco })),
                                None => v.push(deco),
                            },
                            DecoSink::Painted(v) => {
                                let mut line = PaintedDeco::new_on_line(deco, None, byte, start, end, li as u32).as_underline();
                                line.ink_gaps = ink_gaps;
                                v.push(line);
                            }
                        }
                    }
                };
                if window.len() == 1 && window[0].0 <= gr_s && gr_e <= window[0].1 {
                    emit(window[0].2, gr.offset(), gr.advance(), gr_s, gr_e);
                } else {
                    emit_split_run_decos(gr, window, emit);
                }
            }
        }
    }

    impl_line_deco_pair!(
        /// Strikethrough lines for `strikes` (`(start_byte, end_byte, color)`) in device px.
        strike_decorations, strike_decorations_in_lines, LineDecoKind::Strike
    );

    impl_line_deco_pair!(
        /// Double strikethrough pairs for `strikes` (`(start_byte, end_byte, color)`) in device px,
        /// centered around the font's strikethrough midpoint on whole device pixels.
        double_strike_decorations, double_strike_decorations_in_lines, LineDecoKind::DoubleStrike
    );

    impl_line_deco_pair!(
        /// Double underline pairs for `underlines` (`(start_byte, end_byte, color)`) in device px,
        /// the first where a single underline goes and each as thick as one.
        double_underline_decorations, double_underline_decorations_in_lines, LineDecoKind::DoubleUnderline
    );

    impl_line_deco_pair!(
        /// Overline lines for `overlines` (`(start_byte, end_byte, color)`) in device px, drawn along
        /// the em-box top (`baseline - ascent`) with underline thickness (CSS Text Decoration Level 3
        /// / Blink `TextDecorationInfo`, ANSI SGR 53/55).
        overline_decorations, overline_decorations_in_lines, LineDecoKind::Overline
    );

    #[allow(clippy::too_many_arguments)]
    fn line_decorations(
        &self,
        layout: &BrokenParagraph,
        lines: std::ops::Range<usize>,
        spans: &[Span],
        ranges: &[(u32, u32, Option<Color>)],
        default_color: Color,
        scale: f32,
        origin: [f32; 2],
        kind: LineDecoKind,
        out: &mut Vec<PaintedDeco>,
    ) {
        if ranges.is_empty() || lines.is_empty() {
            return;
        }
        let mut span_index: Option<StrikeSpanIndex> = None;
        let mut line_cache: FxHashMap<usize, StrikeLine> = FxHashMap::default();
        let multi = ranges.len() > 1;
        let mut box_cache = multi.then(super::cursor::RangeBoxCache::default);
        let mut sizes: Option<(usize, UnderlineLine)> = None;
        for &(s_start, s_end, sc) in ranges {
            let (raw_a, raw_b) = (s_start as usize, s_end as usize);
            if raw_a >= raw_b {
                continue;
            }
            let (a, b) = snap_range_to_clusters(layout, raw_a, raw_b);
            let span_color = sc.or_else(|| {
                if multi && spans.len() > 1 {
                    span_index.get_or_insert_with(|| StrikeSpanIndex::new(spans)).color_for(raw_a, raw_b)
                } else {
                    spans
                        .iter()
                        .find(|sp| {
                            count_visit(Visit::StrikeSpan);
                            (sp.start as usize) <= raw_a && raw_b <= (sp.end as usize) && sp.color.is_some()
                        })
                        .and_then(|sp| sp.color)
                }
            });
            let color = span_color.unwrap_or(default_color);
            let boxes = match box_cache.as_mut() {
                Some(bc) => bc.range_boxes(layout, 0, a, b),
                None => range_boxes(layout, a, b, false),
            };
            let use_cache = multi || boxes.len() > 1;
            for (bi, &(bb, line_idx)) in boxes.iter().enumerate() {
                if !lines.contains(&line_idx) {
                    continue;
                }
                let w = bb.x1 - bb.x0;
                if w <= 0.0 {
                    continue;
                }
                let Some(line) = layout.get(line_idx) else { continue };
                let m = line.metrics();
                let (bx0, bx1) = (bb.x0, bb.x1);
                let best = if use_cache {
                    line_cache
                        .entry(line_idx)
                        .or_insert_with(|| StrikeLine::new(&line, scale, kind))
                        .best(a, b, bx0, bx1)
                } else {
                    scan_line_deco(&line, a, b, bx0, bx1, scale, kind)
                };
                let fallback = match kind {
                    LineDecoKind::Strike => (m.line_height * 0.25, scale.round().max(1.0), 0.0),
                    LineDecoKind::Overline => (m.line_height * 0.8, scale.round().max(1.0), 0.0),
                    LineDecoKind::DoubleStrike | LineDecoKind::DoubleUnderline => {
                        let (h, gap) = double_stroke_and_gap(0.0, scale);
                        let top_off = m.line_height * 0.25 - scale * 0.5 + (2.0 * h + gap) * 0.5;
                        (top_off, h, gap)
                    }
                };
                let (base, (off, h, gap)) = best.unwrap_or((m.baseline, fallback));
                let x0 = origin[0] + bb.x0;
                let under = matches!(kind, LineDecoKind::DoubleUnderline).then(|| {
                    if sizes.as_ref().is_none_or(|(li, _)| *li != line_idx) {
                        sizes = Some((line_idx, UnderlineLine::new(&line)));
                    }
                    LineUnderline::unbroken(&sizes.as_ref().expect("filled above").1, (a as u32, b as u32), scale, UnderlineStyle::default())
                });
                let (base, y, h, gap) = match &under {
                    Some(ul) => (ul.baseline(), ul.top(origin[1]), ul.thickness(), stroke_gap(ul.thickness(), scale)),
                    None => (base, (origin[1] + base - off).round(), h, gap),
                };
                let from = out.len();
                let lr = line.text_range();
                let byte = lr.end.min(raw_b).saturating_sub(1) as u32;
                let multi_frag = (bi > 0 && boxes[bi - 1].1 == line_idx) || (bi + 1 < boxes.len() && boxes[bi + 1].1 == line_idx);
                let (fs, fe) = multi_frag
                    .then(|| line_fragment_byte_range(layout, &line, a, b, bx0, bx1))
                    .flatten()
                    .map_or_else(|| { let s = lr.start.max(a).min(b); (s as u32, lr.end.min(b).max(s) as u32) }, |r| (r.start as u32, r.end as u32));
                out.push(PaintedDeco::new(Deco { rect: [x0, y, w, h], color, radius: 0.0 }, None, byte).with_text_range(fs, fe).with_line(line_idx as u32).as_line());
                if gap > 0.0 {
                    out.push(PaintedDeco::new(Deco { rect: [x0, y + h + gap, w, h], color, radius: 0.0 }, None, byte).with_text_range(fs, fe).with_line(line_idx as u32).as_line());
                }
                if under.is_some() {
                    for d in &mut out[from..] { d.kind = PaintedDecoKind::Underline; }
                }
                if matches!(kind, LineDecoKind::DoubleUnderline | LineDecoKind::Overline) {
                    break_around_ink(&mut out[from..], layout, &line, line_idx, (a as u32, b as u32), origin, base);
                }
            }
        }
    }
}

/// First index in `slice` where `before(&slice[i])` is false, advancing `cursor` monotonically
/// when queries move forward and falling back to binary search otherwise.
fn seek_cursor<T>(slice: &[T], cursor: &mut usize, kind: Visit, before: impl Fn(&T) -> bool) -> usize {
    let mut i = *cursor;
    if i == 0 || before(&slice[i - 1]) {
        while i < slice.len() && before(&slice[i]) {
            count_visit(kind);
            i += 1;
        }
    } else {
        i = slice.partition_point(|e| {
            count_visit(kind);
            before(e)
        });
    }
    *cursor = i;
    i
}

/// Sorted interval table with prefix-max right endpoints and a monotonic cursor.
pub(super) struct IntervalIndex<T, P> {
    entries: Vec<(T, P)>,
    cursor: usize,
}

impl<T, P: Copy> IntervalIndex<T, P> {
    pub(super) fn new(
        mut entries: Vec<(T, P)>, sorted: bool, mut cmp: impl FnMut(&T, &T) -> std::cmp::Ordering,
        init_max: P, mut max_p: impl FnMut(P, P) -> P,
    ) -> Self {
        if !sorted {
            rune_core::sort::small_sort_unstable_by(&mut entries, |a, b| cmp(&a.0, &b.0).is_lt());
        }
        let mut cur_max = init_max;
        for (_, max_end) in &mut entries {
            cur_max = max_p(cur_max, *max_end);
            *max_end = cur_max;
        }
        Self { entries, cursor: 0 }
    }

    pub(super) fn seek(&mut self, kind: Visit, before: impl Fn(P) -> bool) -> &[(T, P)] {
        let first = seek_cursor(&self.entries, &mut self.cursor, kind, |(_, p)| before(*p));
        &self.entries[first..]
    }

    pub(super) fn partition_from(&self, kind: Visit, before: impl Fn(P) -> bool) -> &[(T, P)] {
        let first = self.entries.partition_point(|(_, p)| {
            count_visit(kind);
            before(*p)
        });
        &self.entries[first..]
    }

    pub(super) fn all(&self) -> &[(T, P)] {
        &self.entries
    }

    pub(super) fn into_entries(self) -> Vec<(T, P)> {
        self.entries
    }
}

/// Flattened, cursor-walked lookup for the last ring overlapping a span's byte range.
enum RingLookup<'a> {
    Empty,
    Single((u32, u32, Color, f32)),
    Indexed {
        rings: &'a [(u32, u32, Color, f32)],
        entries: Vec<(u32, u32, u32)>,
        degenerate: Vec<u32>,
        cursor: usize,
        by_ink: FxHashMap<u32, Option<(Color, f32)>>,
    },
}

impl<'a> RingLookup<'a> {
    fn new(rings: &'a [(u32, u32, Color, f32)]) -> Self {
        if rings.is_empty() { return Self::Empty; }
        if rings.len() == 1 { return Self::Single(rings[0]); }
        let mut raw = Vec::with_capacity(rings.len());
        let mut degenerate = Vec::new();
        let (mut disjoint, mut last_end) = (true, 0u32);
        for (i, &(ra, rb, _, rw)) in rings.iter().enumerate() {
            count_visit(Visit::DecoRing);
            if rw <= 0.0 { continue; }
            if ra >= rb {
                degenerate.push(i as u32);
                continue;
            }
            if ra < last_end { disjoint = false; }
            last_end = last_end.max(rb);
            raw.push((ra, rb, i as u32));
        }
        if raw.is_empty() && degenerate.is_empty() { return Self::Empty; }
        let entries = if disjoint || raw.len() <= 1 {
            raw
        } else {
            let mut out = Vec::new();
            #[cfg(test)]
            let _ = super::span_map::take_span_scan_steps();
            super::span_map::flatten_into(&raw, &mut out);
            #[cfg(test)]
            add_deco_ring_visits(super::span_map::take_span_scan_steps());
            out
        };
        Self::Indexed { rings, entries, degenerate, cursor: 0, by_ink: FxHashMap::default() }
    }

    fn get(&mut self, ink: u32, start: u32, end: u32, scale: f32) -> Option<(Color, f32)> {
        match self {
            Self::Empty => None,
            Self::Single((ra, rb, c, rw)) => {
                count_visit(Visit::DecoRing);
                (*rw > 0.0 && *ra < end && start < *rb).then_some((*c, *rw * scale))
            }
            Self::Indexed { rings, entries, degenerate, cursor, by_ink } => {
                if let Some(&cached) = by_ink.get(&ink) { return cached; }
                let lo = seek_cursor(entries, cursor, Visit::DecoRing, |e| e.1 <= start);
                let mut best: Option<u32> = None;
                for e in entries[lo..].iter().take_while(|e| e.0 < end) {
                    count_visit(Visit::DecoRing);
                    best = Some(best.map_or(e.2, |b| b.max(e.2)));
                }
                for &idx in degenerate.iter().rev() {
                    if best.is_some_and(|b| b >= idx) { break; }
                    count_visit(Visit::DecoRing);
                    let (ra, rb, _, _) = rings[idx as usize];
                    if ra < end && start < rb { best = Some(idx); break; }
                }
                let res = best.map(|idx| { let (_, _, c, rw) = rings[idx as usize]; (c, rw * scale) });
                by_ink.insert(ink, res);
                res
            }
        }
    }
}

#[derive(Clone, Copy)]
enum LineDecoKind { Strike, DoubleStrike, DoubleUnderline, Overline }

/// Whole device-pixel stroke thickness and inter-stroke gap (`>= 1.0` each) so double lines stay
/// crisp and separated across integer and fractional scales.
fn double_stroke_and_gap(raw_size: f32, scale: f32) -> (f32, f32) {
    let base = if raw_size > 0.0 { raw_size } else { scale };
    let h = base.max(scale * 0.75).round().max(1.0);
    (h, stroke_gap(h, scale))
}

/// The space between two strokes `h` px thick.
fn stroke_gap(h: f32, scale: f32) -> f32 {
    h.max(scale.round()).max(1.0)
}

/// Returns `(offset_above_baseline, stroke_height, gap)` in device px (`gap == 0.0` for single
/// strokes; `gap >= 1.0` emits a second parallel stroke at `y + stroke_height + gap`).
fn line_deco_metrics(fm: &crate::engine::FontMetrics, scale: f32, kind: LineDecoKind) -> (f32, f32, f32) {
    match kind {
        LineDecoKind::Strike => {
            let off = if fm.strikethrough_offset != 0.0 { fm.strikethrough_offset } else { fm.ascent * 0.32 };
            (off, fm.strikethrough_size.max(scale).round().max(1.0), 0.0)
        }
        LineDecoKind::DoubleStrike => {
            let raw_off = if fm.strikethrough_offset != 0.0 { fm.strikethrough_offset } else { fm.ascent * 0.32 };
            let raw_size = if fm.strikethrough_size > 0.0 { fm.strikethrough_size } else { scale };
            let (h, gap) = double_stroke_and_gap(fm.strikethrough_size, scale);
            // Center the two-stroke band on the single strikethrough's vertical midpoint.
            let top_off = raw_off - raw_size * 0.5 + (2.0 * h + gap) * 0.5;
            (top_off, h, gap)
        }
        // A double underline takes its place from the text size (`LineUnderline`), not the font.
        LineDecoKind::Overline | LineDecoKind::DoubleUnderline => {
            let h = if fm.underline_size > 0.0 { fm.underline_size } else { scale };
            (fm.ascent, h.max(scale).round().max(1.0), 0.0)
        }
    }
}

type LineDecoHit = (f32, (f32, f32, f32));

fn scan_line_deco(line: &LineView<'_>, a: usize, b: usize, bx0: f32, bx1: f32, scale: f32, kind: LineDecoKind) -> Option<LineDecoHit> {
    let mut best: Option<(f32, LineDecoHit)> = None;
    for item in line.items() {
        count_visit(Visit::StrikeItem);
        let PositionedItem::GlyphRun(gr) = item else { continue };
        if is_hidden_size(gr.run().font_size()) { continue; }
        let run = gr.run().text_range();
        if run.end <= a || b <= run.start { continue; }
        let overlap = (gr.offset() + gr.advance()).min(bx1) - gr.offset().max(bx0);
        if best.is_none_or(|(prev, _)| overlap > prev) {
            best = Some((overlap, (gr.baseline(), line_deco_metrics(&gr.run().font_metrics(), scale, kind))));
        }
    }
    best.map(|(_, hit)| hit)
}

struct StrikeRun { order: usize, start: usize, end: usize, x0: f32, x1: f32, baseline: f32, strike_off: f32, h: f32, gap: f32 }
struct StrikeLine { index: IntervalIndex<StrikeRun, f32> }

impl StrikeLine {
    fn new(line: &LineView<'_>, scale: f32, kind: LineDecoKind) -> Self {
        let mut runs = Vec::new();
        let (mut sorted, mut prev_x0) = (true, f32::NEG_INFINITY);
        for (order, item) in line.items().enumerate() {
            count_visit(Visit::StrikeItem);
            let PositionedItem::GlyphRun(gr) = item else { continue };
            if is_hidden_size(gr.run().font_size()) { continue; }
            let r = gr.run().text_range();
            let (x0, x1) = (gr.offset(), gr.offset() + gr.advance());
            if x0 < prev_x0 { sorted = false; }
            prev_x0 = x0;
            let (strike_off, h, gap) = line_deco_metrics(&gr.run().font_metrics(), scale, kind);
            runs.push((StrikeRun { order, start: r.start, end: r.end, x0, x1, baseline: gr.baseline(), strike_off, h, gap }, x1));
        }
        Self {
            index: IntervalIndex::new(
                runs, sorted, |a, b| a.x0.total_cmp(&b.x0).then_with(|| a.order.cmp(&b.order)),
                f32::NEG_INFINITY, f32::max,
            ),
        }
    }

    fn best(&mut self, a: usize, b: usize, bx0: f32, bx1: f32) -> Option<LineDecoHit> {
        let consider = |best: &mut Option<(f32, usize, LineDecoHit)>, r: &StrikeRun| {
            let overlap = r.x1.min(bx1) - r.x0.max(bx0);
            if best.is_none_or(|(ov, ord, _)| overlap > ov || (overlap == ov && r.order < ord)) {
                *best = Some((overlap, r.order, (r.baseline, (r.strike_off, r.h, r.gap))));
            }
        };
        let mut best = None;
        for (r, _) in self.index.seek(Visit::StrikeItem, |max_x1| max_x1 <= bx0) {
            if r.x0 >= bx1 { break; }
            count_visit(Visit::StrikeItem);
            if r.end <= a || b <= r.start || r.x1 <= bx0 { continue; }
            consider(&mut best, r);
        }
        if let Some((_, _, hit)) = best { return Some(hit); }
        for (r, _) in self.index.all() {
            count_visit(Visit::StrikeItem);
            if r.end <= a || b <= r.start { continue; }
            consider(&mut best, r);
        }
        best.map(|(_, _, hit)| hit)
    }
}

struct ColoredSpan { start: usize, end: usize, order: usize, color: Color }
struct StrikeSpanIndex { index: IntervalIndex<ColoredSpan, usize> }

impl StrikeSpanIndex {
    fn new(spans: &[Span]) -> Self {
        let mut colored = Vec::new();
        let (mut sorted, mut prev_start) = (true, 0usize);
        for sp in spans {
            count_visit(Visit::StrikeSpan);
            let Some(color) = sp.color else { continue };
            let (start, end) = (sp.start as usize, sp.end as usize);
            if start >= end { continue; }
            if start < prev_start { sorted = false; }
            prev_start = start;
            let order = colored.len();
            colored.push((ColoredSpan { start, end, order, color }, end));
        }
        Self {
            index: IntervalIndex::new(
                colored, sorted, |a, b| (a.start, a.order).cmp(&(b.start, b.order)), 0, std::cmp::max,
            ),
        }
    }

    fn color_for(&mut self, a: usize, b: usize) -> Option<Color> {
        let mut best: Option<(usize, Color)> = None;
        for (s, _) in self.index.seek(Visit::StrikeSpan, |max_end| max_end < b) {
            if s.start > a { break; }
            count_visit(Visit::StrikeSpan);
            if s.end >= b && best.is_none_or(|(ord, _)| s.order < ord) {
                best = Some((s.order, s.color));
                if s.order == 0 { break; }
            }
        }
        best.map(|(_, c)| c)
    }
}

#[derive(Clone, Copy)]
pub(super) enum Visit { DecoRing, StrikeItem, StrikeSpan, HighlightRun, StyledRun, SpanBoxRun }

#[cfg(test)]
thread_local! {
    static VISITS: [std::cell::Cell<usize>; 6] = const { [
        std::cell::Cell::new(0), std::cell::Cell::new(0), std::cell::Cell::new(0),
        std::cell::Cell::new(0), std::cell::Cell::new(0), std::cell::Cell::new(0),
    ] };
}

#[cfg(test)]
#[inline]
pub(super) fn count_visit(kind: Visit) { VISITS.with(|v| { let c = &v[kind as usize]; c.set(c.get() + 1); }); }
#[cfg(not(test))]
#[inline]
pub(super) fn count_visit(_: Visit) {}

#[cfg(test)]
fn add_deco_ring_visits(n: usize) { VISITS.with(|v| v[0].set(v[0].get() + n)); }
#[cfg(test)]
fn take_deco_ring_visits() -> usize { VISITS.with(|v| v[0].replace(0)) }
#[cfg(test)]
fn take_strike_visits() -> (usize, usize) { VISITS.with(|v| (v[1].replace(0), v[2].replace(0))) }
#[cfg(test)]
fn take_highlight_run_visits() -> usize { VISITS.with(|v| v[3].replace(0)) }
#[cfg(test)]
pub(super) fn take_styled_run_visits() -> usize { VISITS.with(|v| v[4].replace(0)) }
#[cfg(test)]
pub(super) fn take_span_box_run_visits() -> usize { VISITS.with(|v| v[5].replace(0)) }

#[cfg(test)]
#[path = "decorations_tests.rs"]
mod tests;

#[cfg(test)]
mod deco_index_tests {
    use super::*;

    #[test]
    fn deco_index_matches_reference_across_tiers_and_rtl_order() {
        let c1 = Color { r: 0.1, g: 0.2, b: 0.3, a: 1.0 };
        let c2 = Color { r: 0.8, g: 0.2, b: 0.1, a: 1.0 };
        let cases: Vec<(Vec<Span>, u32)> = vec![
            (vec![], 4),
            ((0..5).map(|i| Span::new(i, i + 1).bold()).collect(), 6),
            ((0..16).map(|i| Span::new(i * 2, i * 2 + 1).underline(c1)).collect(), 34),
            ((0..80).map(|i| Span::new(i * 2, i * 2 + 1).bg(c1, 2.0)).collect(), 162),
            (
                vec![
                    Span::new(0, 12).underline(c1),
                    Span::new(2, 6).bold(),
                    Span::new(4, 10).color(c2),
                    Span::new(8, 12).bg(c2, 1.5),
                    Span::new(1, 3).underline(c2),
                ],
                14,
            ),
        ];
        for (spans, limit) in cases {
            let mut idx = DecoIndex::new(&spans);
            let expected = |b: u32| -> u32 {
                spans
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, s)| s.start <= b && b < s.end && s.affects_layout())
                    .filter(|(_, s)| s.bg.is_some() || s.underline.is_some())
                    .map_or(0, |(i, _)| i as u32 + 1)
            };
            let forward: Vec<u32> = (0..limit).collect();
            let reverse: Vec<u32> = (0..limit).rev().collect();
            for order in [forward, reverse] {
                for b in order {
                    let got = idx
                        .as_mut()
                        .map_or(0, |d| deco_id_at(d.overlap(b, b + 1), b))
                        .checked_sub(1)
                        .filter(|&i| {
                            let s = &spans[i as usize];
                            s.bg.is_some() || s.underline.is_some()
                        })
                        .map_or(0, |i| i + 1);
                    assert_eq!(got, expected(b), "byte {b} mismatch for {spans:?}");
                }
            }
        }
    }

    #[test]
    fn paint_only_spans_skip_span_id_and_preserve_mixed_and_rtl_decos() {
        let mut ts = TextSystem::default();
        let style = TextStyle::new(14.0, 400.0);
        let bg = Color { r: 0.2, g: 0.3, b: 0.5, a: 1.0 };
        let ul = Color { r: 0.9, g: 0.2, b: 0.3, a: 1.0 };

        // Paint-only underline and bg+bg_pad do not emit Prop::SpanId or retain cluster_style_indices.
        let spans = [Span::new(0, 5).bg(bg, 3.0), Span::new(6, 11).underline(ul)];
        let layout = ts.layout_rich("hello world", &spans, style, 1.0, None);
        assert!(layout.shaped.cluster_style_indices().is_empty());
        for line in layout.lines() {
            for gr in line.glyph_runs() {
                assert_eq!(gr.span_id(), 0, "paint-only span must not emit Prop::SpanId");
            }
        }
        let mut decos = Vec::new();
        ts.decorations(&layout, &spans, 1.0, [0.0, 0.0], &mut decos);
        let bg_d = decos.iter().find(|d| d.color == bg).expect("bg rect");
        let ul_d = decos.iter().find(|d| d.color == ul).expect("underline rect");
        assert!(bg_d.rect[0] <= -2.0 && bg_d.rect[2] > 0.0, "bg_pad expands left/right: {bg_d:?}");
        assert!(ul_d.rect[0] > 0.0 && ul_d.rect[2] > 0.0);

        // Bold + underline emits underline; later bold occludes earlier underline.
        let bold_ul = [Span::new(0, 10).bold(), Span::new(2, 6).underline(ul)];
        let bu_layout = ts.layout_rich("0123456789", &bold_ul, style, 1.0, None);
        decos.clear();
        ts.decorations(&bu_layout, &bold_ul, 1.0, [0.0, 0.0], &mut decos);
        assert_eq!(decos.iter().filter(|d| d.color == ul).count(), 1);

        let ul_bold = [Span::new(0, 10).underline(ul), Span::new(2, 6).bold()];
        let ub_layout = ts.layout_rich("0123456789", &ul_bold, style, 1.0, None);
        decos.clear();
        ts.decorations(&ub_layout, &ul_bold, 1.0, [0.0, 0.0], &mut decos);
        assert_eq!(decos.iter().filter(|d| d.color == ul).count(), 2);

        // Multi-span RTL Hebrew run: first logical word sits visually right of second word.
        let heb = "שלוםעולם";
        let mid = "שלום".len();
        let rtl_spans = [Span::new(0, mid).bg(bg, 2.0), Span::new(mid, heb.len()).underline(ul)];
        let rtl_layout = ts.layout_rich_with(
            heb,
            &rtl_spans,
            style,
            1.0,
            None,
            RichLayoutOptions::new().direction(Direction::Rtl),
        );
        assert!(rtl_layout.shaped.cluster_style_indices().is_empty());
        for line in rtl_layout.lines() {
            for gr in line.glyph_runs() {
                assert_eq!(gr.span_id(), 0);
            }
        }
        decos.clear();
        ts.decorations(&rtl_layout, &rtl_spans, 1.0, [0.0, 0.0], &mut decos);
        let r_bg = decos.iter().find(|d| d.color == bg).expect("rtl bg");
        let r_ul = decos.iter().find(|d| d.color == ul).expect("rtl ul");
        assert!(r_bg.rect[0] > r_ul.rect[0], "RTL first word bg should sit right of ul: {decos:?}");
    }

    #[test]
    fn orphaned_trailing_rtl_ligature_cont_resolves_own_span() {
        use crate::engine::breaker::{GlyphSliceRecord, LineRecord, VisualItem};
        use crate::engine::{BidiLevel, BreakReason, FontMetrics, ShapedCluster, ShapedParagraph, ShapedRun, Whitespace};

        let rtl = BidiLevel::new(1);
        let shaped = ShapedParagraph {
            text_len: 6,
            base_level: rtl,
            quantize: true,
            has_notdef: false,
            runs: vec![ShapedRun {
                byte_start: 0, byte_end: 6, cluster_start: 0, cluster_end: 3,
                glyph_start: 0, glyph_end: 0, face_id: 0, span_id: 0, font_size: 14.0,
                advance: 24.0, mono_shift_px: 0.0, metrics_index: 0, coords_start: 0,
                coords_len: 0, bidi_level: rtl, synth_bold: false,
                // There is no face here to measure ink in.
                flags: crate::engine::shaped::RUN_FLAG_INK_UNBROKEN,
            }],
            clusters: vec![
                ShapedCluster::new(0, 2, 8.0, 0, 0, false, Whitespace::None, false, false, false, true),
                ShapedCluster::new(2, 2, 6.0, 0, 0, false, Whitespace::None, false, false, true, false),
                ShapedCluster::new(4, 2, 10.0, 0, 0, false, Whitespace::None, false, false, false, true),
            ],
            glyphs: Vec::new(),
            faces: Vec::new(),
            font_metrics: vec![FontMetrics::fallback(14.0)],
            normalized_coords: Vec::new(),
            span_metrics: Vec::new(),
            span_flags: Vec::new(),
            style_span_ids: Vec::new(),
            run_style_indices: vec![0],
            para_base_levels: Vec::new(),
            isolate_events: Vec::new(),
            inline_boxes: Vec::new(),
            l1_resettable_clusters: Vec::new(),
            rare: None,
        };
        let mut layout = BrokenParagraph::default();
        layout.shaped = std::sync::Arc::new(shaped);
        // Visual left slice holds `[ب (4..6), ا (2..4, cont)]`; visual right slice holds `[ل (0..2, head)]`.
        layout.glyph_slices = vec![
            GlyphSliceRecord { run_index: 0, cluster_start: 1, cluster_end: 3 },
            GlyphSliceRecord { run_index: 0, cluster_start: 0, cluster_end: 1 },
        ];
        layout.items = vec![
            VisualItem::text_run(0.0, 16.0, 0, 0, rtl),
            VisualItem::text_run(16.0, 8.0, 1, 0, rtl),
        ];
        layout.lines = vec![LineRecord::new(0, 2, BreakReason::None, 0.0, 12.0, 16.0, 24.0).with_byte_range(0, 6)];
        layout.width = 24.0;
        layout.full_width = 24.0;
        layout.height = 16.0;

        let ts = TextSystem::default();
        let c1 = Color { r: 0.9, g: 0.2, b: 0.2, a: 1.0 };
        let c2 = Color { r: 0.2, g: 0.6, b: 0.9, a: 1.0 };
        let mut out = Vec::new();

        // Underline on `0..4` must include orphaned cont `2..4` (x=10..16), not drop it.
        ts.decorations(&layout, &[Span::new(0, 4).underline(c1)], 1.0, [0.0, 0.0], &mut out);
        let rects: Vec<_> = out.iter().map(|d| (d.rect, d.color)).collect();
        assert_eq!(rects, vec![([10.0, 13.0, 6.0, 1.0], c1), ([16.0, 13.0, 8.0, 1.0], c1)]);

        // Underline on `4..6` must stay on `4..6` (x=0..10) and not bleed onto orphaned cont `2..4`.
        out.clear();
        ts.decorations(&layout, &[Span::new(4, 6).underline(c1)], 1.0, [0.0, 0.0], &mut out);
        let rects: Vec<_> = out.iter().map(|d| (d.rect, d.color)).collect();
        assert_eq!(rects, vec![([0.0, 13.0, 10.0, 1.0], c1)]);

        // Distinct spans on `0..4` and `4..6` keep separate colors and boundaries.
        out.clear();
        ts.decorations(&layout, &[Span::new(0, 4).underline(c1), Span::new(4, 6).underline(c2)], 1.0, [0.0, 0.0], &mut out);
        let rects: Vec<_> = out.iter().map(|d| (d.rect, d.color)).collect();
        assert_eq!(rects, vec![
            ([0.0, 13.0, 10.0, 1.0], c2),
            ([10.0, 13.0, 6.0, 1.0], c1),
            ([16.0, 13.0, 8.0, 1.0], c1),
        ]);
    }
}
