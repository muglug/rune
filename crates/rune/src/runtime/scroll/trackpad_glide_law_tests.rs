//! The laws of `trackpad/glide.rs`, against recordings of PDFKit's view on macOS 27.
use super::glide::hearing::Hearing;
use super::glide::{Elastic, Gesture, Glide, Landing, Motion, PATIENCE, coast, coast_distance, follows};
use crate::NodeId;

const FRAME: f64 = 1.0 / 120.0;
const VIEW: f64 = 600.0;
const MAX: f64 = 10_000.0;
const ID: NodeId = NodeId(7);

/// Fingers on content at `at`.
struct Hand { glide: Glide, at: f64, max: f64, time: f64 }

impl Hand {
    fn on(at: f64) -> Self {
        let mut glide = Glide::OFF;
        assert_eq!(glide.land(0.0), Landing::Fingers);
        Self { glide, at, max: MAX, time: 0.0 }
    }

    /// Moves the offset by `by` for each of `count` events, a frame apart.
    fn drag(&mut self, by: f64, count: usize) {
        for _ in 0..count {
            self.time += FRAME;
            self.glide.hear(self.time);
            self.at = self.glide.drag(ID, false, by, self.at, self.max, VIEW, true);
        }
    }

    fn lift(&mut self) -> Motion {
        self.glide.lift(self.time, false, self.at, self.max).expect("fingers panned").motion
    }

    fn coast(&mut self) -> Motion {
        let Landing::System { speed, .. } = self.glide.land(self.time + 0.008) else { panic!("prompt") };
        Motion::Coasting { speed }
    }

    /// Every place it comes to at `rate` frames a second.
    fn run(&mut self, mut motion: Motion, rate: f64) -> Vec<f64> {
        let mut places = vec![self.at];
        while motion.is_moving() {
            motion = motion.step(&mut self.at, self.max, 1.0 / rate, Elastic::Heard, true);
            places.push(self.at);
            assert!(places.len() < 5000, "never comes to rest: {motion:?}");
        }
        places
    }
}

#[test]
fn only_new_systems_follow_these_laws() {
    assert!(!follows(0) && !follows(15) && !follows(26));
    assert!(follows(27) && follows(28));
}

#[test]
fn stretches_as_appkit_does() {
    // By `_NSHyperbolicElasticDeltaForReboundDelta`.
    for (pulled, stretched) in [(10.0, 0.749_063_670), (400.0, 28.571_428_571), (1200.0, 78.260_869_565)] {
        assert!((Elastic::Heard.stretch(pulled, VIEW) - stretched).abs() < 1e-6);
        assert!((Elastic::Heard.stretch(-pulled, VIEW) + stretched).abs() < 1e-6);
        assert!((Elastic::Heard.pull(stretched, VIEW) - pulled).abs() < 1e-5);
    }
    let mut h = Hand::on(0.0);
    h.drag(-10.0, 40);
    assert!((h.at + 28.57).abs() < 0.01, "{}", h.at);
}

#[test]
fn coasts_as_far_as_recorded() {
    for (speed, seconds, distance) in [
        (1005.0, 0.392, 155.0),
        (1774.0, 0.558, 340.0),
        (4575.0, 0.633, 1166.0),
        (7281.0, 0.458, 1850.0),
        (4040.0, 0.792, 1015.0),
        (13791.0, 0.592, 4140.0),
    ] {
        let (far, left) = coast(speed, seconds);
        assert!((far / distance - 1.0).abs() < 0.04, "{far} for {distance}");
        assert!((coast(-speed, seconds).0 + far).abs() < 1e-9);
        // A frame at a time it comes just as far.
        let (mut sum, mut v) = (0.0, speed);
        for _ in 0..60 {
            let (d, l) = coast(v, seconds / 60.0);
            (sum, v) = (sum + d, l);
        }
        assert!((sum - far).abs() < 1e-6 && (v - left).abs() < 1e-6);
        assert!(coast_distance(speed) >= far && coast_distance(speed).is_finite());
    }
}

