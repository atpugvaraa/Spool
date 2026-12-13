//! Present transition: the animation between prototype frames.
//!
//! Ported from figcraft's `ui-egui/src/present/transition.rs`, the pure placement logic: where
//! the outgoing and incoming frames are drawn at progress `t`, and the easing that progress
//! runs through. The easing reuses [`Ease`] from [`super::motion`]; drawing the two frames is
//! the drawing unit's job.

use figcraft_doc::proto::{Direction, Easing, OverlayPosition, Transition};
use figcraft_geom::{Rect, Vec2};

use super::motion::{Ease, SpringAlgorithm};

/// Where the outgoing and incoming frames are drawn at eased progress `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePlacement {
    /// Offset of the outgoing frame as a fraction of its size.
    pub from_off: (f32, f32),
    /// Opacity of the outgoing frame.
    pub from_alpha: f32,
    /// Offset of the incoming frame as a fraction of its size.
    pub to_off: (f32, f32),
    /// Opacity of the incoming frame.
    pub to_alpha: f32,
    /// Whether the outgoing frame is drawn over the incoming one.
    pub from_on_top: bool,
}

/// The unit vector a direction moves along (screen space, y down).
pub fn direction_vec(d: Direction) -> (f32, f32) {
    match d {
        Direction::Left => (-1.0, 0.0),
        Direction::Right => (1.0, 0.0),
        Direction::Top => (0.0, -1.0),
        Direction::Bottom => (0.0, 1.0),
    }
}

/// The Spool easing a prototype easing names.
///
/// The curve presets map one to one and a custom bezier keeps its control points. A physical
/// spring is read through its damping ratio (`ζ = c / 2√(km)`) as the elasticity motion uses
/// (`ζ ≈ 1 − e`): it keeps the spring's bounce but not its exact settle time.
pub fn ease(easing: Easing) -> Ease {
    match easing {
        Easing::Linear => Ease::Linear,
        Easing::EaseIn => Ease::EaseIn,
        Easing::EaseOut => Ease::EaseOut,
        Easing::EaseInOut => Ease::EaseInOut,
        Easing::EaseInBack => Ease::EaseInBack,
        Easing::EaseOutBack => Ease::EaseOutBack,
        Easing::EaseInOutBack => Ease::EaseInOutBack,
        Easing::Gentle => Ease::SpringGentle,
        Easing::Quick => Ease::SpringQuick,
        Easing::Bouncy => Ease::SpringBouncy,
        Easing::Slow => Ease::SpringSlow,
        Easing::CustomBezier { x1, y1, x2, y2 } => {
            Ease::bezier(x1 as f32, y1 as f32, x2 as f32, y2 as f32)
        }
        Easing::CustomSpring {
            mass,
            stiffness,
            damping,
        } => {
            let m = if mass.is_finite() && mass > 0.0 {
                mass
            } else {
                1.0
            };
            let k = if stiffness.is_finite() && stiffness > 0.0 {
                stiffness
            } else {
                100.0
            };
            let zeta = (damping / (2.0 * (k * m).sqrt())).clamp(0.03, 0.9999);
            Ease::spring_with((1.0 - zeta) as f32, SpringAlgorithm::Envelope, m as f32)
        }
    }
}

/// Eased progress for linear progress `t`.
pub fn eased(easing: Easing, t: f32) -> f32 {
    ease(easing).ease(t)
}

/// Frame offsets/opacities for a transition at eased progress `t`. Directions name where things
/// move: "Move in, left" brings the new frame in from the right edge moving left.
pub fn transition_frames(tr: Transition, t: f32) -> FramePlacement {
    let mul = |(x, y): (f32, f32), k: f32| (x * k, y * k);
    let base = FramePlacement {
        from_off: (0.0, 0.0),
        from_alpha: 1.0,
        to_off: (0.0, 0.0),
        to_alpha: 1.0,
        from_on_top: false,
    };
    match tr {
        Transition::Instant => FramePlacement {
            from_alpha: 0.0,
            ..base
        },
        Transition::Dissolve | Transition::SmartAnimate => FramePlacement {
            to_alpha: t.clamp(0.0, 1.0),
            ..base
        },
        Transition::MoveIn { direction } => FramePlacement {
            to_off: mul(direction_vec(direction), -(1.0 - t)),
            ..base
        },
        Transition::MoveOut { direction } => FramePlacement {
            from_off: mul(direction_vec(direction), t),
            from_on_top: true,
            ..base
        },
        Transition::Push { direction } => {
            let d = direction_vec(direction);
            FramePlacement {
                from_off: mul(d, t),
                to_off: mul(d, -(1.0 - t)),
                ..base
            }
        }
        Transition::SlideIn { direction } => {
            let d = direction_vec(direction);
            FramePlacement {
                from_off: mul(d, 0.3 * t),
                to_off: mul(d, -(1.0 - t)),
                ..base
            }
        }
        Transition::SlideOut { direction } => {
            let d = direction_vec(direction);
            FramePlacement {
                from_off: mul(d, t),
                to_off: mul(d, -0.3 * (1.0 - t)),
                from_on_top: true,
                ..base
            }
        }
    }
}

