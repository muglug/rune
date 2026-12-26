//! Trackpad scrolling as macOS 27's own scroll views do it, for hosts that report where fingers
//! land and leave and when the system starts to coast.
//!
//! The laws were fitted to recordings of PDFKit's view (the one in Preview). It coasts by a law of
//! its own, a good deal less far than the events the system sends to other apps after the fingers
//! left. Of those events only the first counts, which doesn't come when the user turned inertia
//! off, and the last, which comes early when a finger stops the content.
//!
//! Each law is the closed-form solution of an autonomous differential equation, so stepping it a
//! frame at a time gives the same path at any frame rate, wherever a commit moved the content or
//! its ends in between.
//!
//! [`Glide`] is the state: what the fingers do ([`Gesture`]) and how content they left moves
//! ([`Motion`]). `glide/run.rs` applies it to the viewports. Browsers tell of no fingers;
//! `glide/hearing.rs` infers them there.

#[doc(hidden)] pub mod hearing;
#[doc(hidden)] pub mod run;
#[doc(hidden)] pub mod unheard;

use crate::NodeId;
use hearing::{Hearing, QUIET};

/// The first macOS whose scroll views follow these laws.
#[doc(hidden)] pub const FIRST_MACOS: u32 = 27;

/// AppKit's `NSScrollingBehaviorHyperbolicCoefficientTrackpad`.
const GIVE: f64 = 0.075;
/// How fast a stretch springs back, per second.
const SPRING: f64 = 12.5;
/// How much of its speed carries content past an edge.
const IMPACT: f64 = 0.31;
/// Coasting content loses `DRAG * v + FRICTION * sqrt(v)` of its speed `v` per second.
const DRAG: f64 = 1.4;
const FRICTION: f64 = 103.0;
/// The weight of the latest move in the speed that the fingers leave behind.
const RECENT: f64 = 0.2;
/// Fingers that rested this long, in seconds, leave none.
const RESTED: f64 = 0.1;
/// The system starts to coast this soon after the fingers left, in seconds, if it does. It was
/// under 0.01 in recordings, and no fingers are back as fast.
#[doc(hidden)] pub const PROMPT: f64 = 0.03;
/// How long a stretch the fingers flung back waits for that, by the time of the frames.
#[doc(hidden)] pub const PATIENCE: f64 = 0.06;
/// The system's coasting fades to moves this small, unless a finger stops it.
const FADED: f32 = 2.0;
/// A stretch this small is over.
const LANDED: f64 = 0.25;
/// Overflow under this many points doesn't scroll.
const SCROLLS: f64 = 0.5;

/// Whether scroll views of macOS `major` follow these laws.
#[doc(hidden)] pub const fn follows(major: u32) -> bool { major >= FIRST_MACOS }

/// What holds content at its ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[doc(hidden)] pub enum Elastic {
    /// As the system's own scroll views have it.
    #[default]
    Heard,
    /// Stiffer, for a browser: that fingers left is noticed late there, and the system's coasting
    /// is harder than the law's here, so with the same give content would go up to twice as far.
    Unheard,
}

impl Elastic {
    const fn give(self) -> f64 { match self { Self::Heard => GIVE, Self::Unheard => 0.045 } }
    #[doc(hidden)] pub const fn spring(self) -> f64 { match self { Self::Heard => SPRING, Self::Unheard => 18.0 } }

    /// How far content stretches when pulled `pull` past an end of a view `view` long.
    #[doc(hidden)] pub fn stretch(self, pull: f64, view: f64) -> f64 {
        pull * self.give() / (1.0 + pull.abs() * self.give() / view)
    }

    /// The pull behind a stretch.
    #[doc(hidden)] pub fn pull(self, stretch: f64, view: f64) -> f64 {
        // It never quite gets as far as the length of the view.
        let stretch = stretch.clamp(-0.99 * view, 0.99 * view);
        stretch / self.give() / (1.0 - stretch.abs() / view)
    }

    /// The velocity of a stretch of `past` let go at `speed`: its way back is the spring's alone.
    fn launch(self, past: f64, speed: f64) -> f64 {
        (if past * speed > 0.0 { IMPACT * speed } else { 0.0 }) - self.spring() * past
    }
}