#[test]
fn a_swipe_coasts_to_a_stop() {
    let mut h = Hand::on(3000.0);
    h.drag(10.0, 20);
    assert!((h.at - 3200.0).abs() < 1e-6);
    assert_eq!(h.lift(), Motion::Still);
    let motion = h.coast();
    let places = h.run(motion, 120.0);
    assert!(places.is_sorted());
    // As AppKit's own does after the same events.
    assert!((h.at - 3400.0).abs() < 8.0, "{}", h.at);
    assert!((0.5..1.2).contains(&(places.len() as f64 * FRAME)), "{}", places.len());
}

#[test]
fn fingers_that_rest_leave_no_speed() {
    let mut h = Hand::on(3000.0);
    h.drag(10.0, 20);
    h.time += 0.2;
    assert_eq!(h.lift(), Motion::Still);
    assert_eq!(h.coast(), Motion::Coasting { speed: 0.0 });
}

#[test]
fn what_begins_later_is_another_swipe() {
    let mut h = Hand::on(3000.0);
    h.drag(10.0, 20);
    h.lift();
    assert_eq!(h.glide.is_prompt(h.time + 0.008), Some(true));
    assert_eq!(h.glide.is_prompt(h.time + 0.04), Some(false));
    assert_eq!(h.glide.land(h.time + 0.04), Landing::Fingers);
}

#[test]
fn a_stretch_flung_back_waits_for_the_system_and_then_returns() {
    let mut h = Hand::on(0.0);
    h.drag(-10.0, 4);
    h.drag(10.0, 3);
    let motion = h.lift();
    assert_eq!(motion, Motion::Waiting { left: PATIENCE });
    let mut at = h.at;
    assert!(at < 0.0);
    assert!(matches!(motion.step(&mut at, MAX, 0.02, Elastic::Heard, true), Motion::Waiting { .. }));
    assert_eq!(at, h.at);
    assert_eq!(h.run(motion, 120.0).last(), Some(&0.0));
}

#[test]
fn a_finger_stops_a_coast() {
    for (last, stops) in [(-20.0, true), (-1.0, false)] {
        let mut h = Hand::on(3000.0);
        h.drag(10.0, 20);
        h.lift();
        h.coast();
        assert!(h.glide.system_moves([0.0, last]));
        assert!(h.glide.system_moves([0.0, 0.0]));
        assert_eq!(h.glide.system_ends(), stops);
        assert_eq!(h.glide.gesture, Gesture::Idle);
        assert!(!h.glide.system_moves([0.0, last]));
    }
}

#[test]
fn a_coast_bounces_off_the_edge_the_same_at_any_frame_rate() {
    let furthest = |rate: f64| {
        let mut h = Hand::on(300.0);
        h.drag(-30.0, 6);
        h.lift();
        let motion = h.coast();
        let places = h.run(motion, rate);
        assert_eq!(h.at, 0.0);
        places.into_iter().fold(0.0, f64::min)
    };
    let (slow, fast) = (furthest(60.0), furthest(240.0));
    assert!((slow - fast).abs() < 0.5, "{slow} {fast}");
    assert!((-32.0..-18.0).contains(&fast), "{fast}");
    // Not only its height: frames at 60 a second are every fourth of those at 240.
    let path = |rate| { let mut h = Hand::on(20.0); h.run(Motion::Coasting { speed: -3000.0 }, rate) };
    let (slow, fast) = (path(60.0), path(240.0));
    for (i, &at) in slow.iter().enumerate().take(12) {
        assert!((at - fast[i * 4]).abs() < 1e-3, "frame {i}: {at} {}", fast[i * 4]);
    }
}

#[test]
fn a_swipe_that_catches_a_bounce_goes_with_the_fingers() {
    let mut h = Hand::on(0.0);
    h.drag(-10.0, 40);
    let motion = h.lift();
    motion.step(&mut h.at, MAX, 0.05, Elastic::Heard, true);
    let from = h.at;
    assert!(from < -20.0);
    assert_eq!(h.glide.land(h.time + 0.05), Landing::Fingers);
    h.time += 0.05;
    h.drag(10.0, 10);
    assert!((h.at - (from + 100.0)).abs() < 0.01, "{}", h.at);
}

#[test]
fn pushing_back_without_lifting_retraces_the_stretch() {
    let mut h = Hand::on(0.0);
    h.drag(-10.0, 40);
    h.drag(10.0, 20);
    assert!((h.at + Elastic::Heard.stretch(200.0, VIEW)).abs() < 1e-6);
    h.drag(10.0, 30);
    assert!((h.at - 100.0).abs() < 1e-6);
}

