use std::rc::Rc;

use rune_core::color::Color;
use rune_core::tok::TextStyle;

use super::*;
use crate::{InkGaps, LinkPaint, PaintedDeco, Span, TextDecoration, TextSystem, UnderlineGeom, settle_link_underlines, split_ink_gaps};

const RED: Color = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
const BLUE: Color = Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };

/// A closed outline in y-up units, as a font gives it.
fn crossing(band: [f32; 2], lean: f32, points: &[[f32; 2]]) -> Option<[f32; 2]> {
    let mut sink = BandSink::new(band, lean);
    sink.move_to(points[0][0], points[0][1]);
    for p in &points[1..] {
        sink.line_to(p[0], p[1]);
    }
    sink.close();
    sink.finish()
}

fn near(got: Option<[f32; 2]>, want: [f32; 2]) {
    let got = got.expect("ink");
    assert!((got[0] - want[0]).abs() < 0.02 && (got[1] - want[1]).abs() < 0.02, "{got:?} != {want:?}");
}

#[test]
fn a_band_sees_only_the_ink_inside_its_rows() {
    let stem = [[4.0, 10.0], [6.0, 10.0], [6.0, -8.0], [4.0, -8.0]];
    near(crossing([2.0, 4.0], 0.0, &stem), [4.0, 6.0]);
    assert_eq!(crossing([9.0, 11.0], 0.0, &stem), None);
    // Sitting on the baseline is not crossing a line below it.
    assert_eq!(crossing([1.0, 2.0], 0.0, &[[0.0, 0.0], [5.0, 0.0], [5.0, 9.0], [0.0, 9.0]]), None);
    // Ink wholly between the rows counts, though no edge crosses either.
    near(crossing([2.0, 8.0], 0.0, &[[1.0, -4.0], [3.0, -4.0], [3.0, -5.0], [1.0, -5.0]]), [1.0, 3.0]);
    // A synthetic slant leans ink below the baseline to the left.
    near(crossing([2.0, 4.0], 0.5, &stem), [2.0, 5.0]);
}

#[test]
fn curves_cross_the_band_where_they_are_drawn() {
    // The curve dips to y = -4 at x = 5; at y = -3 it is 5 ± 2.5 wide.
    let mut quad = BandSink::new([3.0, 3.5], 0.0);
    quad.move_to(0.0, 0.0);
    quad.quad_to(5.0, -8.0, 10.0, 0.0);
    near(quad.finish(), [2.5, 7.5]);
    // The same curve as a cubic.
    let mut cubic = BandSink::new([3.0, 3.5], 0.0);
    cubic.move_to(0.0, 0.0);
    cubic.curve_to(10.0 / 3.0, -16.0 / 3.0, 20.0 / 3.0, -16.0 / 3.0, 10.0, 0.0);
    near(cubic.finish(), [2.5, 7.5]);
}

#[test]
fn gaps_join_across_slivers_and_run_off_the_ends() {
    let gaps = |spans: &[[f32; 2]], pad| merge(&mut spans.to_vec(), [0.0, 100.0], pad).map(|g| g.to_vec());
    assert_eq!(gaps(&[], 2.0), None);
    assert_eq!(gaps(&[[40.0, 50.0], [20.0, 30.0]], 2.0), Some(vec![[18.0, 32.0], [38.0, 52.0]]));
    // 1.5 px would be left between them, under half of the 4 px clearance.
    assert_eq!(gaps(&[[20.0, 30.0], [39.5, 50.0]], 4.0), Some(vec![[16.0, 54.0]]));
    assert_eq!(gaps(&[[4.5, 10.0], [90.0, 95.5]], 4.0), Some(vec![[-1.0, 14.0], [86.0, 101.0]]));
}

#[test]
fn caches_stay_bounded_and_keep_what_is_used() {
    let mut gens: Gens<u32, u32> = Gens::default();
    for k in 0..100 {
        gens.insert(k, k, 8);
        assert_eq!(gens.get(&0, 8), Some(0), "an entry in use survives turnover at {k}");
        assert!(gens.young.len() <= 8 && gens.old.len() <= 8);
    }
    assert_eq!(gens.get(&50, 8), None);
}

