//! Lines broken around glyph ink. A decoration keeps its whole rect and its gaps until every one on
//! the text is placed, because a hovered link finds the line to recolour by that rect; then
//! [`split_ink_gaps`] cuts it into the pieces that are drawn.

use std::ops::Range;
use std::rc::Rc;

use super::{DecoPattern, PaintedDeco};

/// Where a line breaks: `[start, end]` pairs in layout device px, from text that starts at
/// `origin_x`.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct InkGaps {
    pub origin_x: f32,
    pub gaps: Rc<[[f32; 2]]>,
}

impl InkGaps {
    /// Calls `f` with the left and right edge of each piece of `x0..x1` outside the gaps, whose
    /// edges fall on whole device px.
    pub fn for_each_piece(&self, x0: f32, x1: f32, mut f: impl FnMut(f32, f32)) {
        let mut at = x0;
        for &[lo, hi] in self.gaps.iter() {
            let (lo, hi) = ((self.origin_x + lo).round(), (self.origin_x + hi).round());
            if hi <= at {
                continue;
            }
            if lo >= x1 {
                break;
            }
            if lo > at {
                f(at, lo);
            }
            at = hi;
        }
        if at < x1 {
            f(at, x1);
        }
    }
}

/// Settles the underlines a link effect put at `hover` against the resting underlines placed after
/// them. One that covers the same text as a resting line gives it its colour (every stroke of a
/// double line) and, with an offset or thickness of its own, its place; any other is drawn over
/// what is there. A wavy line marks something about the text, so it is never the one recoloured. `meta` runs parallel to `out`.
#[doc(hidden)]
pub fn settle_link_underlines<M: Copy>(out: &mut Vec<PaintedDeco>, hover: Range<usize>, mut meta: Option<&mut Vec<M>>) {
    if hover.is_empty() || !out[hover.end..].iter().any(PaintedDeco::is_underline) {
        return;
    }
    let resting = hover.end..out.len();
    for h in hover {
        if !out[h].is_underline() {
            continue;
        }
        let (over, under) = out.split_at_mut(resting.start);
        let over = &mut over[h];
        let same = |d: &PaintedDeco| {
            d.is_underline()
                && d.pattern.is_none_or(|p| p.mode != DecoPattern::WAVY)
                && d.line_index == over.line_index
                && (d.rect[0] - over.rect[0]).abs() < 1.5
                && (d.rect[2] - over.rect[2]).abs() < 1.5
        };
        let under = &mut under[..resting.len()];
        let strokes = under.iter().filter(|d| same(d)).count();
        if strokes == 0 {
            // Moved to the end, over the resting lines it crosses.
            let line = std::mem::replace(over, PaintedDeco::nothing());
            out.push(line);
            if let Some(meta) = meta.as_deref_mut() {
                meta.push(meta[h]);
            }
            continue;
        }
        for d in under.iter_mut().filter(|d| same(d)) {
            d.color = over.color;
            if over.own_place && strokes == 1 && d.pattern.is_none() {
                d.take_place(over);
            }
        }
        *over = PaintedDeco::nothing();
    }
    drop_empty(out, 0, meta);
}

/// Replaces every decoration that has ink gaps with the pieces between them, in place in the
/// paint order. `meta` runs parallel to `out`.
#[doc(hidden)]
pub fn split_ink_gaps<M: Copy>(out: &mut Vec<PaintedDeco>, mut meta: Option<&mut Vec<M>>) {
    let Some(first) = out.iter().position(|d| d.ink_gaps.is_some()) else { return };
    let pieces = |d: &PaintedDeco| {
        d.ink_gaps.as_ref().map_or(1, |g| {
            let mut n = 0usize;
            g.for_each_piece(d.rect[0], d.rect[0] + d.rect[2], |_, _| n += 1);
            // A line that is all gap keeps an empty slot, so the fill below never overtakes itself.
            n.max(1)
        })
    };
    let old_len = out.len();
    let new_len = first + out[first..].iter().map(pieces).sum::<usize>();
    out.resize_with(new_len, PaintedDeco::nothing);
    if let Some(meta) = meta.as_deref_mut()
        && let Some(&fill) = meta.first()
    {
        meta.resize(new_len, fill);
    }
    // From the back, so a decoration is read before the ones ahead of it are written over it.
    let mut end = new_len;
    for i in (first..old_len).rev() {
        let mut d = std::mem::replace(&mut out[i], PaintedDeco::nothing());
        let start = end - pieces(&d);
        let tag = meta.as_deref().map(|m| m[i]);
        match d.ink_gaps.take() {
            None => out[start] = d,
            Some(gaps) => {
                let mut at = start;
                gaps.for_each_piece(d.rect[0], d.rect[0] + d.rect[2], |x0, x1| {
                    out[at] = d.piece(x0, x1);
                    at += 1;
                });
            }
        }
        if let (Some(meta), Some(tag)) = (meta.as_deref_mut(), tag) {
            meta[start..end].fill(tag);
        }
        end = start;
    }
    drop_empty(out, first, meta);
}

/// Removes the decorations from `from` on that [`PaintedDeco::nothing`] stands in for.
fn drop_empty<M: Copy>(out: &mut Vec<PaintedDeco>, from: usize, meta: Option<&mut Vec<M>>) {
    let Some(first) = out[from..].iter().position(PaintedDeco::is_nothing).map(|i| from + i) else { return };
    if let Some(meta) = meta {
        let mut kept = first;
        for i in first..out.len() {
            if !out[i].is_nothing() {
                meta[kept] = meta[i];
                kept += 1;
            }
        }
        meta.truncate(kept);
    }
    out.retain(|d| !d.is_nothing());
}

impl PaintedDeco {
    fn piece(&self, x0: f32, x1: f32) -> Self {
        let mut piece = self.clone();
        // A pattern carries on across the gap as if the line had not broken.
        if let Some(p) = &mut piece.pattern {
            p.phase += x0 - self.rect[0];
        }
        (piece.rect[0], piece.rect[2]) = (x0, x1 - x0);
        piece
    }

    /// Moves this line to where `other` is, keeping its horizontal extent.
    #[doc(hidden)]
    pub fn take_place(&mut self, other: &Self) {
        (self.rect[1], self.rect[3]) = (other.rect[1], other.rect[3]);
        self.ink_gaps.clone_from(&other.ink_gaps);
    }

    fn is_nothing(&self) -> bool {
        self.rect == [0.0; 4] && self.color == rune_core::color::Color::TRANSPARENT && self.is_underline()
    }
}
