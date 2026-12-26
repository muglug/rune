//! macOS 27's trackpad laws on live viewports (`trackpad/glide/run.rs`).
use super::glide::{Elastic, Motion};
use super::glide_law_tests::{COASTING, FINGERS};
use super::*;
use crate::el::{col, el, row};
use crate::runtime::scroll_touch::{StretchCurve, TouchHold, TouchScroll};
use crate::{Cx, Direction, El, Env, GesturePhase, OverscrollBehavior, Runtime, ScrollSource, ScrollSpec, WheelEvent};

const DT: f64 = 1.0 / 60.0;

fn id<S: 'static>(rt: &Runtime<S>, key: &str) -> NodeId {
    rt.tree.iter_nodes().find(|n| n.key.as_deref() == Some(key)).expect("missing scroll node").id
}
fn y<S: 'static>(rt: &Runtime<S>, key: &str) -> f64 { rt.scroll.scrolls[&id(rt, key)].offset }
fn x<S: 'static>(rt: &Runtime<S>, key: &str) -> f64 { rt.scroll.scrolls[&id(rt, key)].x.offset }

/// Runs frames until all rests, and returns every place of `key`.
fn settle<S: 'static>(rt: &mut Runtime<S>, key: &str) -> Vec<f64> {
    let mut places = vec![y(rt, key)];
    for _ in 0..400 {
        let moves = rt.frame(DT);
        places.push(y(rt, key));
        if !moves { return places; }
    }
    panic!("never settled: {places:?}");
}

fn glides<S: 'static>(rt: &mut Runtime<S>, at: (f32, f32)) {
    rt.set_trackpad_momentum(true);
    rt.core_mut().set_host_trackpad_momentum(true);
    rt.core_mut().set_host_macos(27);
    rt.frame(0.0);
    rt.pointer_move(at.0, at.1);
}

fn list(behavior: &OverscrollBehavior, _: &mut Cx<OverscrollBehavior>) -> El {
    col().size(300.0, 300.0).child(
        col().key("list").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).overscroll_behavior(*behavior)
            .child(el().w_full().h(6300.0)),
    )
}

fn list_rt(behavior: OverscrollBehavior, at: f32) -> Runtime<OverscrollBehavior> {
    let mut rt = Runtime::new(behavior, list, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (150.0, 150.0));
    if at != 0.0 {
        rt.update(move |_, tx| tx.scroll_to_instant("list", 0.0, at));
        rt.frame(DT);
    }
    rt
}

fn wheel(dx: f32, dy: f32, phase: GesturePhase) -> WheelEvent {
    WheelEvent::new(dx, dy).at(150.0, 150.0).phase(phase).precise(true)
}

/// Fingers land and move the content by `by` for `count` frames.
fn drag<S: 'static>(rt: &mut Runtime<S>, by: f32, count: usize) {
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Began));
    for _ in 0..count {
        rt.frame(DT);
        rt.wheel_event(wheel(0.0, by, GesturePhase::Moved));
    }
}
fn lift<S: 'static>(rt: &mut Runtime<S>) { rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended)); }
fn system_coasts<S: 'static>(rt: &mut Runtime<S>, by: f32) { rt.wheel_event(wheel(0.0, by, GesturePhase::Began)); }

fn near(got: f64, want: f64) { assert!((got - want).abs() < 1e-3, "{got}, expected {want}"); }

#[test]
fn a_pull_stretches_by_the_length_of_the_view_and_springs_back() {
    for end in [0.0, 6000.0] {
        let mut rt = list_rt(OverscrollBehavior::Auto, end as f32);
        let way = if end == 0.0 { 1.0 } else { -1.0 };
        drag(&mut rt, 4.0 * way as f32, 1);
        // There is no dead zone.
        near((end - y(&rt, "list")) * way, Elastic::Heard.stretch(4.0, 300.0));
        for _ in 0..29 {
            rt.frame(DT);
            rt.wheel_event(wheel(0.0, 4.0 * way as f32, GesturePhase::Moved));
        }
        near((end - y(&rt, "list")) * way, Elastic::Heard.stretch(120.0, 300.0));
        let held = y(&rt, "list");
        assert!(!rt.frame(DT) && y(&rt, "list") == held, "held, it stays");
        for _ in 0..12 { rt.frame(DT); }
        lift(&mut rt);
        let places = settle(&mut rt, "list");
        assert_eq!(y(&rt, "list"), end);
        assert!(places.windows(2).all(|p| (p[1] - p[0]) * way >= 0.0), "back without a turn: {places:?}");
        assert!((5..60).contains(&places.len()), "{}", places.len());
    }
}

