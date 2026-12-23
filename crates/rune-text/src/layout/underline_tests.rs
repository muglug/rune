use rune_core::color::Color;
use rune_core::tok::TextStyle;

use super::*;
use crate::{PaintedDeco, Span, TextSystem};

const INTER: &[u8] = include_bytes!("../../../rune/assets/Inter-Regular.ttf");
const PLEX_MONO: &[u8] = include_bytes!("../../../rune/assets/IBMPlexMono-Regular.ttf");

/// The baseline and geometry of the underline through `byte`, by looking at every byte of `line`.
pub(crate) fn reference_underline(line: &LineView<'_>, spans: &[&Span], byte: u32, scale: f32) -> (f32, crate::UnderlineGeom) {
    let colour = |b: u32| spans.iter().rev().find(|s| s.start <= b && b < s.end).and_then(|s| s.underline);
    let r = line.text_range();
    let (mut a, mut b) = (byte, byte + 1);
    while a > r.start as u32 && colour(a - 1) == colour(byte) { a -= 1; }
    while b < r.end as u32 && colour(b) == colour(byte) { b += 1; }
    let mut tally: Vec<(f32, f32, usize)> = Vec::new();
    for gr in line.glyph_runs() {
        let n = gr.text_range().filter(|&i| (a as usize..b as usize).contains(&i)).count();
        match tally.iter_mut().find(|t| (t.0, t.1) == (gr.font_size(), gr.baseline())) {
            Some(t) => t.2 += n,
            None => tally.push((gr.font_size(), gr.baseline(), n)),
        }
    }
    let most = tally.iter().map(|t| t.2).max().unwrap();
    let &(size, baseline, _) = tally.iter().find(|t| t.2 == most).unwrap();
    (baseline, crate::UnderlineGeom::new(size, scale, None, None))
}

/// Where Chrome puts an underline that sets nothing: px from the baseline to its top, and its
/// thickness.
fn chrome(px: f32) -> (f32, f32) {
    ((px / 20.0).ceil().max(1.0), (px / 10.0).floor().max(1.0))
}

#[test]
fn every_kind_of_underline_sits_where_chrome_draws_it() {
    let text = "nnnnn";
    let mut post = Vec::new();
    for (bytes, family) in [(INTER, "Inter"), (PLEX_MONO, "IBM Plex Mono")] {
        let mut ts = TextSystem::new(&[bytes], (family, family));
        for scale in [1.0, 2.0] {
            for size in 13..=64 {
                let size = size as f32;
                let at = format!("{family} {size}@{scale}");
                let spans = [Span::new(0, text.len()).underline(Color::BLACK)];
                let layout = ts.layout_rich(text, &spans, TextStyle::new(size, 400.0), scale, None);
                let line = layout.get(0).unwrap();
                let base = (7.0 + line.metrics().baseline).round();
                let rows = |d: &PaintedDeco| (d.rect[1] - base, d.rect[3]);

                let mut span = Vec::new();
                ts.decorations_with_rings(&layout, &spans, &[], 0.0, scale, [0.0, 7.0], &mut span);
                let mut styled = Vec::new();
                ts.styled_decorations(&layout, &[], &[TextDecoration::underline(0..5)], Color::BLACK, scale, [0.0, 7.0], &mut styled);
                assert_eq!((span.len(), styled.len()), (1, 1), "{at}");
                let paint = LinkPaint::new().underline(Color::BLACK);
                let link = LineUnderline::new(&layout, &line, 0, &UnderlineLine::new(&line), (0, 5), scale, UnderlineStyle::from(&paint));
                let link = (link.top(7.0) - base, link.thickness());

                let (gap, thickness) = chrome(size * scale);
                assert_eq!(rows(&span[0]), (gap, thickness), "{at}");
                assert_eq!(rows(&styled[0]), (gap, thickness), "{at}");
                assert_eq!(link, (gap, thickness), "{at}");
            }
        }
        let layout = ts.layout_rich(text, &[], TextStyle::new(100.0, 400.0), 1.0, None);
        let fm = layout.get(0).unwrap().glyph_runs().next().unwrap().run().font_metrics();
        post.push((fm.underline_offset, fm.underline_size));
    }
    assert_ne!(post[0], post[1], "the fonts ask for different underlines, and neither is listened to");
}

#[test]
fn a_link_with_an_offset_and_thickness_matches_a_decoration_with_them() {
    let mut ts = TextSystem::new(&[INTER], ("Inter", "Inter"));
    for scale in [1.0, 1.5, 2.0] {
        let layout = ts.layout_rich("nngnn", &[], TextStyle::new(28.0, 400.0), scale, None);
        let line = layout.get(0).unwrap();
        for (offset, thickness) in [(4.0, 2.0), (1.5, 1.0), (0.0, 3.0)] {
            let deco = TextDecoration::underline(0..5).offset(offset).thickness(thickness);
            let paint = LinkPaint::new().underline(Color::BLACK).underline_offset(offset).underline_thickness(thickness);
            let sizes = UnderlineLine::new(&line);
            let link = LineUnderline::new(&layout, &line, 0, &sizes, (0, 5), scale, UnderlineStyle::from(&paint));
            let mut out = Vec::new();
            ts.styled_decorations(&layout, &[], &[deco], Color::BLACK, scale, [3.0, 0.0], &mut out);
            assert_eq!((out[0].rect[1], out[0].rect[3]), (link.top(0.0), link.thickness()));
            assert_eq!(out[0].rect[1], line.metrics().baseline.round() + (offset * scale).round());
            assert_eq!(out[0].ink_gaps, link.ink_gaps(3.0));
        }
    }
}
