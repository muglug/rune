//! Where glyph ink crosses an underline or overline, so the line can break around it (CSS
//! `text-decoration-skip-ink`).
//!
//! The ink of a glyph is one span: from the leftmost to the rightmost point its outline has inside
//! the line's rows, as Skia measures it for Chrome and Firefox. The rest follows Chrome: ink that
//! reaches less than half a pixel into the line does not count, and Chinese, Japanese and Korean
//! text, slashes and underscores never break it. Emoji and bitmap fonts have no outlines to measure
//! and leave it whole too. Both the glyph spans and the
//! finished gaps of a line are cached per thread, so a repaint measures nothing.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::hash::Hash;
use std::rc::Rc;

use rune_core::HashMap;
use rune_core::rest_hooks::{register_thread_rest_hook, register_thread_trim_hook};
use rune_font::{F2Dot14, FontRef, GlyphId, GlyphScratch, OutlineSink};

use crate::layout::cache::{CacheLease, hashbrown_map_bytes};
use crate::{BrokenParagraph, GlyphRunView, LineView, PositionedItem};

/// Entries one generation of each cache holds before it becomes the old one and the previous old
/// one is dropped.
const GLYPHS_PER_GEN: usize = 2048;
const LINES_PER_GEN: usize = 256;
/// A line with more gaps than this is measured again rather than cached.
const MAX_CACHED_GAPS: usize = 256;

/// How far into the line's rows ink has to reach, in device px, to break it.
const MIN_REACH: f32 = 0.5;
/// Characters that never break a line, whose strokes run along or right through it.
const UNBROKEN: [char; 3] = ['/', '\\', '_'];