#[test]
fn nothing_moves_where_everything_shows() {
    let mut h = Hand::on(0.0);
    h.max = 0.0;
    h.drag(-10.0, 20);
    assert_eq!((h.at, h.lift()), (0.0, Motion::Still));
}

#[test]
fn without_bounce_it_coasts_and_stops_at_the_end() {
    let mut at = 300.0;
    let mut motion = Motion::Coasting { speed: -4000.0 };
    let mut frames = 0;
    while motion.is_moving() {
        motion = motion.step(&mut at, MAX, FRAME, Elastic::Heard, false);
        assert!(at >= 0.0);
        frames += 1;
    }
    assert!(at == 0.0 && frames > 5, "{at} after {frames}");
    // A stretch left from when it bounced is over at once.
    let mut at = -20.0;
    assert_eq!(Motion::Springing { speed: 0.0 }.step(&mut at, MAX, 0.0, Elastic::Heard, false), Motion::Still);
    assert_eq!(at, 0.0);
}

#[test]
fn ends_that_move_under_a_coast_or_a_bounce_are_where_it_lands() {
    // The end came nearer than the content, which springs back to it.
    let (mut at, mut motion) = (800.0, Motion::Coasting { speed: 2000.0 });
    motion = motion.step(&mut at, 1000.0, FRAME, Elastic::Heard, true);
    while motion.is_moving() { motion = motion.step(&mut at, 700.0, FRAME, Elastic::Heard, true); }
    assert_eq!(at, 700.0);
    // A new row put the content where it was going.
    let mut at = 50.0;
    assert_eq!(Motion::Springing { speed: 100.0 }.step(&mut at, 1000.0, 0.0, Elastic::Heard, true), Motion::Still);
    assert_eq!(at, 50.0);
}

/// A swipe as it was recorded: moves of the fingers, and then of the system's coasting.
#[rustfmt::skip]
pub(super) const FINGERS: &[f32] = &[1.0, 5.0, 9.0, 26.0, 32.0, 35.0, 39.0, 41.0, 32.0, 28.0, 25.0, 28.0, 25.0];
#[rustfmt::skip]
pub(super) const COASTING: &[f32] = &[
    52.0, 57.0, 60.0, 58.0, 58.0, 56.0, 56.0, 53.0, 53.0, 50.0, 50.0, 49.0, 47.0, 46.0, 46.0,
    45.0, 43.0, 41.0, 40.0, 40.0, 38.0, 38.0, 36.0, 34.0, 34.0, 32.0, 32.0, 30.0, 30.0, 28.0,
    27.0, 27.0, 26.0, 25.0, 24.0, 23.0, 21.0, 21.0, 21.0, 20.0, 19.0, 17.0, 17.0, 17.0, 17.0,
    15.0, 15.0, 13.0, 13.0, 13.0, 13.0, 11.0, 11.0, 11.0, 10.0, 10.0, 10.0, 8.0, 8.0, 8.0, 8.0,
    7.0, 7.0, 7.0, 7.0, 6.0, 6.0, 6.0, 5.0, 5.0, 5.0, 5.0, 5.0, 4.0, 4.0, 4.0, 4.0, 4.0,
];

#[test]
fn hearing_tells_coasting_from_fingers() {
    let mut hearing = Hearing::default();
    let mut time = 0.0;
    let mut hear = |hearing: &mut Hearing, by: f32| { time += FRAME; hearing.hear([0.0, by], time) };
    assert!(hear(&mut hearing, FINGERS[0]), "the first begins a swipe");
    for &by in &FINGERS[1..] {
        assert!(!hear(&mut hearing, by));
        assert!(!hearing.coasts());
    }
    let late = COASTING.iter().position(|&by| { assert!(!hear(&mut hearing, by)); hearing.coasts() }).expect("noticed");
    assert!(late < 12, "noticed after {late}");
    assert!(hearing.speed(1) < -5000.0, "{}", hearing.speed(1));
    // The other way are new fingers at once, and so are ones that grow after it faded.
    assert!(hear(&mut hearing, -8.0));
}