#[test]
fn it_coasts_by_its_own_law_when_the_system_starts_to() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    let left = y(&rt, "list");
    near(left, 3240.0);
    system_coasts(&mut rt, -24.0);
    near(y(&rt, "list"), left);
    let mut places = vec![left];
    for i in 0..200 {
        // The system's own moves go further, and are not followed.
        rt.wheel_event(wheel(0.0, -(24.0 - i as f32 * 0.2).max(1.0), GesturePhase::Moved));
        let moves = rt.frame(DT);
        places.push(y(&rt, "list"));
        if !moves { break; }
    }
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
    assert!(places.is_sorted() && (30..90).contains(&places.len()), "{} frames", places.len());
    let far = y(&rt, "list") - left;
    // 1200 pt/s, less what the average hasn't caught up with yet.
    assert!((180.0..230.0).contains(&far), "{far}");
    assert!(!rt.frame(DT));
}

#[test]
fn nothing_coasts_unless_the_system_does() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    assert!(!rt.frame(DT));
    // Fingers that are back later than the system would be scroll on, rather than coast.
    for _ in 0..2 { rt.frame(DT); }
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Began));
    rt.wheel_event(wheel(0.0, 10.0, GesturePhase::Moved));
    near(y(&rt, "list"), 3230.0);
    lift(&mut rt);
    assert!(!rt.frame(DT));
}

#[test]
fn a_finger_stops_a_coast_where_it_is() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    system_coasts(&mut rt, -24.0);
    for _ in 0..5 { rt.frame(DT); rt.wheel_event(wheel(0.0, -22.0, GesturePhase::Moved)); }
    let at = y(&rt, "list");
    assert!(at > 3300.0);
    // The system ends its coasting early, and then tells of the fingers.
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
    assert!(!rt.frame(DT));
    near(y(&rt, "list"), at);
    drag(&mut rt, -10.0, 2);
    near(y(&rt, "list"), at + 20.0);
}

#[test]
fn a_coast_bounces_once_off_an_end_and_leaves_the_rest_of_the_system_s_alone() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 400.0);
    drag(&mut rt, 30.0, 10);
    lift(&mut rt);
    system_coasts(&mut rt, 30.0);
    let mut places = vec![];
    for _ in 0..90 {
        rt.wheel_event(wheel(0.0, 25.0, GesturePhase::Moved));
        let _ = rt.frame(DT);
        places.push(y(&rt, "list"));
    }
    let top = places.iter().copied().fold(0.0, f64::min);
    assert!((-30.0..-8.0).contains(&top), "{top}");
    let out = places.iter().position(|&p| p == top).unwrap();
    assert!(places[..out].is_sorted_by(|a, b| a >= b) && places[out..].is_sorted(), "{places:?}");
    assert_eq!(y(&rt, "list"), 0.0);
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
    assert!(!rt.frame(DT));
}

