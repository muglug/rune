//! Which span decorates which bytes, and splitting a glyph run between spans.

use rune_core::SmallVec;
use rune_core::color::Color;

use crate::{GlyphRunView, Span};

pub(super) fn emit_split_run_decos(gr: GlyphRunView<'_>, window: &[(u32, u32, u32)], mut emit: impl FnMut(u32, f32, f32, u32, u32)) {
    let rtl = gr.is_rtl();
    let (mut cur_ink, mut cur_off, mut cur_w, mut cur_s, mut cur_e) = (0u32, 0.0f32, 0.0f32, u32::MAX, 0u32);
    let (mut pend_w, mut pend_s, mut pend_e, mut cx) = (0.0f32, u32::MAX, 0u32, gr.offset());
    for cl in gr.visual_clusters() {
        let (adv, cr) = (cl.advance(), cl.text_range());
        let (cs, ce) = (cr.start as u32, cr.end as u32);
        if rtl && cl.is_ligature_cont() {
            (pend_w, pend_s, pend_e) = (pend_w + adv, pend_s.min(cs), pend_e.max(ce));
            continue;
        }
        let (atom_x, atom_w, atom_s, atom_e) = (cx, pend_w + adv, pend_s.min(cs), pend_e.max(ce));
        cx += atom_w;
        (pend_w, pend_s, pend_e) = (0.0, u32::MAX, 0);
        let ink = if !rtl && cl.is_ligature_cont() && cur_s != u32::MAX { cur_ink } else { deco_id_at(window, cs) };
        if ink == cur_ink {
            (cur_w, cur_s, cur_e) = (cur_w + atom_w, cur_s.min(atom_s), cur_e.max(atom_e));
        } else {
            if cur_ink != 0 { emit(cur_ink, cur_off, cur_w, cur_s, cur_e); }
            (cur_ink, cur_off, cur_w, cur_s, cur_e) = (ink, atom_x, atom_w, atom_s, atom_e);
        }
    }
    if pend_s != u32::MAX {
        let ink = deco_id_at(window, pend_s);
        if cur_s != u32::MAX && ink == cur_ink { (cur_w, cur_s, cur_e) = (cur_w + pend_w, cur_s.min(pend_s), cur_e.max(pend_e)); }
        else { if cur_ink != 0 { emit(cur_ink, cur_off, cur_w, cur_s, cur_e); } (cur_ink, cur_off, cur_w, cur_s, cur_e) = (ink, cx, pend_w, pend_s, pend_e); }
    }
    if cur_ink != 0 { emit(cur_ink, cur_off, cur_w, cur_s, cur_e); }
}

const INLINE_DECO_SPANS: usize = 32;
enum DecoEntries { Inline { buf: [(u32, u32, u32); INLINE_DECO_SPANS], len: usize }, Heap(Vec<(u32, u32, u32)>) }
impl DecoEntries {
    #[inline] fn as_slice(&self) -> &[(u32, u32, u32)] { match self { Self::Inline { buf, len } => &buf[..*len], Self::Heap(v) => v } }
}

/// Sorted, non-overlapping `(start, end, span_idx_plus_1)` intervals from `layout_spans(spans)`
/// (later span wins on overlap) with a monotonic cursor and binary-search fallback for RTL/bidi.
pub(super) struct DecoIndex { entries: DecoEntries, cursor: usize }
impl DecoIndex {
    pub(super) fn new(spans: &[Span]) -> Option<Self> {
        if !spans.iter().any(|s| s.start < s.end && (s.bg.is_some() || s.underline.is_some())) { return None; }
        let (mut buf, mut len, mut heap) = ([(0u32, 0u32, 0u32); INLINE_DECO_SPANS], 0usize, None::<Vec<(u32, u32, u32)>>);
        let (mut disjoint, mut last_end, mut ord) = (true, 0u32, 0u32);
        for (i, s) in spans.iter().enumerate() {
            if !(s.start < s.end && s.affects_layout()) { continue; }
            ord = ord.saturating_add(1);
            if ord > super::super::mono_cells::INK_SPAN_MASK { continue; }
            let Some(id) = u32::try_from(i).ok().and_then(|v| v.checked_add(1)) else { continue };
            if s.start < last_end { disjoint = false; }
            last_end = last_end.max(s.end);
            let entry = (s.start, s.end, id);
            if let Some(v) = &mut heap { v.push(entry); }
            else if len < INLINE_DECO_SPANS { buf[len] = entry; len += 1; }
            else { let mut v = Vec::with_capacity(INLINE_DECO_SPANS * 2); v.extend_from_slice(&buf); v.push(entry); heap = Some(v); }
        }
        let entries = if disjoint {
            match heap { Some(v) => DecoEntries::Heap(v), None => DecoEntries::Inline { buf, len } }
        } else {
            let mut flat = Vec::new();
            super::super::span_map::flatten_into(heap.as_deref().unwrap_or(&buf[..len]), &mut flat);
            flat.retain(|&(_, _, id)| { let s = &spans[id as usize - 1]; s.bg.is_some() || s.underline.is_some() });
            DecoEntries::Heap(flat)
        };
        (!entries.as_slice().is_empty()).then_some(Self { entries, cursor: 0 })
    }

    pub(super) fn underline_chains(&self, spans: &[Span]) -> UnderlineChains {
        let mut chains: SmallVec<(u32, u32), 8> = SmallVec::new();
        let mut last: Option<(u32, u32, Color)> = None;
        for &(start, end, id) in self.entries.as_slice() {
            let Some(color) = spans[id as usize - 1].underline.filter(|c| c.a > 0.0) else { continue };
            match &mut last {
                Some((_, last_end, c)) if *last_end == start && *c == color => *last_end = end,
                _ => {
                    if let Some((a, b, _)) = last { chains.push((a, b)); }
                    last = Some((start, end, color));
                }
            }
        }
        if let Some((a, b, _)) = last { chains.push((a, b)); }
        UnderlineChains(chains)
    }

    #[inline]
    pub(super) fn overlap(&mut self, start: u32, end: u32) -> &[(u32, u32, u32)] {
        let entries = self.entries.as_slice();
        let mut i = self.cursor;
        if i > 0 && entries[i - 1].1 > start { i = entries.partition_point(|e| e.1 <= start); }
        else { while i < entries.len() && entries[i].1 <= start { i += 1; } }
        self.cursor = i;
        let mut j = i;
        while j < entries.len() && entries[j].0 < end { j += 1; }
        &entries[i..j]
    }
}

#[inline]
pub(super) fn deco_id_at(window: &[(u32, u32, u32)], at: u32) -> u32 {
    let k = if window.len() <= 4 { window.iter().position(|e| e.1 > at).unwrap_or(window.len()) }
    else { window.partition_point(|e| e.1 <= at) };
    window.get(k).filter(|e| e.0 <= at).map_or(0, |e| e.2)
}

/// Stretches of touching underlined text in one colour, such as a link whose bold word is a span of
/// its own. One underline runs under each, so its height and gaps are worked out for the whole.
pub(super) struct UnderlineChains(SmallVec<(u32, u32), 8>);

impl UnderlineChains {
    /// The bytes underlined in one go with the byte `at`, which some span underlines.
    pub(super) fn around(&self, at: u32) -> (u32, u32) {
        let chains = self.0.as_slice();
        let k = chains.partition_point(|c| c.1 <= at);
        chains.get(k).copied().unwrap_or((at, at + 1))
    }
}
