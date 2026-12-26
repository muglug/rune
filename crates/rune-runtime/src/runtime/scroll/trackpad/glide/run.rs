//! Applies [`Glide`] to the scroll viewports.

use super::*;
use crate::machine::Attempt;
use crate::runtime::gesture_dispatch::WheelStart;
use crate::runtime::scroll_mode::{self as mode, Event as ModeEvent};
use crate::runtime::scroll_touch::{StretchCurve, TouchEvent, TouchScroll};
use crate::runtime::{RuntimeCore, XMotion, log_event};

fn sane_max(max: f64) -> f64 { if max.is_finite() && max > 0.0 { max } else { 0.0 } }

impl RuntimeCore {
    /// Follows the scroll views of macOS `major`, whose laws changed with
    /// [`FIRST_MACOS`]. Hosts that report the trackpad's fingers call it once.
    #[doc(hidden)] pub fn set_host_macos(&mut self, major: u32) {
        let on = follows(major);
        if self.glides() && !on { self.cancel_glide_clamped(); }
        self.scroll.trackpad_mut().glide.on = on;
    }

    /// Whether this host's trackpad scrolls by [`Glide`]'s laws.
    #[inline]
    #[doc(hidden)] pub fn glides(&self) -> bool {
        self.scroll.trackpad_state().glide.on && self.uses_host_trackpad()
    }

    pub(super) fn glide(&self) -> Glide { self.scroll.trackpad_state().glide }
    pub(super) fn glide_mut(&mut self) -> &mut Glide { &mut self.scroll.trackpad_mut().glide }

    pub(super) fn glide_bounces(&self, id: NodeId, horizontal: bool) -> bool {
        !self.reduced_motion && !self.settled && self.allows_rubber_band(id, horizontal)
    }

    pub(super) fn glide_view(&self, id: NodeId, horizontal: bool) -> f64 {
        let (w, h) = self.tree.slot_of_id(id).map_or((1.0, 1.0), |i| self.node_size(self.tree.node(i)));
        let view = f64::from(if horizontal { w } else { h });
        if view.is_finite() { view.max(1.0) } else { 1.0 }
    }

    fn glide_curve(&self, id: NodeId, horizontal: bool) -> StretchCurve {
        StretchCurve::Glide { view: self.glide_view(id, horizontal) as f32, elastic: self.glide().elastic() }
    }

    /// The offset and end of a viewport, which have to be numbers.
    pub(super) fn glide_place(&mut self, id: NodeId, horizontal: bool) -> Option<(f64, f64)> {
        let st = self.scroll.scrolls.get_mut(&id)?;
        if !horizontal { st.fold_slack(); }
        let (offset, max) = if horizontal { (&mut st.x.offset, st.x.max) } else { (&mut st.offset, st.max) };
        if !offset.is_finite() { *offset = 0.0; }
        Some((*offset, sane_max(max)))
    }

    /// What this has stretched or moves by itself.
    pub(super) fn glided(&self) -> Option<TouchScroll> {
        self.pointer.touch_scroll().filter(|t| matches!(t.curve(), StretchCurve::Glide { .. }))
    }

    fn sticks(&self, id: NodeId) -> bool {
        self.tree.slot_of_id(id).and_then(|i| self.tree.node(i).scroll).is_some_and(|s| s.stick_bottom)
    }

    /// The system tells that a gesture begins: fingers landed, or it starts to coast.
    #[doc(hidden)] pub fn glide_began(&mut self, time: f64) {
        // Moves that wait for `on_wheel` handlers go first; `glide_target` tells a coast by them.
        if self.wheel_queued(None) { return; }
        if self.scroll.wheel_momentum() && self.glide().is_prompt(time).is_none() {
            // Something else had the fingers, as an `on_wheel` handler.
            self.glide_mut().gesture = Gesture::Idle;
            return;
        }
        match self.glide_mut().land(time) {
            Landing::System { id, horizontal, speed } => self.glide_coasts(id, horizontal, speed),
            Landing::Fingers => {
                let Some((x, y)) = self.pointer() else { return };
                if let Some(t) = self.glided()
                    && self.scroll_in_chain(self.chain_start(x, y), t.horizontal(), |i, _| self.tree.node(i).id == t.id()).is_some()
                {
                    self.hold_glide(t.id(), t.horizontal());
                }
            }
        }
    }

    /// Fingers stop content and hold it where it is, which can be past its ends.
    pub(super) fn hold_glide(&mut self, id: NodeId, horizontal: bool) {
        self.glide_mut().motion = Motion::Still;
        let curve = self.glide_curve(id, horizontal);
        let stick = self.sticks(id);
        let Some((at, max)) = self.glide_place(id, horizontal) else {
            *self.pointer.touch_scroll_mut() = None;
            return;
        };
        let is_past = at < 0.0 || at > max;
        if let Some(st) = self.scroll.scrolls.get_mut(&id) {
            if horizontal { st.x.motion = XMotion::Rest; } else if is_past { st.halt(); } else { st.land(stick); }
        }
        *self.pointer.touch_scroll_mut() = is_past.then(|| TouchScroll::Held { id, origin: curve.inv_stretch(at, max), horizontal, curve });
        if !is_past { crate::runtime::hooks::paint::settle_rigid(&mut self.paint, id); }
    }

    fn launch_glide(&mut self, id: NodeId, horizontal: bool, motion: Motion) {
        if let Some(prev) = self.pointer.touch_scroll()
            && (prev.id() != id || prev.horizontal() != horizontal)
        {
            self.interrupt_scroll_coast(Some((prev.id(), prev.horizontal())));
        }
        let curve = self.glide_curve(id, horizontal);
        let Some(st) = self.scroll.scrolls.get_mut(&id) else { return };
        let speed = motion.speed() as f32;
        if horizontal { st.x.set_coast(speed); } else { st.mode = st.mode.to_momentum(speed); }
        st.moved();
        *self.pointer.touch_scroll_mut() = Some(TouchScroll::Coasting { id, horizontal, touch_origin: false, curve });
        self.glide_mut().motion = motion;
    }

    /// The system starts to coast after fingers left viewport `id` at `speed`.
    fn glide_coasts(&mut self, id: NodeId, horizontal: bool, speed: f64) {
        if speed == 0.0 || !self.tree.slot_of_id(id).is_some_and(|i| self.is_scroll_viewport(i, horizontal)) { return; }
        if let Some(t) = self.pointer.touch_scroll() && t.id() == id && t.horizontal() == horizontal
            && !(self.glided().is_some() && matches!(self.glide().motion, Motion::Waiting { .. }))
        {
            return;
        }
        if self.start_snap_fling_projected(id, horizontal, speed as f32, coast_distance(speed), false) { return; }
        self.launch_glide(id, horizontal, Motion::Coasting { speed });
    }

    /// The fingers left, or the system's coasting ended.
    #[doc(hidden)] pub fn glide_ended(&mut self, time: f64, cancelled: bool) {
        match self.glide().gesture {
            Gesture::System { .. } => {
                if self.glide_mut().system_ends()
                    && let Some(t) = self.glided()
                    && matches!(self.glide().motion, Motion::Coasting { .. })
                {
                    self.hold_glide(t.id(), t.horizontal());
                    self.release_glide_hold();
                    self.snap_at_rest(t.id(), t.horizontal());
                }
            }
            Gesture::Panning { id, horizontal, .. } => {
                let (at, max) = self.glide_place(id, horizontal).unwrap_or_default();
                if let Some(r) = self.glide_mut().lift(time, cancelled, at, max) { self.release_glide(r); }
            }
            Gesture::Landed { .. } => {
                self.glide_mut().gesture = Gesture::Idle;
                self.release_glide_hold();
            }
            Gesture::Idle | Gesture::Lifted { .. } => {}
        }
    }

    pub(super) fn release_glide(&mut self, Release { id, horizontal, motion }: Release) {
        if !motion.is_moving() {
            if self.glided().is_some_and(|t| t.id() == id && t.horizontal() == horizontal && !t.coasting()) {
                *self.pointer.touch_scroll_mut() = None;
            }
        } else if self.glide_bounces(id, horizontal) {
            self.launch_glide(id, horizontal, motion);
        } else {
            self.interrupt_scroll_coast(Some((id, horizontal)));
            self.snap_at_rest(id, horizontal);
        }
    }

    /// Lets go of content that fingers held past an end without scrolling it.
    fn release_glide_hold(&mut self) {
        let Some(t) = self.glided().filter(|t| !t.coasting()) else { return };
        let (id, horizontal) = (t.id(), t.horizontal());
        let Some((at, max)) = self.glide_place(id, horizontal) else { return };
        let past = at - at.clamp(0.0, max);
        let motion = if past == 0.0 { Motion::Still } else { Motion::Springing { speed: self.glide().elastic().launch(past, 0.0) } };
        self.release_glide(Release { id, horizontal, motion });
    }

    /// The gesture won't report its end.
    #[doc(hidden)] pub fn glide_lost(&mut self) {
        if !matches!(self.glide().gesture, Gesture::System { .. }) {
            let time = self.glide().time();
            self.glide_ended(time, true);
        }
        self.glide_mut().forget();
    }

    #[doc(hidden)] pub fn cancel_glide_clamped(&mut self) {
        self.glide_mut().forget();
        if let Some(t) = self.glided() { self.interrupt_scroll_coast(Some((t.id(), t.horizontal()))); }
    }

    /// Takes a move of the system's own coasting, which moves nothing that glides. `None` for one of
    /// the fingers; `Some(false)` for coasting after fingers that something else had, as an
    /// `on_wheel` handler which lets the rest through: that scrolls as it comes.
    fn glide_ignores(&mut self, by: [f32; 2], momentum: bool) -> Option<bool> {
        if momentum && matches!(self.glide().gesture, Gesture::Panning { .. } | Gesture::Lifted { .. }) {
            // The fingers left, and it began, while their moves waited for `on_wheel` handlers.
            let time = self.glide().time();
            self.glide_ended(time, false);
            if let Landing::System { id, horizontal, speed } = self.glide_mut().land(time) {
                self.glide_coasts(id, horizontal, speed);
            }
        }
        if self.glide_mut().system_moves(by) { Some(true) } else { momentum.then_some(false) }
    }

    #[doc(hidden)] pub fn glide_wheel_y(&mut self, x: f32, y: f32, dy: f32, mods: crate::Mods, momentum: bool, start: WheelStart) -> bool {
        self.wheel_input_begins();
        if let Some(done) = self.glide_ignores([0.0, dy], momentum) { return done; }
        let Some((id, held)) = self.host_pan_target_y(x, y, dy, mods, momentum, start) else { return true };
        self.cancel_glide_reveal_for(id);
        let moved = self.drag_glide(id, false, -f64::from(dy));
        log_event!(self, "wheel {dy:.1}");
        let now = self.now_clock();
        self.scroll.ran_wheel_vertical(id, now, x, y, dy, mods, true, moved, held);
        true
    }

    #[doc(hidden)] pub fn glide_wheel_x(&mut self, gesture: Attempt, x: f32, y: f32, dx: f32, momentum: bool, start: WheelStart) -> bool {
        self.wheel_input_begins();
        if let Some(done) = self.glide_ignores([dx, 0.0], momentum) { return done; }
        let Some(id) = self.host_pan_target_x(gesture, x, y, momentum, start) else { return true };
        let Some(by) = self.scroll.scrolls.get(&id).map(|st| st.x.toward(f64::from(dx))) else { return true };
        self.drag_glide(id, true, by);
        log_event!(self, "wheel-x {dx:.1}");
        true
    }

    /// Fingers move viewport `id` by `by` points of offset. Returns whether it moved.
    pub(super) fn drag_glide(&mut self, id: NodeId, horizontal: bool, by: f64) -> bool {
        if let Some(t) = self.pointer.touch_scroll() {
            let is_this = t.id() == id && t.horizontal() == horizontal;
            if !is_this && !t.coasting() {
                self.release_glide_hold();
            } else if is_this && t.coasting() {
                if self.glided().is_some() { self.hold_glide(id, horizontal) } else { self.interrupt_scroll_coast(Some((id, horizontal))) }
            }
        }
        let Some((before, max)) = self.glide_place(id, horizontal) else { return false };
        let (view, bounces) = (self.glide_view(id, horizontal), self.glide_bounces(id, horizontal));
        let to = self.glide_mut().drag(id, horizontal, by, before, max, view, bounces);
        let is_past = to < 0.0 || to > max;
        let (stick, track_hand, now) = (self.sticks(id), self.tracks_hand_scroll_hover(), self.now_clock());
        let Some(st) = self.scroll.scrolls.get_mut(&id) else { return false };
        let moved = to != before;
        if moved {
            if horizontal { st.x.offset = to; } else { st.offset = to; }
            st.moved();
            st.note_source(crate::ScrollSource::Direct);
        }
        if horizontal {
            st.x.motion = XMotion::Rest;
        } else if is_past {
            st.mode = st.mode.to_rest();
        } else if stick && by < 0.0 && to >= st.max - 0.5 {
            // Less than follows its end again, but the fingers are on their way up.
            st.land(false);
            st.let_down = true;
        } else if moved || !st.pinned() {
            st.land(stick);
        }
        if is_past {
            if let Some(prev) = self.pointer.touch_scroll() && (prev.id() != id || prev.horizontal() != horizontal) {
                self.interrupt_scroll_coast(Some((prev.id(), prev.horizontal())));
            }
            let curve = self.glide_curve(id, horizontal);
            *self.pointer.touch_scroll_mut() = Some(TouchScroll::Dragging { id, origin: curve.inv_stretch(to, max), horizontal, curve });
        } else if self.pointer.touch_scroll().is_some_and(|t| t.id() == id && t.horizontal() == horizontal) {
            *self.pointer.touch_scroll_mut() = None;
        }
        if moved {
            if track_hand { self.note_hand_scroll_step(id, now); }
            if !is_past { self.note_wheel_direct_snap(id, horizontal, before, by, true); }
            self.scroll_cancels_press(id);
        }
        moved
    }

    /// A frame of what coasts or springs back. Returns whether it still moves.
    #[doc(hidden)] pub fn step_glide(&mut self, id: NodeId, horizontal: bool, max: f64, dt: f64, elastic: Elastic) -> bool {
        let (track_hand, now) = (self.tracks_hand_scroll_hover(), self.clock);
        let (bounces, stick) = (self.glide_bounces(id, horizontal), self.sticks(id));
        let mut motion = self.glide().motion;
        let Some(st) = self.scroll.scrolls.get_mut(&id) else { return false };
        let (old_max, at) = if horizontal { (st.x.max, &mut st.x.offset) } else { (st.max, &mut st.offset) };
        if !at.is_finite() { *at = 0.0; }
        let start = *at;
        // What follows its end takes a stretch past it along, rather than losing it to a new row.
        if !horizontal && stick && max > old_max && *at > sane_max(old_max) { *at += max - sane_max(old_max); }
        let was_past = *at < 0.0 || *at > max;
        motion = motion.step(at, max, if dt.is_finite() { dt.max(0.0) } else { 0.0 }, elastic, bounces);
        let is_past = *at < 0.0 || *at > max;
        let moved = (*at - start).abs() > 1e-6;
        let source = match (moved, was_past || is_past) {
            (false, _) => crate::ScrollSource::None,
            (_, true) => crate::ScrollSource::EdgeReturn,
            _ => crate::ScrollSource::Momentum,
        };
        if horizontal { st.x.max = max; } else { st.max = max; }
        let moving = motion.is_moving();
        let _ = mode::step(&mut st.mode, ModeEvent::Coast { moving: moving || moved, source });
        let speed = motion.speed() as f32;
        if horizontal { st.x.set_coast(speed); } else if speed != 0.0 { st.mode = st.mode.to_momentum(speed); } else { st.halt(); }
        self.glide_mut().motion = motion;
        if moved && track_hand && dt > 0.0 { self.note_hand_scroll_frame(id, now); }
        self.step_touch(TouchEvent::Settled { moving });
        moving
    }
}
