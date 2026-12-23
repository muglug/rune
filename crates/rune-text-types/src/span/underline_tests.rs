use super::UnderlineGeom;

fn auto(pt: f32, scale: f32) -> (f32, f32) {
    let g = UnderlineGeom::new(pt * scale, scale, None, None);
    (g.gap, g.thickness)
}

/// `(gap, thickness)` in device px, measured in Chrome at device scale 2.
#[test]
fn auto_geometry_matches_chrome_at_every_measured_size() {
    for (pt, want) in [
        (9.0, (1.0, 1.0)),
        (13.0, (2.0, 2.0)),
        (15.0, (2.0, 3.0)),
        (18.0, (2.0, 3.0)),
        (22.0, (3.0, 4.0)),
        (28.0, (3.0, 5.0)),
        (40.0, (4.0, 8.0)),
        (64.0, (7.0, 12.0)),
    ] {
        assert_eq!(auto(pt, 2.0), want, "{pt} pt at 2x");
    }
    for (pt, want) in [(13.0, (1.0, 1.0)), (15.0, (1.0, 1.0)), (22.0, (2.0, 2.0)), (40.0, (2.0, 4.0)), (64.0, (4.0, 6.0))] {
        assert_eq!(auto(pt, 1.0), want, "{pt} pt at 1x");
    }
}

#[test]
fn explicit_lengths_round_as_chrome_rounds_them() {
    // 20 pt at 2x; the gap follows an explicit thickness.
    for (pt, want) in [(0.2, (1.0, 1.0)), (1.2, (1.0, 2.0)), (1.25, (2.0, 3.0)), (3.0, (3.0, 6.0))] {
        let g = UnderlineGeom::new(40.0, 2.0, None, Some(pt));
        assert_eq!((g.gap, g.thickness), want, "thickness {pt}");
    }
    for (pt, gap) in [(0.0, 0.0), (1.0, 2.0), (1.2, 2.0), (1.3, 3.0), (4.0, 8.0), (-3.0, -6.0)] {
        let g = UnderlineGeom::new(40.0, 2.0, Some(pt), None);
        assert_eq!((g.gap, g.thickness), (gap, 4.0), "offset {pt}");
    }
}

#[test]
fn fractional_scales_keep_exact_sizes_on_their_pixel() {
    // 15 pt at 4/3 is 20 px, and must not tip over to a 2 px gap on float error.
    assert_eq!(auto(15.0, 4.0 / 3.0), (1.0, 2.0));
    assert_eq!(auto(24.0, 1.666_666_7), (2.0, 4.0));
}

#[test]
fn degenerate_sizes_still_draw_a_line() {
    for px in [0.0, -4.0, f32::NAN, f32::INFINITY] {
        let g = UnderlineGeom::new(px, 1.0, None, None);
        assert_eq!((g.gap, g.thickness), (1.0, 1.0), "{px}");
    }
}