#[test]
fn fingers_catch_a_bounce_and_take_it_back_without_resistance() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 0.0);
    drag(&mut rt, 60.0, 20);
    lift(&mut rt);
    rt.frame(DT);
    let at = y(&rt, "list");
    assert!(at < -20.0, "{at}");
    for _ in 0..2 { rt.frame(DT); }
    let caught = y(&rt, "list");
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Began));
    let _ = rt.frame(DT);
    near(y(&rt, "list"), caught);
    rt.wheel_event(wheel(0.0, -10.0, GesturePhase::Moved));
    near(y(&rt, "list"), caught + 10.0);
    rt.wheel_event(wheel(0.0, -100.0, GesturePhase::Moved));
    near(y(&rt, "list"), caught + 110.0);

    // Caught and let go again without a move, it goes on back.
    drag(&mut rt, 60.0, 20);
    lift(&mut rt);
    for _ in 0..4 { rt.frame(DT); }
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Began));
    lift(&mut rt);
    settle(&mut rt, "list");
    assert_eq!(y(&rt, "list"), 0.0);
}

#[test]
fn reduced_motion_and_no_overscroll_coast_but_never_leave_the_ends() {
    for reduced in [true, false] {
        let mut rt = list_rt(if reduced { OverscrollBehavior::Auto } else { OverscrollBehavior::None }, 400.0);
        if reduced { rt.set_system_reduced_motion(true); rt.frame(0.0); }
        drag(&mut rt, 30.0, 10);
        lift(&mut rt);
        near(y(&rt, "list"), 100.0);
        system_coasts(&mut rt, 30.0);
        rt.frame(DT);
        let on_its_way = y(&rt, "list");
        assert!(on_its_way > 0.0 && on_its_way < 100.0, "coasts: {on_its_way}");
        let places = settle(&mut rt, "list");
        assert!(places.iter().all(|&p| p >= 0.0), "{places:?}");
        assert_eq!(y(&rt, "list"), 0.0);
        rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
        for _ in 0..5 { rt.frame(DT); }
        drag(&mut rt, 50.0, 4);
        assert_eq!(y(&rt, "list"), 0.0);
        // Having pulled at the end costs nothing on the way back.
        rt.wheel_event(wheel(0.0, -15.0, GesturePhase::Moved));
        near(y(&rt, "list"), 15.0);
    }
    // Reduced while it is stretched, it is back at once.
    let mut rt = list_rt(OverscrollBehavior::Auto, 0.0);
    drag(&mut rt, 60.0, 5);
    assert!(y(&rt, "list") < 0.0);
    rt.set_system_reduced_motion(true);
    rt.frame(DT);
    assert_eq!(y(&rt, "list"), 0.0);
}

#[test]
fn other_scrolling_ends_a_coast_and_its_rest_stays_ignored() {
    let coasting = || {
        let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
        drag(&mut rt, -20.0, 12);
        lift(&mut rt);
        system_coasts(&mut rt, -24.0);
        for _ in 0..3 { rt.frame(DT); }
        rt
    };
    // An app's scroll.
    let mut rt = coasting();
    rt.update(|_, tx| tx.scroll_to_instant("list", 0.0, 500.0));
    rt.frame(DT);
    rt.wheel_event(wheel(0.0, -20.0, GesturePhase::Moved));
    rt.frame(DT);
    near(y(&rt, "list"), 500.0);
    // A press.
    let mut rt = coasting();
    let at = y(&rt, "list");
    rt.pointer_down(150.0, 150.0);
    rt.frame(DT);
    rt.wheel_event(wheel(0.0, -20.0, GesturePhase::Moved));
    rt.frame(DT);
    near(y(&rt, "list"), at);
    // The notch of a mouse wheel, which this host knows for one.
    let mut rt = coasting();
    let from = y(&rt, "list");
    rt.core_mut().wheel_event_with_source(WheelEvent::new(0.0, 40.0).at(150.0, 150.0).notch(true), true, false);
    settle(&mut rt, "list");
    // It lands on a whole pixel.
    assert!((y(&rt, "list") - (from - 40.0)).abs() <= 0.5, "{} from {from}", y(&rt, "list"));
    // Before the system starts to coast.
    let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    rt.update(|_, tx| tx.scroll_to_instant("list", 0.0, 500.0));
    rt.frame(0.0);
    system_coasts(&mut rt, -24.0);
    rt.frame(DT);
    near(y(&rt, "list"), 500.0);
}