/// How far content that starts at `speed` has come after `t` seconds, and its speed then.
#[doc(hidden)] pub fn coast(speed: f64, t: f64) -> (f64, f64) {
    // In terms of the square root of the speed the law is linear.
    let (b, k) = (DRAG / 2.0, FRICTION / DRAG);
    let whole = speed.abs().sqrt() + k;
    let t = t.min((whole / k).ln() / b);
    let left = (-b * t).exp();
    let far = whole * whole * (1.0 - left * left) / (2.0 * b) - 2.0 * k * whole * (1.0 - left) / b + k * k * t;
    let root = (whole * left - k).max(0.0);
    (far.copysign(speed), (root * root).copysign(speed))
}

/// How far content that starts at `speed` coasts in all.
#[doc(hidden)] pub fn coast_distance(speed: f64) -> f64 { coast(speed, f64::INFINITY).0 }

/// How content moves once the fingers left it. Speeds are in points of offset per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)] pub enum Motion {
    #[default]
    Still,
    /// Flung back while stretched, and to coast on if the system does within `left` seconds.
    Waiting { left: f64 },
    Coasting { speed: f64 },
    /// Past an end, or on its way there; `speed` is the stretch's own.
    Springing { speed: f64 },
}

impl Motion {
    #[doc(hidden)] pub fn is_moving(self) -> bool { self != Self::Still }

    #[doc(hidden)] pub fn speed(self) -> f64 {
        match self { Self::Coasting { speed } | Self::Springing { speed } => speed, _ => 0.0 }
    }

    /// Moves content at `at` of `0.0..=max` on by `dt` seconds, past its ends only if it `bounces`.
    #[doc(hidden)] pub fn step(self, at: &mut f64, max: f64, mut dt: f64, elastic: Elastic, bounces: bool) -> Self {
        let mut motion = self;
        if !bounces {
            let end = at.clamp(0.0, max);
            let was_past = *at != end;
            *at = end;
            if was_past && !matches!(motion, Self::Coasting { .. }) || matches!(motion, Self::Springing { .. } | Self::Waiting { .. }) {
                return Self::Still;
            }
        }
        let past = |at: f64| at - at.clamp(0.0, max);
        loop {
            motion = match motion {
                Self::Still => return motion,
                Self::Waiting { left } if left > dt => return Self::Waiting { left: left - dt },
                Self::Waiting { left } => {
                    dt -= left;
                    Self::Springing { speed: elastic.launch(past(*at), 0.0) }
                }
                Self::Coasting { speed } => {
                    // The ends may have moved since the last step.
                    if past(*at) * speed > 0.0 || speed == 0.0 && past(*at) != 0.0 {
                        motion = Self::Springing { speed: elastic.launch(past(*at), 0.0) };
                        continue;
                    }
                    let (far, left) = coast(speed, dt);
                    let end = if speed > 0.0 { max } else { 0.0 };
                    if (*at + far - end) * speed <= 0.0 {
                        *at += far;
                        if left != 0.0 { return Self::Coasting { speed: left }; }
                        // It can stop short of an end it was flung back to.
                        if past(*at) == 0.0 { return Self::Still; }
                        return Self::Springing { speed: elastic.launch(past(*at), 0.0) };
                    }
                    // Find when it got to the end, for the same bounce at any frame rate.
                    let (mut before, mut after) = (0.0, dt);
                    for _ in 0..40 {
                        let middle = f64::midpoint(before, after);
                        if (*at + coast(speed, middle).0 - end) * speed > 0.0 { after = middle } else { before = middle }
                    }
                    *at = end;
                    if !bounces { return Self::Still; }
                    let speed = coast(speed, after).1;
                    dt -= after;
                    // Too little to tell from the end itself: it goes past in the next step.
                    if dt * speed.abs() < 1e-3 { return Self::Coasting { speed }; }
                    Self::Springing { speed: IMPACT * speed }
                }
                Self::Springing { speed } => {
                    let from = past(*at);
                    // A commit brought its content to where it is.
                    if from == 0.0 && dt <= 0.0 || from == 0.0 && speed == 0.0 { return Self::Still; }
                    let (end, spring) = (*at - from, elastic.spring());
                    let b = speed + spring * from;
                    let decay = (-spring * dt).exp();
                    let to = (from + b * dt) * decay;
                    let speed = (speed - spring * b * dt) * decay;
                    if from * to < 0.0 || to.abs() < LANDED && to * speed <= 0.0 {
                        *at = end;
                        return Self::Still;
                    }
                    *at = end + to;
                    return Self::Springing { speed };
                }
            };
        }
    }
}