fn lines(ts: &TextSystem, layout: &BrokenParagraph, spans: &[Span], scale: f32, x: f32) -> Vec<PaintedDeco> {
    let mut out = Vec::new();
    ts.decorations_with_rings(layout, spans, &[], 0.0, scale, [x, 0.0], &mut out);
    split_ink_gaps::<()>(&mut out, None);
    out
}

fn underline_of(ts: &mut TextSystem, text: &str, size: f32, scale: f32) -> (Rc<BrokenParagraph>, Vec<PaintedDeco>) {
    let spans = [Span::new(0, text.len()).underline(RED)];
    let layout = ts.layout_rich(text, &spans, TextStyle::new(size, 400.0), scale, None);
    let out = lines(ts, &layout, &spans, scale, 0.0);
    (layout, out)
}

#[test]
fn an_underline_breaks_around_a_descender_and_nothing_else() {
    let mut ts = TextSystem::default();
    for scale in [1.0, 1.25, 2.0] {
        for size in [13.0, 15.0, 28.0, 40.0, 64.0] {
            let (layout, whole) = underline_of(&mut ts, "nnnnn", size, scale);
            assert_eq!(whole.len(), 1, "nnnnn at {size}@{scale}");
            assert_eq!(whole[0].rect[0], 0.0);
            assert!((whole[0].rect[2] - layout.width).abs() <= 1.0);

            let (layout, cut) = underline_of(&mut ts, "nngnn", size, scale);
            assert_eq!(cut.len(), 2, "nngnn at {size}@{scale}: {:?}", cut.iter().map(|d| d.rect).collect::<Vec<_>>());
            let (l, r) = (cut[0].rect, cut[1].rect);
            let g = layout.get(0).unwrap().visual_clusters().nth(2).map(|c| c.x1 - c.x0).unwrap();
            let gap = r[0] - (l[0] + l[2]);
            let geom = UnderlineGeom::new(size * scale, scale, None, None);
            assert_eq!([l[1], l[3]], [r[1], r[3]], "both pieces share their rows");
            assert_eq!(l[3], geom.thickness);
            assert!(gap > 0.5 * g && gap <= g + 2.0 * geom.thickness + 2.0, "{size}@{scale}: gap {gap}, g {g}");
            assert!(cut.iter().all(|d| d.rect[0].fract() == 0.0 && d.rect[2].fract() == 0.0));
        }
    }
}

#[test]
fn cjk_keeps_an_unbroken_line_beside_latin_that_breaks() {
    let mut ts = TextSystem::default();
    for text in ["日本語の文字", "한국어 글자", "中文字符，标点。", "ㄅㄆㄇㄈ"] {
        let (_, out) = underline_of(&mut ts, text, 28.0, 2.0);
        for w in out.windows(2) {
            assert_eq!(w[0].rect[0] + w[0].rect[2], w[1].rect[0], "{text} has a gap");
        }
    }
    let (_, mixed) = underline_of(&mut ts, "日本g語", 28.0, 2.0);
    let gaps = mixed.windows(2).filter(|w| w[0].rect[0] + w[0].rect[2] < w[1].rect[0]).count();
    assert_eq!(gaps, 1, "only the g breaks the line");
}

#[test]
fn slashes_and_underscores_do_not_break_the_line() {
    let mut ts = TextSystem::default();
    for text in ["nn/nn", "nn\\nn", "nn_nn"] {
        assert_eq!(underline_of(&mut ts, text, 28.0, 2.0).1.len(), 1, "{text}");
    }
    assert_eq!(underline_of(&mut ts, "nn(nn", 28.0, 2.0).1.len(), 2);
}

#[test]
fn ink_has_to_reach_half_a_pixel_into_the_line() {
    let mut ts = TextSystem::default();
    let layout = ts.layout_rich("n|n", &[], TextStyle::new(40.0, 400.0), 2.0, None);
    let line = layout.get(0).unwrap();
    let base = line.metrics().baseline;
    let broken = |top: f32| line_gaps(&layout, &line, 0, [0, 3], base, [top, top + 8.0], 2.0).is_some();
    // The bar's foot, to within a tenth of a pixel.
    let foot = (0..400).map(|i| i as f32 * 0.1).find(|&y| !broken(y)).expect("the bar ends") + MIN_REACH;
    assert!(foot > 4.0);
    assert!(broken(foot - 0.7) && !broken(foot - 0.3));
}

