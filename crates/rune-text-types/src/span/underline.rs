//! Where an underline sits and how thick it is: one rule for `Span`, `LinkPaint` and
//! `TextDecoration` underlines, so the same text gets the same line whichever draws it.

/// An underline's top edge and thickness in whole device px, relative to the rounded baseline.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnderlineGeom {
    /// From the baseline down to the line's top edge.
    pub gap: f32,
    pub thickness: f32,
    /// The thickness before it was rounded to whole px.
    pub exact: f32,
}

impl UnderlineGeom {
    /// The geometry Chrome gives an underline of text `font_px` device px tall, from the size alone:
    /// the font's `post` metrics play no part, so the line stays put when a font is swapped.
    ///
    /// Unset, the thickness is a tenth of the size rounded down and the gap half of that tenth
    /// rounded up. `offset_pt` is a length from the baseline to the line's top (CSS
    /// `text-underline-offset`) and `thickness_pt` a stroke width (CSS `text-decoration-thickness`),
    /// both rounded to whole device px at `scale`.
    pub fn new(font_px: f32, scale: f32, offset_pt: Option<f32>, thickness_pt: Option<f32>) -> Self {
        // Keeps a size such as `15.0 * 1.333_333_4` on the whole pixel it is meant to land on.
        const SLACK: f32 = 1e-3;
        let whole = |v: f32| if v.is_finite() { v } else { 1.0 };
        let (stroke, thickness, exact) = match thickness_pt {
            Some(pt) => {
                let t = whole((pt * scale).round()).max(1.0);
                (t, t, pt * scale)
            }
            None => {
                let t = whole(font_px / 10.0);
                let thickness = (t + SLACK).floor().max(1.0);
                (t, thickness, t.max(1.0))
            }
        };
        let gap = match offset_pt {
            Some(pt) => whole((pt * scale).round()),
            None => (stroke * 0.5 - SLACK).ceil().max(1.0),
        };
        Self { gap, thickness, exact }
    }

    /// The line's top edge for text whose baseline is at `baseline` device px. Glyphs draw from the
    /// rounded baseline, so the line keeps its distance from them wherever the text sits.
    #[inline]
    pub fn top(self, baseline: f32) -> f32 {
        baseline.round() + self.gap
    }
}

#[cfg(test)]
#[path = "underline_tests.rs"]
mod tests;