/// Space, in device px, kept clear on each side of the ink by a line `thickness` px thick.
pub(crate) fn clearance(thickness: f32) -> f32 {
    thickness.clamp(1.0, 13.0)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    font: u64,
    index: u32,
    glyph: u32,
    size: u32,
    coords: u64,
    band: [u32; 2],
    skewed: bool,
    bold: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct LineKey {
    layout: u64,
    line: u32,
    range: [u32; 2],
    band: [u32; 2],
    baseline: u32,
    pad: u32,
}

/// A map bounded by dropping its older half: a hit in the old generation moves to the young one.
struct Gens<K, V> {
    young: HashMap<K, V>,
    old: HashMap<K, V>,
}

impl<K, V> Default for Gens<K, V> {
    fn default() -> Self {
        Self { young: HashMap::default(), old: HashMap::default() }
    }
}

impl<K: Copy + Eq + Hash, V: Clone> Gens<K, V> {
    fn get(&mut self, key: &K, cap: usize) -> Option<V> {
        if let Some(v) = self.young.get(key) {
            return Some(v.clone());
        }
        let v = self.old.remove(key)?;
        self.insert(*key, v.clone(), cap);
        Some(v)
    }

    fn insert(&mut self, key: K, value: V, cap: usize) {
        if self.young.len() >= cap {
            self.old = std::mem::take(&mut self.young);
        }
        self.young.insert(key, value);
    }

    fn map_bytes(&self) -> usize {
        hashbrown_map_bytes(self.young.capacity(), size_of::<(K, V)>()) + hashbrown_map_bytes(self.old.capacity(), size_of::<(K, V)>())
    }
}

type Gaps = Option<Rc<[[f32; 2]]>>;

#[derive(Default)]
struct InkCache {
    glyphs: Gens<GlyphKey, Option<[f32; 2]>>,
    lines: Gens<LineKey, Gaps>,
    scratch: GlyphScratch,
    spans: Vec<[f32; 2]>,
    lease: CacheLease,
}

impl InkCache {
    fn refresh_lease(&mut self) {
        if !procwatch::gauges_enabled() {
            return;
        }
        let gaps: usize = self.lines.young.values().chain(self.lines.old.values()).flatten().map(|g| size_of_val(&**g)).sum();
        self.lease.set(self.glyphs.map_bytes() + self.lines.map_bytes() + gaps + self.spans.capacity() * size_of::<[f32; 2]>());
    }
}

rune_core::tls::thread_local! {
    static INK: RefCell<InkCache> = RefCell::new(InkCache::default());
    static INK_HOOKS_REGISTERED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
thread_local! {
    static GLYPHS_MEASURED: Cell<usize> = const { Cell::new(0) };
}

/// Glyph outlines measured on this thread since the last call.
#[cfg(test)]
pub(crate) fn take_glyphs_measured() -> usize {
    GLYPHS_MEASURED.with(|c| c.replace(0))
}

fn release() {
    let freed = INK.try_with(|c| c.try_borrow_mut().ok().map(|mut c| std::mem::take(&mut *c))).ok().flatten();
    drop(freed);
}

/// Drops what the last while of drawing has not used.
fn trim() {
    let freed = INK
        .try_with(|c| {
            let mut c = c.try_borrow_mut().ok()?;
            let old = (std::mem::take(&mut c.glyphs.old), std::mem::take(&mut c.lines.old));
            c.refresh_lease();
            Some(old)
        })
        .ok()
        .flatten();
    drop(freed);
}

/// The gaps, in layout device px and left to right, that a line under (or over) bytes `range` of
/// visual line `li` leaves for the ink that crosses it. `band` is the line's top and bottom edge
/// down from the rounded `baseline`; `pad` is the [`clearance`]. `None` when nothing crosses it.
pub(crate) fn line_gaps(
    layout: &BrokenParagraph, line: &LineView<'_>, li: usize, range: [u32; 2], baseline: f32, band: [f32; 2], pad: f32,
) -> Gaps {
    let band = [band[0] + MIN_REACH, band[1] - MIN_REACH];
    if range[0] >= range[1] || band[0] > band[1] {
        return None;
    }
    if !INK_HOOKS_REGISTERED.try_with(|c| c.replace(true)).unwrap_or(true) {
        register_thread_rest_hook(release);
        register_thread_trim_hook(trim);
    }
    let key = crate::layout::id::of(layout).map(|layout| LineKey {
        layout,
        line: li as u32,
        range,
        band: band.map(f32::to_bits),
        baseline: baseline.to_bits(),
        pad: pad.to_bits(),
    });
    INK.try_with(|cell| {
        let mut cache = cell.try_borrow_mut().ok()?;
        let cache = &mut *cache;
        if let Some(hit) = key.and_then(|k| cache.lines.get(&k, LINES_PER_GEN)) {
            return hit;
        }
        let gaps = measure_line(cache, line, range, baseline, band, pad);
        if let Some(key) = key
            && gaps.as_ref().is_none_or(|g| g.len() <= MAX_CACHED_GAPS)
        {
            cache.lines.insert(key, gaps.clone(), LINES_PER_GEN);
        }
        cache.refresh_lease();
        gaps
    })
    .ok()
    .flatten()
}

fn measure_line(cache: &mut InkCache, line: &LineView<'_>, range: [u32; 2], baseline: f32, band: [f32; 2], pad: f32) -> Gaps {
    let mut spans = std::mem::take(&mut cache.spans);
    spans.clear();
    let (mut start, mut end) = (f32::INFINITY, f32::NEG_INFINITY);
    for item in line.items() {
        let PositionedItem::GlyphRun(run) = item else { continue };
        let Some([x0, x1]) = covered_x(&run, range) else { continue };
        (start, end) = (start.min(x0), end.max(x1));
        if run.ink_unbroken() || crate::is_hidden_size(run.font_size()) {
            continue;
        }
        // Glyphs sit on their own run's rounded baseline, the line on the decorated text's.
        let raise = (baseline - run.baseline()).round();
        measure_run(cache, &run, [x0, x1], [band[0] + raise, band[1] + raise], &mut spans);
    }
    let gaps = merge(&mut spans, [start, end], pad);
    cache.spans = spans;
    gaps
}

/// The part of `run` (layout x) that bytes `range` cover, or `None` when they miss it.
fn covered_x(run: &GlyphRunView<'_>, range: [u32; 2]) -> Option<[f32; 2]> {
    let r = run.text_range();
    let (a, b) = (range[0] as usize, range[1] as usize);
    if r.end <= a || b <= r.start {
        return None;
    }
    let x = run.offset();
    if a <= r.start && r.end <= b {
        return Some([x, x + run.advance()]);
    }
    let (mut at, mut lo, mut hi) = (x, f32::INFINITY, f32::NEG_INFINITY);
    for cluster in run.visual_clusters() {
        let (c, next) = (cluster.text_range(), at + cluster.advance());
        if c.start < b && a < c.end {
            (lo, hi) = (lo.min(at), hi.max(next));
        }
        at = next;
    }
    (lo < hi).then_some([lo, hi])
}

fn measure_run(cache: &mut InkCache, run: &GlyphRunView<'_>, x: [f32; 2], band: [f32; 2], spans: &mut Vec<[f32; 2]>) {
    let face = run.font();
    let size = run.font_size();
    let coords = run.normalized_coords();
    let shift_x = run.mono_shift_px();
    let skewed = face.synthesis.skew().is_some();
    let bold = run.synth_bold();
    let coords_key = coords.iter().fold(0u64, |h, &c| h.wrapping_mul(31).wrapping_add(u64::from(c as u16)));
    let mut font: Option<Option<Outlines<'_>>> = None;
    let mut glyphs = run.positioned_glyphs();
    while let Some((pen_x, glyph)) = glyphs.next_with_pen() {
        // A run the range only partly covers keeps to the glyphs that start inside it.
        if pen_x < x[0] - 0.01 || pen_x > x[1] - 0.01 {
            continue;
        }
        let band = [band[0] - glyph.y, band[1] - glyph.y];
        let key = GlyphKey {
            font: face.blob.id(), index: face.index, glyph: glyph.id, size: size.to_bits(), coords: coords_key,
            band: band.map(f32::to_bits), skewed, bold,
        };
        let ink = cache.glyphs.get(&key, GLYPHS_PER_GEN).unwrap_or_else(|| {
            let font = font.get_or_insert_with(|| Outlines::new(face.blob.as_ref(), face.index, size, coords));
            let ink = font.as_ref().and_then(|f| f.crossing(&mut cache.scratch, (key.font, key.index), glyph.id, band, skewed, bold));
            cache.glyphs.insert(key, ink, GLYPHS_PER_GEN);
            ink
        });
        if let Some([lo, hi]) = ink {
            let at = pen_x + glyph.x + shift_x;
            spans.push([at + lo, at + hi]);
        }
    }
}

/// Pads `spans`, joins the ones that would leave a sliver of line between them, and runs an outer
/// one on to the text's edge (`extent`) where only a sliver would be left outside it.
fn merge(spans: &mut Vec<[f32; 2]>, extent: [f32; 2], pad: f32) -> Gaps {
    if spans.is_empty() {
        return None;
    }
    let sliver = (pad * 0.5).max(1.0);
    spans.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    let mut kept = 0;
    for i in 0..spans.len() {
        let [lo, hi] = [spans[i][0] - pad, spans[i][1] + pad];
        if i > 0 && lo - spans[kept][1] < sliver {
            spans[kept][1] = spans[kept][1].max(hi);
        } else {
            kept += usize::from(i > 0);
            spans[kept] = [lo, hi];
        }
    }
    spans.truncate(kept + 1);
    // Past the edge by a pixel, so rounding cannot leave one behind.
    if spans[0][0] - extent[0] < sliver {
        spans[0][0] = spans[0][0].min(extent[0] - 1.0);
    }
    if extent[1] - spans[kept][1] < sliver {
        spans[kept][1] = spans[kept][1].max(extent[1] + 1.0);
    }
    Some(Rc::from(spans.as_slice()))
}

struct Outlines<'a> {
    font: FontRef<'a>,
    unbroken: [Option<GlyphId>; UNBROKEN.len()],
    coords: Vec<F2Dot14>,
    size: f32,
    scale: f32,
}

impl<'a> Outlines<'a> {
    /// `None` for a font with no outlines to measure. An `sbix` font's are stand-ins for its
    /// bitmaps, so it counts as one.
    fn new(data: &'a [u8], index: u32, size: f32, coords: &[i16]) -> Option<Self> {
        let font = FontRef::from_index(data, index).ok()?;
        if !matches!(font.sbix(), Ok(None)) {
            return None;
        }
        let scale = size / f32::from(font.head().ok()?.units_per_em);
        let unbroken = font.cmap().map_or([None; UNBROKEN.len()], |cmap| UNBROKEN.map(|ch| cmap.map(ch)));
        Some(Self { font, unbroken, coords: coords.iter().map(|&c| F2Dot14::from_raw(c)).collect(), size, scale })
    }

    fn crossing(&self, scratch: &mut GlyphScratch, id: (u64, u32), glyph: u32, band: [f32; 2], skewed: bool, bold: bool) -> Option<[f32; 2]> {
        #[cfg(test)]
        GLYPHS_MEASURED.with(|c| c.set(c.get() + 1));
        let glyph = GlyphId::new(u16::try_from(glyph).ok()?);
        if self.unbroken.contains(&Some(glyph)) {
            return None;
        }
        // Synthetic bold strokes the outline, half of the stroke on each side of it.
        let grow = if bold { rune_text_raster::raster::synthetic_bold::stroke(self.size) * 0.5 } else { 0.0 };
        let lean = if skewed { f32::from(crate::SYNTHETIC_OBLIQUE).to_radians().tan() } else { 0.0 };
        let mut sink = BandSink::new([band[0] - grow, band[1] + grow], lean);
        scratch
            .with_font_id(id.0, id.1, |scratch| self.font.outline_glyph_scaled(glyph, &self.coords, self.scale, scratch, &mut sink))
            .ok()?;
        sink.finish().map(|[lo, hi]| [lo - grow, hi + grow])
    }
}

/// Collects the horizontal extent an outline has between two rows: where its contours cross either
/// row, and every point (control points too, as in Skia) strictly between them.
struct BandSink {
    top: f32,
    bottom: f32,
    lean: f32,
    start: [f32; 2],
    at: [f32; 2],
    ink: Option<[f32; 2]>,
}

impl BandSink {
    /// `band` is in device px down from the baseline.
    fn new(band: [f32; 2], lean: f32) -> Self {
        Self { top: band[0], bottom: band[1], lean, start: [0.0; 2], at: [0.0; 2], ink: None }
    }

    /// Outline points are y-up and unslanted.
    fn point(&self, x: f32, y: f32) -> [f32; 2] {
        [x + y * self.lean, -y]
    }

    fn add(&mut self, x: f32) {
        let [lo, hi] = self.ink.unwrap_or([x, x]);
        self.ink = Some([lo.min(x), hi.max(x)]);
    }

    fn inside(&mut self, p: [f32; 2]) {
        if p[1] > self.top && p[1] < self.bottom {
            self.add(p[0]);
        }
    }

    /// Whether every one of `points` is on the same outer side of the band.
    fn misses(&self, points: &[[f32; 2]]) -> bool {
        points.iter().all(|p| p[1] < self.top) || points.iter().all(|p| p[1] >= self.bottom)
    }

    fn line(&mut self, to: [f32; 2]) {
        let from = std::mem::replace(&mut self.at, to);
        if self.misses(&[from, to]) {
            return;
        }
        self.inside(from);
        self.inside(to);
        for row in [self.top, self.bottom] {
            if (from[1] < row) != (to[1] < row) {
                self.add(from[0] + (to[0] - from[0]) * (row - from[1]) / (to[1] - from[1]));
            }
        }
    }

    fn finish(mut self) -> Option<[f32; 2]> {
        self.close();
        self.ink
    }
}

impl OutlineSink for BandSink {
    fn move_to(&mut self, x: f32, y: f32) {
        self.close();
        self.start = self.point(x, y);
        self.at = self.start;
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let to = self.point(x, y);
        self.line(to);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, to) = (self.point(cx, cy), self.point(x, y));
        let from = std::mem::replace(&mut self.at, to);
        if self.misses(&[from, c, to]) {
            return;
        }
        for p in [from, c, to] {
            self.inside(p);
        }
        for row in [self.top, self.bottom] {
            for t in quad_roots(from[1] - 2.0 * c[1] + to[1], 2.0 * (c[1] - from[1]), from[1] - row).into_iter().flatten() {
                let u = 1.0 - t;
                self.add(u * u * from[0] + 2.0 * u * t * c[0] + t * t * to[0]);
            }
        }
    }

    fn curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        const STEPS: u16 = 16;
        let (c1, c2, to) = (self.point(c1x, c1y), self.point(c2x, c2y), self.point(x, y));
        let from = self.at;
        if self.misses(&[from, c1, c2, to]) {
            self.at = to;
            return;
        }
        self.inside(c1);
        self.inside(c2);
        for step in 1..STEPS {
            let t = f32::from(step) / f32::from(STEPS);
            let u = 1.0 - t;
            let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
            let on = |axis: usize| k[0] * from[axis] + k[1] * c1[axis] + k[2] * c2[axis] + k[3] * to[axis];
            self.line([on(0), on(1)]);
        }
        self.line(to);
    }

    fn close(&mut self) {
        let start = self.start;
        self.line(start);
    }
}

/// Roots of `a t² + b t + c` in `[0, 1)`.
fn quad_roots(a: f32, b: f32, c: f32) -> [Option<f32>; 2] {
    let on_curve = |t: f32| (0.0..1.0).contains(&t).then_some(t);
    if a.abs() < 1e-6 {
        return [if b == 0.0 { None } else { on_curve(-c / b) }, None];
    }
    let disc = b * b - 4.0 * a * c;
    if disc < 0.0 {
        return [None, None];
    }
    // The form that never subtracts two near-equal numbers.
    let q = -0.5 * (b + disc.sqrt().copysign(b));
    [on_curve(q / a), if q == 0.0 { None } else { on_curve(c / q) }]
}

#[cfg(test)]
#[path = "ink_tests.rs"]
mod tests;