#[test]
fn decorations_can_opt_out_and_strikes_never_break() {
    let mut ts = TextSystem::default();
    let text = "nngnn";
    let layout = ts.layout_rich(text, &[], TextStyle::new(28.0, 400.0), 2.0, None);
    let count = |d: TextDecoration| {
        let mut out = Vec::new();
        ts.styled_decorations(&layout, &[], &[d], RED, 2.0, [0.0, 0.0], &mut out);
        let whole = out.len();
        split_ink_gaps::<()>(&mut out, None);
        (whole, out.len())
    };
    assert_eq!(count(TextDecoration::underline(0..5)), (1, 2));
    assert_eq!(count(TextDecoration::underline(0..5).skip_ink(false)), (1, 1));
    assert_eq!(count(TextDecoration::underline(0..5).double()), (2, 4));
    assert_eq!(count(TextDecoration::underline(0..5).dotted()), (1, 2));
    assert_eq!(count(TextDecoration::underline(0..5).dashed()), (1, 2));
    // A wavy line is whole unless it asks to break, whichever is set first.
    assert_eq!(count(TextDecoration::underline(0..5).wavy()), (1, 1));
    assert_eq!(count(TextDecoration::underline(0..5).wavy().skip_ink(true)), (1, 2));
    assert_eq!(count(TextDecoration::underline(0..5).skip_ink(true).wavy()), (1, 2));
    assert_eq!(count(TextDecoration::strikethrough(0..5)), (1, 1));
    // Clear of the ink, there is nothing to break for.
    assert_eq!(count(TextDecoration::underline(0..5).offset(14.0)), (1, 1));
}

#[test]
fn a_pattern_carries_on_across_its_gap() {
    let mut ts = TextSystem::default();
    let layout = ts.layout_rich("nngnn", &[], TextStyle::new(40.0, 400.0), 2.0, None);
    let mut out = Vec::new();
    ts.styled_decorations(&layout, &[], &[TextDecoration::underline(0..5).dashed()], RED, 2.0, [3.0, 0.0], &mut out);
    let phase = out[0].pattern.unwrap().phase;
    split_ink_gaps::<()>(&mut out, None);
    assert_eq!(out.len(), 2);
    assert_eq!(out[0].pattern.unwrap().phase, phase);
    assert_eq!(out[1].pattern.unwrap().phase, phase + out[1].rect[0] - out[0].rect[0]);
}

#[test]
fn a_repaint_measures_no_glyph_again() {
    let mut ts = TextSystem::default();
    let spans = [Span::new(0, 11).underline(RED)];
    let layout = ts.layout_rich("gypsy query", &spans, TextStyle::new(15.0, 400.0), 2.0, None);
    ts.ensure_layout_id(&layout);
    take_glyphs_measured();
    let first = lines(&ts, &layout, &spans, 2.0, 0.0);
    let measured = take_glyphs_measured();
    assert!(measured > 0 && measured <= 9, "each distinct glyph once, not {measured}");
    // Another place, another colour: the same gaps.
    let moved = lines(&ts, &layout, &[Span::new(0, 11).underline(BLUE)], 2.0, 40.0);
    assert_eq!(take_glyphs_measured(), 0);
    assert_eq!(first.len(), moved.len());
    for (a, b) in first.iter().zip(&moved) {
        assert_eq!((a.rect[0] + 40.0, a.rect[2]), (b.rect[0], b.rect[2]));
    }
}

#[test]
fn a_link_in_two_weights_gets_one_height_and_one_set_of_gaps() {
    let mut ts = TextSystem::default();
    let text = "jumpy page";
    let spans = [Span::new(0, 5).underline(RED).bold(), Span::new(5, 10).underline(RED).size(22.0)];
    let layout = ts.layout_rich(text, &spans, TextStyle::new(13.0, 400.0), 2.0, None);
    let out = lines(&ts, &layout, &spans, 2.0, 0.0);
    assert!(out.iter().all(|d| d.rect[1] == out[0].rect[1] && d.rect[3] == out[0].rect[3]));

    let line = layout.get(0).unwrap();
    let sizes = crate::UnderlineLine::new(&line);
    let paint = LinkPaint::new().underline(BLUE);
    let link = crate::LineUnderline::new(&layout, &line, 0, &sizes, (0, 10), 2.0, crate::UnderlineStyle::from(&paint));
    assert_eq!((link.top(0.0), link.thickness()), (out[0].rect[1], out[0].rect[3]));
    let mut pieces = Vec::new();
    link.ink_gaps(0.0).unwrap().for_each_piece(0.0, sizes.end().round(), |a, b| pieces.push([a, b]));
    let mut joined: Vec<[f32; 2]> = Vec::new();
    for d in &out {
        let [a, b] = [d.rect[0], d.rect[0] + d.rect[2]];
        match joined.last_mut() {
            Some(last) if last[1] == a => last[1] = b,
            _ => joined.push([a, b]),
        }
    }
    assert_eq!(joined, pieces);
}