#[test]
fn only_the_new_laws_change_an_old_system_s_scrolling() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 0.0);
    rt.core_mut().set_host_macos(26);
    rt.wheel_event(wheel(0.0, 120.0, GesturePhase::Began));
    near(y(&rt, "list"), -6.0);
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
    settle(&mut rt, "list");
    rt.core_mut().set_host_macos(27);
    for _ in 0..5 { rt.frame(DT); }
    drag(&mut rt, 120.0, 1);
    near(y(&rt, "list"), -Elastic::Heard.stretch(120.0, 300.0));
    // Without elastic scrolling nothing of either is left.
    rt.set_trackpad_momentum(false);
    assert_eq!(y(&rt, "list"), 0.0);
    rt.wheel_event(wheel(0.0, 120.0, GesturePhase::Moved));
    assert_eq!(y(&rt, "list"), 0.0);
}

#[test]
fn what_moves_it_is_told_apart() {
    fn seen(_: &Vec<ScrollSource>, _: &mut Cx<Vec<ScrollSource>>) -> El {
        col().size(300.0, 300.0).child(
            col().key("list").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: false })
                .on_scroll_offset_state(|s: &mut Vec<ScrollSource>, at, tx| { if s.last() != Some(&at.source) { s.push(at.source); } tx.live_only(); })
                .child(el().w_full().h(6300.0)),
        )
    }
    let mut rt = Runtime::new(vec![], seen, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (150.0, 150.0));
    rt.update(|_, tx| tx.scroll_to_instant("list", 0.0, 400.0));
    rt.frame(DT);
    rt.state.clear();
    drag(&mut rt, 30.0, 10);
    rt.frame(DT);
    lift(&mut rt);
    system_coasts(&mut rt, 30.0);
    settle(&mut rt, "list");
    let got: Vec<_> = rt.state.iter().copied().filter(|&s| s != ScrollSource::None).collect();
    assert_eq!(got, [ScrollSource::Direct, ScrollSource::Momentum, ScrollSource::EdgeReturn]);
}

#[test]
fn a_strip_stretches_and_coasts_either_way_it_runs() {
    for rtl in [false, true] {
        fn strip(rtl: &bool, _: &mut Cx<bool>) -> El {
            let tiles = (0..40).fold(row(), |r, _| r.child(el().w(100.0).h(100.0)));
            let strip = col().key("strip").size(300.0, 100.0).scroll_x().child(tiles);
            col().size(300.0, 100.0).child(if *rtl { strip.dir(Direction::Rtl) } else { strip })
        }
        let mut rt = Runtime::new(rtl, strip, (300.0, 100.0), Env::new(true, 1.0));
        glides(&mut rt, (150.0, 50.0));
        let way = if rtl { -1.0_f32 } else { 1.0 };
        let ev = |dx: f32, phase| WheelEvent::new(dx * way, 0.0).at(150.0, 50.0).phase(phase).precise(true);
        rt.wheel_event(ev(100.0, GesturePhase::Began));
        near(x(&rt, "strip"), -Elastic::Heard.stretch(100.0, 300.0));
        rt.wheel_event(ev(0.0, GesturePhase::Ended));
        for _ in 0..80 { rt.frame(DT); }
        assert_eq!(x(&rt, "strip"), 0.0);
        rt.wheel_event(ev(0.0, GesturePhase::Began));
        for _ in 0..10 { rt.frame(DT); rt.wheel_event(ev(-20.0, GesturePhase::Moved)); }
        near(x(&rt, "strip"), 200.0);
        rt.wheel_event(ev(0.0, GesturePhase::Ended));
        rt.wheel_event(ev(-20.0, GesturePhase::Began));
        for _ in 0..200 { if !rt.frame(DT) { break; } }
        assert!((330.0..430.0).contains(&x(&rt, "strip")), "rtl={rtl}: {}", x(&rt, "strip"));
    }
}

fn nested(_: &(), _: &mut Cx<()>) -> El {
    col().size(300.0, 300.0).child(
        col().key("outer").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).child(
            col().w_full().h(3000.0)
                .child(col().key("inner").w_full().h(250.0).scroll(ScrollSpec { stick_bottom: false }).child(el().w_full().h(600.0))),
        ),
    )
}