/// What the fingers do, or did last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)] pub enum Gesture {
    /// Nothing that scrolls here.
    #[default]
    Idle,
    /// They landed, and haven't scrolled yet.
    Landed { at: f64 },
    /// They scroll a viewport.
    Panning { id: NodeId, horizontal: bool, speed: f64, heard: f64, caught: bool },
    /// They left it at `speed`.
    Lifted { id: NodeId, horizontal: bool, speed: f64, at: f64 },
    /// The system tells of its own coasting, last of a move this large. The content doesn't
    /// follow it.
    System { last: f32 },
}

/// How a viewport lets go of the fingers.
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)] pub struct Release {
    #[doc(hidden)] pub id: NodeId,
    #[doc(hidden)] pub horizontal: bool,
    #[doc(hidden)] pub motion: Motion,
}

/// What a landing means for a viewport.
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)] pub enum Landing {
    Fingers,
    /// The system starts to coast: the viewport goes on at `speed`, unless that is nothing.
    System { id: NodeId, horizontal: bool, speed: f64 },
}

/// Trackpad scrolling by these laws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)] pub struct Glide {
    /// Whether the host's scroll views follow them.
    #[doc(hidden)] pub on: bool,
    #[doc(hidden)] pub gesture: Gesture,
    #[doc(hidden)] pub motion: Motion,
    /// What a browser's events tell of the fingers, where nothing else does.
    #[doc(hidden)] pub hearing: Option<Hearing>,
    /// The time of the event being applied.
    time: f64,
}