fn line_at(x: f32, w: f32, y: f32, color: Color) -> PaintedDeco {
    PaintedDeco::with_corners(crate::Deco { rect: [x, y, w, 2.0], color, radius: 0.0 }, None, [0.0; 4], 0).as_underline()
}

#[test]
fn splitting_keeps_order_and_drops_a_line_that_is_all_gap() {
    let gaps = |g: &[[f32; 2]]| Some(InkGaps { origin_x: 0.0, gaps: Rc::from(g) });
    let mut out = vec![line_at(0.0, 10.0, 1.0, RED), line_at(0.0, 30.0, 2.0, RED), line_at(4.0, 6.0, 3.0, RED), line_at(0.0, 5.0, 4.0, RED)];
    out[1].ink_gaps = gaps(&[[5.0, 8.0], [20.0, 25.0]]);
    out[2].ink_gaps = gaps(&[[0.0, 40.0]]);
    let mut meta = vec!['a', 'b', 'c', 'd'];
    split_ink_gaps(&mut out, Some(&mut meta));
    assert_eq!(meta, ['a', 'b', 'b', 'b', 'd']);
    let got: Vec<_> = out.iter().map(|d| (d.rect[0], d.rect[2], d.rect[1])).collect();
    assert_eq!(got, [(0.0, 10.0, 1.0), (0.0, 5.0, 2.0), (8.0, 12.0, 2.0), (25.0, 5.0, 2.0), (0.0, 5.0, 4.0)]);
}

#[test]
fn a_hover_line_recolours_the_resting_one_or_is_drawn_over_it() {
    // Over both strokes of a double line.
    let mut out = vec![line_at(0.0, 30.0, 2.0, BLUE), line_at(0.2, 30.0, 2.0, RED), line_at(0.2, 30.0, 6.0, RED)];
    let mut meta = vec!['h', 'r', 'r'];
    settle_link_underlines(&mut out, 0..1, Some(&mut meta));
    assert_eq!(meta, ['r', 'r']);
    assert!(out.iter().all(|d| d.color == BLUE));
    assert_eq!([out[0].rect[1], out[1].rect[1]], [2.0, 6.0]);

    // With its own offset it also moves the line.
    let mut out = vec![line_at(0.0, 30.0, 5.0, BLUE), line_at(0.0, 30.0, 2.0, RED)];
    out[0].own_place = true;
    settle_link_underlines::<()>(&mut out, 0..1, None);
    assert_eq!((out.len(), out[0].rect[1], out[0].color), (1, 5.0, BLUE));

    // A wavy line is a mark on the text, not the link's own line.
    let mut out = vec![line_at(0.0, 30.0, 2.0, BLUE), line_at(0.0, 30.0, 2.0, RED)];
    out[1].pattern = Some(crate::DecoPattern { mode: crate::DecoPattern::WAVY, thickness: 1.0, period: 6.0, aux: 1.0, phase: 0.0 });
    settle_link_underlines::<()>(&mut out, 0..1, None);
    assert_eq!([out[0].color, out[1].color], [RED, BLUE]);

    // Over part of a longer line it goes on top.
    let mut out = vec![line_at(10.0, 5.0, 2.0, BLUE), line_at(0.0, 30.0, 2.0, RED)];
    let mut meta = vec!['h', 'r'];
    settle_link_underlines(&mut out, 0..1, Some(&mut meta));
    assert_eq!(meta, ['r', 'h']);
    assert_eq!([out[0].color, out[1].color], [RED, BLUE]);
}