#[test]
fn a_swipe_goes_to_the_viewport_with_room_and_stays_with_it() {
    let mut rt = Runtime::new((), nested, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (150.0, 150.0));
    drag(&mut rt, -50.0, 9);
    // Latched, it stretches the inner one rather than going on to the outer.
    near(y(&rt, "inner"), 350.0 + Elastic::Heard.stretch(100.0, 250.0));
    assert_eq!(y(&rt, "outer"), 0.0);
    for _ in 0..8 { rt.frame(DT); }
    lift(&mut rt);
    settle(&mut rt, "inner");
    assert_eq!(y(&rt, "inner"), 350.0);
    // The next one has no room there.
    drag(&mut rt, -50.0, 2);
    assert_eq!((y(&rt, "inner"), y(&rt, "outer")), (350.0, 100.0));
}

#[test]
fn a_bounce_goes_on_while_fingers_scroll_another_viewport() {
    fn two(_: &(), _: &mut Cx<()>) -> El {
        let list = |key: &str| col().key(key).size(150.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).child(el().w_full().h(1500.0));
        row().size(300.0, 300.0).child(list("a")).child(list("b"))
    }
    let mut rt = Runtime::new((), two, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (75.0, 150.0));
    let ev = |at: f32, dy: f32, phase| WheelEvent::new(0.0, dy).at(at, 150.0).phase(phase).precise(true);
    rt.wheel_event(ev(75.0, 400.0, GesturePhase::Began));
    for _ in 0..8 { rt.frame(DT); }
    rt.wheel_event(ev(75.0, 0.0, GesturePhase::Ended));
    for _ in 0..4 { rt.frame(DT); }
    let a = y(&rt, "a");
    assert!(a < -5.0, "{a}");
    rt.pointer_move(225.0, 150.0);
    rt.wheel_event(ev(225.0, -40.0, GesturePhase::Began));
    near(y(&rt, "b"), 40.0);
    near(y(&rt, "a"), a);
    rt.wheel_event(ev(225.0, 0.0, GesturePhase::Ended));
    settle(&mut rt, "a");
    assert_eq!(y(&rt, "a"), 0.0);
    near(y(&rt, "b"), 40.0);
}

fn chat(rows: &usize, _: &mut Cx<usize>) -> El {
    col().size(300.0, 300.0).child(
        col().key("chat").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: true }).child(el().w_full().h(*rows as f32 * 40.0)),
    )
}

#[test]
fn a_chat_lets_go_of_its_end_and_takes_it_again() {
    let mut rt = Runtime::new(50, chat, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (150.0, 150.0));
    settle(&mut rt, "chat");
    let pinned = |rt: &Runtime<usize>| rt.scroll.scrolls[&id(rt, "chat")].pinned();
    let end = y(&rt, "chat");
    assert!(pinned(&rt));
    // The least move up lets go.
    drag(&mut rt, 0.4, 1);
    assert!(!pinned(&rt));
    for _ in 0..3 { rt.frame(DT); rt.wheel_event(wheel(0.0, 30.0, GesturePhase::Moved)); }
    lift(&mut rt);
    settle(&mut rt, "chat");
    rt.update(|s, _| *s += 5);
    settle(&mut rt, "chat");
    assert!(y(&rt, "chat") < end, "stays where it was read");
    // A coast to the end takes it again, bounce and all.
    drag(&mut rt, -60.0, 6);
    lift(&mut rt);
    system_coasts(&mut rt, -60.0);
    settle(&mut rt, "chat");
    let end = rt.scroll.scrolls[&id(&rt, "chat")].max;
    assert_eq!(y(&rt, "chat"), end);
    assert!(pinned(&rt));
    rt.wheel_event(wheel(0.0, 0.0, GesturePhase::Ended));
    // A row that comes while it is stretched past its end takes the stretch along.
    for _ in 0..5 { rt.frame(DT); }
    drag(&mut rt, -60.0, 8);
    for _ in 0..8 { rt.frame(DT); }
    lift(&mut rt);
    for _ in 0..3 { rt.frame(DT); }
    rt.update(|s, _| *s += 1);
    settle(&mut rt, "chat");
    assert_eq!(y(&rt, "chat"), rt.scroll.scrolls[&id(&rt, "chat")].max);
    assert!(pinned(&rt));
}