impl Glide {
    #[doc(hidden)] pub const OFF: Self = Self {
        on: false,
        gesture: Gesture::Idle,
        motion: Motion::Still,
        hearing: None,
        time: 0.0,
    };

    #[doc(hidden)] pub fn elastic(&self) -> Elastic {
        if self.hearing.is_some() { Elastic::Unheard } else { Elastic::Heard }
    }

    /// The event about to be applied happened at `time`.
    #[doc(hidden)] pub fn hear(&mut self, time: f64) { if time.is_finite() { self.time = time; } }

    #[doc(hidden)] pub fn time(&self) -> f64 { self.time }

    #[doc(hidden)] pub fn is_active(&self) -> bool {
        !matches!(self.gesture, Gesture::Idle | Gesture::Lifted { .. })
    }

    #[doc(hidden)] pub fn panning(&self, horizontal: bool) -> Option<NodeId> {
        match self.gesture {
            Gesture::Panning { id, horizontal: h, .. } if h == horizontal => Some(id),
            _ => None,
        }
    }

    /// Whether a gesture that begins at `time` is the system's coasting rather than another swipe,
    /// if a swipe ended here.
    #[doc(hidden)] pub fn is_prompt(&self, time: f64) -> Option<bool> {
        match self.gesture {
            Gesture::Lifted { at, .. } => Some(time - at <= PROMPT),
            _ => None,
        }
    }

    /// A gesture begins at `time`.
    #[doc(hidden)] pub fn land(&mut self, time: f64) -> Landing {
        self.hear(time);
        if self.is_prompt(time) == Some(true)
            && let Gesture::Lifted { id, horizontal, speed, .. } = self.gesture
        {
            self.gesture = Gesture::System { last: 0.0 };
            return Landing::System { id, horizontal, speed };
        }
        self.gesture = Gesture::Landed { at: time };
        Landing::Fingers
    }

    /// Takes a move of the system's coasting. Returns whether it was one.
    #[doc(hidden)] pub fn system_moves(&mut self, by: [f32; 2]) -> bool {
        let Gesture::System { last } = &mut self.gesture else { return false };
        let size = by[0].abs().max(by[1].abs());
        if size > 0.0 { *last = size; }
        true
    }

    /// The system's coasting ended. Returns whether a finger stopped it.
    #[doc(hidden)] pub fn system_ends(&mut self) -> bool {
        let Gesture::System { last } = self.gesture else { return false };
        self.gesture = Gesture::Idle;
        last > FADED
    }

    /// The fingers move the content of viewport `id` by `by`, from `at` of `0.0..=max`, in a view
    /// `view` long. Returns where to.
    #[doc(hidden)] pub fn drag(&mut self, id: NodeId, horizontal: bool, by: f64, at: f64, max: f64, view: f64, bounces: bool) -> f64 {
        let end = at.clamp(0.0, max);
        let past = at - end;
        let (mut speed, heard, mut caught) = match self.gesture {
            Gesture::Panning { id: cur, horizontal: h, speed, heard, caught } if cur == id && h == horizontal => (speed, heard, caught),
            Gesture::Landed { at } => (0.0, at, past != 0.0),
            _ => (0.0, self.time, past != 0.0),
        };
        let gap = self.time - heard;
        if gap > RESTED { speed = 0.0; }
        speed += RECENT * (by / gap.max(1e-3) - speed);
        let elastic = self.elastic();
        let to = if max < SCROLLS {
            end
        } else {
            // What the fingers have pulled, as if nothing resisted. Fingers that catch a bounce and
            // take the content back in do so without the resistance, or nothing would seem to happen.
            let returns = caught && past * by < 0.0;
            let pulled = if returns { past + by } else { elastic.pull(past, view) + by };
            let to = end + pulled;
            let landing = to.clamp(0.0, max);
            if !bounces { landing } else if returns && past * pulled > 0.0 { to } else { landing + elastic.stretch(to - landing, view) }
        };
        caught &= to < 0.0 || to > max;
        self.gesture = Gesture::Panning { id, horizontal, speed, heard: self.time, caught };
        to
    }

    /// The fingers leave content at `at` of `0.0..=max`, or the gesture is cancelled.
    #[doc(hidden)] pub fn lift(&mut self, time: f64, cancelled: bool, at: f64, max: f64) -> Option<Release> {
        let Gesture::Panning { id, horizontal, speed, heard, .. } = self.gesture else { return None };
        let scrolls = !cancelled && max >= SCROLLS && time - heard <= RESTED;
        let speed = if scrolls && speed.is_finite() { speed } else { 0.0 };
        self.gesture = if cancelled { Gesture::Idle } else { Gesture::Lifted { id, horizontal, speed, at: time } };
        let past = at - at.clamp(0.0, max);
        let returns = past * speed < 0.0 && speed.abs() > self.elastic().spring() * past.abs();
        let motion = if past == 0.0 {
            Motion::Still
        } else if returns {
            Motion::Waiting { left: PATIENCE }
        } else {
            Motion::Springing { speed: self.elastic().launch(past, speed) }
        };
        Some(Release { id, horizontal, motion })
    }

    /// Something else scrolled viewport `id`, as a key: its content goes on by none of this.
    #[doc(hidden)] pub fn interrupted(&mut self, id: NodeId, horizontal: bool) {
        match &mut self.gesture {
            // Fingers still down scroll on from there.
            Gesture::Panning { id: cur, horizontal: h, heard, .. } if *cur == id && *h == horizontal => {
                self.gesture = Gesture::Landed { at: *heard };
            }
            Gesture::Lifted { id: cur, horizontal: h, speed, .. } if *cur == id && *h == horizontal => *speed = 0.0,
            _ => {}
        }
    }

    /// The pointer pressed: what coasts stops, and what is stretched only springs back.
    #[doc(hidden)] pub fn pressed(&mut self) {
        if let Gesture::Lifted { speed, .. } = &mut self.gesture { *speed = 0.0; }
        if self.motion.is_moving() { self.motion = Motion::Springing { speed: 0.0 }; }
    }

    /// Forgets the speed of the fingers.
    #[doc(hidden)] pub fn rest(&mut self) {
        if let Gesture::Panning { speed, .. } = &mut self.gesture { *speed = 0.0; }
    }

    /// The host lost the gesture, or it isn't this one's any more.
    #[doc(hidden)] pub fn forget(&mut self) {
        self.gesture = Gesture::Idle;
        if let Some(hearing) = &mut self.hearing { *hearing = Hearing::default(); }
    }

    /// Whether fingers a browser doesn't tell of have been quiet for so long that they left.
    #[doc(hidden)] pub fn is_quiet(&self, now: f64) -> bool {
        self.hearing.is_some() && matches!(self.gesture, Gesture::Panning { heard, .. } if now - heard > QUIET)
    }

    /// What a browser's coasting makes of a stretch of `past`, which was `before` this move:
    /// how it springs back if the fingers left it. The offset grows by `sign` times what the
    /// content moves back.
    #[doc(hidden)] pub fn unheard_release(&self, axis: usize, sign: f64, before: f64, past: f64, view: f64) -> Option<Motion> {
        let hearing = self.hearing.as_ref()?;
        let speed = sign * hearing.speed(axis);
        if !hearing.coasts() || past * speed <= 0.0 { return None; }
        let elastic = self.elastic();
        let speed = if before == 0.0 {
            speed
        } else {
            // The fingers left a little ago, so go on as fast as it was seen to move.
            let give = elastic.give() * (1.0 - past.abs() / view).powi(2);
            (speed * give + elastic.spring() * past) / IMPACT
        };
        Some(Motion::Springing { speed: elastic.launch(past, speed) })
    }
}
