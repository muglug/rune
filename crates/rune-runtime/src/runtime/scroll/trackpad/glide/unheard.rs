//! [`Glide`] in a browser on a Mac, which tells how far to scroll but nothing of the fingers.
//!
//! Content follows every delta, the system's coasting included, as on any page. Only what goes past
//! an end is different: [`Hearing`] tells when the fingers left it, and from then on the deltas of
//! that swipe move nothing.
//!
//! Whether a swipe is Rune's or the page's is decided before this, at its first delta
//! (`RuntimeCore::web_wheel_event`). A vertical one over a viewport is Rune's also at that viewport's
//! end, or nothing would stretch. A sideways one that starts at an end stays the browser's, for
//! which it means to go back or forward.

use super::*;
use crate::machine::Attempt;
use crate::runtime::gesture_dispatch::WheelStart;
use crate::runtime::RuntimeCore;

impl RuntimeCore {
    /// Stretches content past its ends in a browser on a Mac, if the app asks for it
    /// (`App::trackpad_momentum`). For a canvas that is the whole page: in one inside a page,
    /// what scrolls no further in Rune has to scroll that.
    #[doc(hidden)] pub fn set_unheard_trackpad(&mut self, yes: bool) {
        if self.glide().hearing.is_some() == yes { return; }
        self.cancel_glide_clamped();
        self.scroll.trackpad_mut().glide.hearing = yes.then(Hearing::default);
    }

    #[doc(hidden)] pub fn unheard_trackpad(&self) -> bool { self.glide().hearing.is_some() }

    /// Whether `ev` moves by [`Glide::hearing`].
    #[doc(hidden)] pub fn is_unheard_wheel(&self, ev: crate::WheelEvent, phased: bool) -> bool {
        !phased && ev.precise && !ev.notch && self.scroll.trackpad_momentum() && self.glide().hearing.is_some()
    }

    /// Whether the vertical viewport under an unphased web delta stretches where it can't scroll.
    #[doc(hidden)] pub fn stretches_unheard(&self, ev: crate::WheelEvent, phased: bool, start: WheelStart) -> bool {
        self.is_unheard_wheel(ev, phased)
            && self.scroll_at_axis_from(ev.x, ev.y, false, start).is_some_and(|id| self.glide_bounces(id, false))
    }

    /// Moves what is under the pointer by a delta that doesn't tell of the fingers.
    #[doc(hidden)] pub fn unheard_wheel(&mut self, gesture: Attempt, ev: crate::WheelEvent, horizontal: bool, by: [f32; 2], start: WheelStart) {
        self.wheel_input_begins();
        let axis = usize::from(!horizontal);
        let time = self.glide().time();
        let Some(hearing) = self.glide_mut().hearing.as_mut() else { return };
        let is_new = hearing.hear(by, time);
        if !is_new && hearing.spent { return; }
        // It may be over another viewport than the last.
        if is_new { self.glide_mut().gesture = Gesture::Idle; }
        let target = if horizontal {
            self.host_pan_target_x(gesture, ev.x, ev.y, false, start).map(|id| (id, true))
        } else {
            self.unheard_target_y(ev, by[1], start)
        };
        let Some((id, held)) = target else { return };
        if is_new || !matches!(self.glide().gesture, Gesture::Panning { id: cur, horizontal: h, .. } if cur == id && h == horizontal) {
            self.glide_mut().gesture = Gesture::Landed { at: time };
            if self.glided().is_some_and(|t| t.id() == id && t.horizontal() == horizontal) { self.hold_glide(id, horizontal); }
        }
        let past = |rt: &mut Self| rt.glide_place(id, horizontal).map_or(0.0, |(at, max)| at - at.clamp(0.0, max));
        let before = past(self);
        let Some(delta) = self.scroll.scrolls.get(&id).map(|st| if horizontal { st.x.toward(f64::from(by[0])) } else { -f64::from(by[1]) }) else { return };
        if !horizontal { self.cancel_glide_reveal_for(id); }
        let moved = self.drag_glide(id, horizontal, delta);
        if !horizontal {
            let now = self.now_clock();
            self.scroll.ran_wheel_vertical(id, now, ev.x, ev.y, by[1], ev.mods, false, moved, held);
        }
        let (past, view) = (past(self), self.glide_view(id, horizontal));
        // The offset runs the other way in a right-to-left strip.
        let sign = if delta * -f64::from(by[axis]) < 0.0 { -1.0 } else { 1.0 };
        let Some(motion) = self.glide().unheard_release(axis, sign, before, past, view) else { return };
        self.glide_mut().gesture = Gesture::Idle;
        if let Some(hearing) = &mut self.glide_mut().hearing { hearing.spent = true; }
        self.release_glide(Release { id, horizontal, motion });
    }

    /// As `Self::host_pan_target_y`, by the rules of a wheel that doesn't tell of its phases.
    fn unheard_target_y(&mut self, ev: crate::WheelEvent, dy: f32, start: WheelStart) -> Option<(NodeId, bool)> {
        let live = |rt: &Self, id: NodeId| rt.tree.slot_of_id(id).is_some_and(|i| rt.is_scroll_viewport(i, false));
        if let Some(id) = self.glide().panning(false).filter(|&id| live(self, id)) { return Some((id, true)); }
        let now = self.now_clock();
        self.scroll
            .wheel_vertical_run(now, ev.x, ev.y, dy, ev.mods, false)
            .filter(|&id| live(self, id))
            .map(|id| (id, true))
            .or_else(|| self.wheel_target(ev.x, ev.y, dy, start).map(|id| (id, false)))
            .or_else(|| self.scroll_at_axis_from(ev.x, ev.y, false, start).map(|id| (id, false)))
    }

    /// A frame while content is held past an end, where only quiet tells that the fingers left.
    /// Returns whether to look again.
    #[doc(hidden)] pub fn step_unheard_hold(&mut self) -> bool {
        if self.glide().hearing.is_none() { return false; }
        if self.glide().is_quiet(self.clock) {
            let time = self.glide().time();
            // They rested, or the system would have coasted.
            self.glide_mut().rest();
            self.glide_ended(time, false);
        }
        self.glided().is_some()
    }
}
