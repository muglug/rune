//! How far content stretches past its ends, by what pulls it.
use super::*;
use crate::runtime::scroll::trackpad::glide::Elastic;

/// Elastic overscroll stretch curve and edge-return spring parameters.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)] pub enum StretchCurve {
    /// Touch and Linux/BSD synthesized trackpad rubber-band (`RUBBER_COEFF` / `RUBBER_DIM`).
    #[default]
    Touch,
    /// Host-momentum desktop trackpad (macOS AppKit) elastic stretch (`over / 20.0`).
    HostTrackpad,
    /// macOS 27's scroll views, over a viewport `view` points long (`scroll/trackpad/glide.rs`).
    Glide { view: f32, elastic: Elastic },
}

impl StretchCurve {
    /// Applies this curve to raw target offset `to` against `[0.0, max]`.
    #[inline]
    #[doc(hidden)] pub fn stretch(self, to: f64, max: f64) -> f64 {
        match self {
            Self::Touch => rubber_band(to, max),
            Self::HostTrackpad => {
                let hi = clamp_max(max);
                if !to.is_finite() {
                    return non_finite_stretched(to, hi);
                }
                let edge = to.clamp(0.0, hi);
                edge + (to - edge) / HOST_TRACKPAD_STRETCH_DIV
            }
            Self::Glide { view, elastic } => {
                let hi = clamp_max(max);
                if !to.is_finite() {
                    return non_finite_stretched(to, hi);
                }
                let edge = to.clamp(0.0, hi);
                edge + elastic.stretch(to - edge, f64::from(view))
            }
        }
    }

    /// Inverse of [`Self::stretch`], recovering the unbanded raw target offset from `offset`.
    #[inline]
    #[doc(hidden)] pub fn inv_stretch(self, offset: f64, max: f64) -> f64 {
        match self {
            Self::Touch => inv_rubber_band(offset, max),
            Self::HostTrackpad => {
                let hi = clamp_max(max);
                if !offset.is_finite() {
                    return non_finite_unbanded(offset, hi);
                }
                let edge = offset.clamp(0.0, hi);
                let pulled = offset - edge;
                if pulled == 0.0 { offset } else { edge + pulled * HOST_TRACKPAD_STRETCH_DIV }
            }
            Self::Glide { view, elastic } => {
                let hi = clamp_max(max);
                if !offset.is_finite() {
                    return non_finite_unbanded(offset, hi);
                }
                let edge = offset.clamp(0.0, hi);
                if offset == edge { offset } else { edge + elastic.pull(offset - edge, f64::from(view)) }
            }
        }
    }

    /// Natural angular frequency `omega` (rad/s) for [`rebound_with`].
    #[inline]
    #[doc(hidden)] pub const fn rebound_omega(self) -> f64 {
        match self {
            Self::Touch => TOUCH_REBOUND_OMEGA,
            Self::HostTrackpad => HOST_REBOUND_OMEGA,
            Self::Glide { elastic, .. } => elastic.spring(),
        }
    }
}