#[test]
fn a_list_that_measures_rows_above_keeps_a_stretch_and_a_coast() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 3000.0);
    let list = id(&rt, "list");
    let shift = |rt: &mut Runtime<OverscrollBehavior>, by: f64| scroll_offset::shift_scroll_anchor(
        &mut rt.scroll.scrolls, rt.pointer.touch_scroll_mut(), list, false, by, OverscrollBehavior::Auto,
    );
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    system_coasts(&mut rt, -24.0);
    for _ in 0..3 { rt.frame(DT); }
    let (at, speed) = (y(&rt, "list"), rt.scroll.trackpad_state().glide.motion);
    shift(&mut rt, 70.0);
    near(y(&rt, "list"), at + 70.0);
    assert_eq!(rt.scroll.trackpad_state().glide.motion, speed);
    rt.frame(DT);
    assert!(y(&rt, "list") > at + 70.0, "it goes on");

    let mut rt = list_rt(OverscrollBehavior::Auto, 0.0);
    drag(&mut rt, 120.0, 1);
    assert!(matches!(TouchScroll::hold_for(rt.pointer.touch_scroll(), list, false), TouchHold::Active(StretchCurve::Glide { .. })));
    shift(&mut rt, 40.0);
    near(y(&rt, "list"), -Elastic::Heard.stretch(80.0, 300.0));
}

#[test]
fn a_gesture_lost_midway_leaves_nothing_stretched() {
    let mut rt = list_rt(OverscrollBehavior::Auto, 0.0);
    drag(&mut rt, 60.0, 5);
    rt.core_mut().wheel_lost();
    settle(&mut rt, "list");
    assert_eq!(y(&rt, "list"), 0.0);
    assert!(!rt.core().has_active_trackpad_scroll());
    assert_eq!(rt.scroll.trackpad_state().glide.motion, Motion::Still);
}

#[test]
fn a_wheel_handler_that_declines_changes_nothing() {
    fn heard(_: &usize, _: &mut Cx<usize>) -> El {
        col().size(300.0, 300.0)
            .on_wheel(|heard: &mut usize, _, tx| { *heard += 1; tx.live_only(); false })
            .child(col().key("list").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).child(el().w_full().h(6300.0)))
    }
    // A frame for every event, and all of the swipe's end and the coast's start in one.
    let ends = [true, false].map(|apart| {
        let mut rt = Runtime::new(0, heard, (300.0, 300.0), Env::new(true, 1.0));
        glides(&mut rt, (150.0, 150.0));
        drag(&mut rt, -20.0, 12);
        lift(&mut rt);
        if apart { rt.frame(0.0); }
        system_coasts(&mut rt, -20.0);
        rt.wheel_event(wheel(0.0, -20.0, GesturePhase::Moved));
        settle(&mut rt, "list");
        assert!(rt.state > 0);
        y(&rt, "list")
    });
    assert!((400.0..480.0).contains(&ends[0]), "{ends:?}");
    assert!((ends[0] - ends[1]).abs() < 1.0, "{ends:?}");

    // A handler that takes the swipe keeps its coast, too: nothing here starts one.
    fn takes(_: &(), _: &mut Cx<()>) -> El {
        col().key("list").size(300.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).on_wheel(|_: &mut (), _, _| true).child(el().w_full().h(6300.0))
    }
    let mut rt = Runtime::new((), takes, (300.0, 300.0), Env::new(true, 1.0));
    glides(&mut rt, (150.0, 150.0));
    drag(&mut rt, -20.0, 12);
    lift(&mut rt);
    system_coasts(&mut rt, -20.0);
    for _ in 0..10 { rt.frame(DT); }
    assert_eq!(y(&rt, "list"), 0.0);
}

