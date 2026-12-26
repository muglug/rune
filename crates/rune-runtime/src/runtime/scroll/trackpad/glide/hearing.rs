//! What the sizes of a trackpad's events tell of the fingers, where nothing else does.
//!
//! Browsers don't tell of fingers that land or leave, only how far to scroll. There the content
//! coasts by the system's events, as on any other page, and [`Hearing`] tells from their sizes when
//! what is past an end has to spring back. It was tried on recordings of swipes, with and without
//! inertia: the start of every coasting was noticed, some 80 ms late, and next to no fingers were
//! taken for one.

/// Events further apart than this, in seconds, aren't of one swipe.
#[doc(hidden)] pub const QUIET: f64 = 0.1;
/// Coasting is this many events in a row that didn't grow,
const STEADY: u32 = 4;
/// of which this many shrank,
const SHRUNK: u32 = 2;
/// but none by more than to this part and some. Fingers aren't as smooth.
const SMOOTH: f32 = 0.7;
const SOME: f32 = 2.0;
/// It never grows again, so this many events that have grown to this and some are new fingers.
const REGROWN: u32 = 2;
const GROWTH: (f32, f32) = (2.0, 3.0);
/// How many events its speed is taken over.
const RECENT: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)] pub struct Hearing {
    recent: [([f32; 2], f64); RECENT],
    len: usize,
    steady: u32,
    shrunk: u32,
    /// The least size since the content coasts, if it does.
    least: Option<f32>,
    grown: u32,
    /// Whether this swipe has done what it can, and the rest is the system's coasting.
    #[doc(hidden)] pub spent: bool,
}

impl Hearing {
    /// Takes an event. Returns whether another swipe begins with it.
    #[doc(hidden)] pub fn hear(&mut self, by: [f32; 2], time: f64) -> bool {
        let size = |by: [f32; 2]| by[0].abs().max(by[1].abs());
        let now = size(by);
        let last = self.len.checked_sub(1).map(|i| self.recent[i]);
        let turned = |last: [f32; 2]| last[0] * by[0] + last[1] * by[1] < 0.0;
        self.grown = match self.least {
            Some(least) if now > GROWTH.0 * least + GROWTH.1 => self.grown + 1,
            _ => 0,
        };
        let is_new = last.is_none_or(|(_, at)| time - at > QUIET)
            || self.least.is_some() && last.is_some_and(|(by, _)| turned(by))
            || self.grown >= REGROWN;
        if is_new {
            *self = Self::default();
        } else if let Some((last, _)) = last {
            let last = size(last);
            if now <= last && now >= SMOOTH * last - SOME && !turned(self.recent[0].0) {
                self.steady += 1;
                self.shrunk += u32::from(now < last);
            } else {
                (self.steady, self.shrunk) = (0, 0);
            }
            if self.least.is_some() || self.steady >= STEADY && self.shrunk >= SHRUNK {
                self.least = Some(self.least.unwrap_or(now).min(now));
            }
        }
        if self.len == RECENT {
            self.recent.copy_within(1.., 0);
            self.len -= 1;
        }
        self.recent[self.len] = (by, time);
        self.len += 1;
        is_new
    }

    #[doc(hidden)] pub fn coasts(&self) -> bool { self.least.is_some() }

    /// How fast the content has been moving on `axis`, over more than one event as these may come
    /// in pairs. Positive moves the offset on.
    #[doc(hidden)] pub fn speed(&self, axis: usize) -> f64 {
        let recent = &self.recent[..self.len];
        let (Some(first), Some(last)) = (recent.first(), recent.last()) else { return 0.0 };
        let far: f64 = recent.iter().skip(1).map(|(by, _)| -f64::from(by[axis])).sum();
        if last.1 > first.1 { far / (last.1 - first.1) } else { 0.0 }
    }
}