/// [`transition_frames`] with the interaction's easing applied to linear progress `t`.
pub fn frame_placement(tr: Transition, easing: Easing, t: f32) -> FramePlacement {
    transition_frames(tr, eased(easing, t))
}

/// Screen rect of an overlay of `size` over the frame drawn at `base`. A manual
/// one sits `offset` (screen points) from the top-left of `anchor`, the layer that
/// opened it; without an offset, right below it.
pub fn overlay_rect(
    pos: OverlayPosition,
    base: Rect,
    size: Vec2,
    anchor: Option<Rect>,
    offset: Option<Vec2>,
) -> Rect {
    let cx = base.center().x - size.x / 2.0;
    let cy = base.center().y - size.y / 2.0;
    let (x, y) = match pos {
        OverlayPosition::Center => (cx, cy),
        OverlayPosition::TopLeft => (base.x0, base.y0),
        OverlayPosition::TopCenter => (cx, base.y0),
        OverlayPosition::TopRight => (base.x1 - size.x, base.y0),
        OverlayPosition::BottomLeft => (base.x0, base.y1 - size.y),
        OverlayPosition::BottomCenter => (cx, base.y1 - size.y),
        OverlayPosition::BottomRight => (base.x1 - size.x, base.y1 - size.y),
        OverlayPosition::Manual => match (anchor, offset) {
            (Some(a), Some(o)) => (a.x0 + o.x, a.y0 + o.y),
            (Some(a), None) => (a.x0, a.y1),
            (None, _) => (cx, cy),
        },
    };
    Rect::new(x, y, x + size.x, y + size.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_are_unit_vectors() {
        assert_eq!(direction_vec(Direction::Left), (-1.0, 0.0));
        assert_eq!(direction_vec(Direction::Right), (1.0, 0.0));
        assert_eq!(direction_vec(Direction::Top), (0.0, -1.0));
        assert_eq!(direction_vec(Direction::Bottom), (0.0, 1.0));
    }

    #[test]
    fn a_move_in_comes_from_the_opposite_edge_and_lands() {
        // "Move in, left" moves the incoming frame left, so it starts past the right edge.
        let tr = Transition::MoveIn {
            direction: Direction::Left,
        };
        let start = transition_frames(tr, 0.0);
        assert_eq!(start.to_off, (1.0, 0.0));
        assert_eq!(start.from_off, (0.0, 0.0));
        assert_eq!(start.from_alpha, 1.0);
        assert_eq!(start.to_alpha, 1.0);
        assert!(!start.from_on_top);
        let end = transition_frames(tr, 1.0);
        assert_eq!(end.to_off, (0.0, 0.0));
    }

    #[test]
    fn a_move_out_leaves_along_the_direction_on_top() {
        let tr = Transition::MoveOut {
            direction: Direction::Bottom,
        };
        assert_eq!(transition_frames(tr, 0.0).from_off, (0.0, 0.0));
        let end = transition_frames(tr, 1.0);
        assert_eq!(end.from_off, (0.0, 1.0));
        assert!(end.from_on_top);
        assert_eq!(end.to_off, (0.0, 0.0));
    }

    #[test]
    fn a_push_moves_both_frames_the_same_way() {
        let d = direction_vec(Direction::Right);
        let p = transition_frames(
            Transition::Push {
                direction: Direction::Right,
            },
            0.25,
        );
        assert_eq!(p.from_off, (d.0 * 0.25, d.1 * 0.25));
        assert_eq!(p.to_off, (d.0 * -0.75, d.1 * -0.75));
        assert!(!p.from_on_top);
    }

    #[test]
    fn slides_parallax_the_frame_that_stays() {
        let d = direction_vec(Direction::Top);
        let slide_in = transition_frames(
            Transition::SlideIn {
                direction: Direction::Top,
            },
            0.5,
        );
        assert_eq!(slide_in.from_off, (d.0 * 0.15, d.1 * 0.15));
        assert_eq!(slide_in.to_off, (d.0 * -0.5, d.1 * -0.5));
        let slide_out = transition_frames(
            Transition::SlideOut {
                direction: Direction::Top,
            },
            0.5,
        );
        assert!(slide_out.from_on_top);
        assert_eq!(slide_out.from_off, (d.0 * 0.5, d.1 * 0.5));
        assert_eq!(slide_out.to_off, (d.0 * -0.15, d.1 * -0.15));
    }

    #[test]
    fn instant_cuts_and_dissolve_fades() {
        let instant = transition_frames(Transition::Instant, 0.5);
        assert_eq!(instant.from_alpha, 0.0);
        assert_eq!(instant.to_alpha, 1.0);
        let dissolve = transition_frames(Transition::Dissolve, 0.5);
        assert_eq!(dissolve.from_alpha, 1.0);
        assert_eq!(dissolve.to_alpha, 0.5);
        assert_eq!(
            transition_frames(Transition::SmartAnimate, 2.0).to_alpha,
            1.0,
            "progress past the end holds the frame"
        );
    }

    #[test]
    fn the_easing_bridges_to_motion() {
        assert_eq!(ease(Easing::Linear), Ease::Linear);
        assert_eq!(ease(Easing::EaseInOut), Ease::EaseInOut);
        assert_eq!(ease(Easing::Gentle), Ease::SpringGentle);
        assert_eq!(
            ease(Easing::CustomBezier {
                x1: 0.42,
                y1: 0.0,
                x2: 0.58,
                y2: 1.0
            }),
            Ease::CustomBezier([0.42, 0.0, 0.58, 1.0])
        );
        assert!(ease(Easing::CustomSpring {
            mass: 1.0,
            stiffness: 100.0,
            damping: 15.0
        })
        .is_spring());
        assert_eq!(eased(Easing::Linear, 0.25), 0.25);
        assert_eq!(eased(Easing::EaseOut, 0.0), 0.0);
        assert_eq!(eased(Easing::EaseOut, 1.0), 1.0);
    }

    #[test]
    fn frame_placement_eases_the_progress() {
        let tr = Transition::MoveIn {
            direction: Direction::Left,
        };
        assert_eq!(
            frame_placement(tr, Easing::Linear, 0.5),
            transition_frames(tr, 0.5)
        );
        let eased_back = frame_placement(tr, Easing::EaseInBack, 0.5);
        assert_ne!(eased_back.to_off, transition_frames(tr, 0.5).to_off);
    }

    #[test]
    fn an_overlay_sits_at_the_named_corner_of_the_screen() {
        let base = Rect::new(0.0, 0.0, 100.0, 60.0);
        let size = Vec2::new(20.0, 10.0);
        assert_eq!(
            overlay_rect(OverlayPosition::Center, base, size, None, None),
            Rect::new(40.0, 25.0, 60.0, 35.0)
        );
        assert_eq!(
            overlay_rect(OverlayPosition::TopRight, base, size, None, None),
            Rect::new(80.0, 0.0, 100.0, 10.0)
        );
        assert_eq!(
            overlay_rect(OverlayPosition::BottomLeft, base, size, None, None),
            Rect::new(0.0, 50.0, 20.0, 60.0)
        );
    }

    #[test]
    fn a_manual_overlay_hangs_off_its_trigger() {
        let base = Rect::new(0.0, 0.0, 100.0, 60.0);
        let size = Vec2::new(20.0, 10.0);
        let anchor = Rect::new(10.0, 20.0, 40.0, 30.0);
        assert_eq!(
            overlay_rect(
                OverlayPosition::Manual,
                base,
                size,
                Some(anchor),
                Some(Vec2::new(3.0, 4.0))
            ),
            Rect::new(13.0, 24.0, 33.0, 34.0),
            "the offset counts from the anchor's top-left"
        );
        assert_eq!(
            overlay_rect(OverlayPosition::Manual, base, size, Some(anchor), None),
            Rect::new(10.0, 30.0, 30.0, 40.0),
            "without an offset it sits right below the anchor"
        );
        assert_eq!(
            overlay_rect(OverlayPosition::Manual, base, size, None, None),
            Rect::new(40.0, 25.0, 60.0, 35.0),
            "with no anchor either, it is centred"
        );
    }
}