/// A browser's events: nothing but how far.
fn unheard(rt: &mut Runtime<OverscrollBehavior>, dx: f32, dy: f32) -> bool {
    rt.core_mut().web_wheel_event(WheelEvent::new(dx, dy).at(150.0, 150.0).precise(true)).1
}

fn web_rt(at: f32) -> Runtime<OverscrollBehavior> {
    let mut rt = Runtime::new(OverscrollBehavior::Auto, list, (300.0, 300.0), Env::new(true, 1.0));
    rt.set_trackpad_momentum(true);
    rt.core_mut().set_unheard_trackpad(true);
    rt.frame(0.0);
    rt.pointer_move(150.0, 150.0);
    rt.update(move |_, tx| tx.scroll_to_instant("list", 0.0, at));
    rt.frame(DT);
    rt
}

#[test]
fn a_browser_s_swipe_bounces_once() {
    const FRAME: f64 = 1.0 / 120.0;
    for (from, moves) in [(700.0, true), (0.0, true), (0.0, false)] {
        let mut rt = web_rt(from);
        let mut places = vec![];
        let coasting: &[f32] = if moves { COASTING } else { &[] };
        for &by in FINGERS.iter().chain(coasting) {
            rt.frame(FRAME);
            assert!(unheard(&mut rt, 0.0, by), "the swipe is Rune's");
            places.push(y(&rt, "list"));
        }
        for _ in 0..200 { let m = rt.frame(FRAME); places.push(y(&rt, "list")); if !m { break; } }
        let top = places.iter().copied().fold(0.0, f64::min);
        assert!((-80.0..-9.0).contains(&top), "{top}");
        let out = places.iter().position(|&p| p == top).unwrap();
        assert!(places[..out].is_sorted_by(|a, b| a >= b) && places[out..].is_sorted(), "from {from}: {places:.1?}");
        assert_eq!(y(&rt, "list"), 0.0);
        assert!(!rt.core().has_active_trackpad_scroll());
    }
}

#[test]
fn a_browser_s_next_swipe_goes_to_what_is_under_the_pointer() {
    fn two(_: &(), _: &mut Cx<()>) -> El {
        let list = |key: &str| col().key(key).size(150.0, 300.0).scroll(ScrollSpec { stick_bottom: false }).child(el().w_full().h(1500.0));
        row().size(300.0, 300.0).child(list("a")).child(list("b"))
    }
    let mut rt = Runtime::new((), two, (300.0, 300.0), Env::new(true, 1.0));
    rt.set_trackpad_momentum(true);
    rt.core_mut().set_unheard_trackpad(true);
    rt.frame(0.0);
    for (at, key) in [(75.0, "a"), (225.0, "b")] {
        rt.pointer_move(at, 150.0);
        for _ in 0..4 {
            rt.frame(DT);
            rt.core_mut().web_wheel_event(WheelEvent::new(0.0, -30.0).at(at, 150.0).precise(true));
        }
        near(y(&rt, key), 120.0);
        for _ in 0..12 { rt.frame(DT); }
    }
    near(y(&rt, "a"), 120.0);
}

#[test]
fn a_browser_keeps_its_sideways_swipes_and_an_app_its_choice() {
    // Back and forward, over a list that only scrolls up and down.
    let mut rt = web_rt(0.0);
    assert!(!unheard(&mut rt, 30.0, 0.0));
    assert!(!unheard(&mut rt, 30.0, 4.0));
    assert_eq!(y(&rt, "list"), 0.0);
    // Without elastic scrolling, what can't scroll stays the page's.
    let mut rt = web_rt(0.0);
    rt.set_trackpad_momentum(false);
    assert!(!unheard(&mut rt, 0.0, 30.0));
    let mut rt = web_rt(0.0);
    rt.set_system_reduced_motion(true);
    rt.frame(0.0);
    assert!(!unheard(&mut rt, 0.0, 30.0));
}
