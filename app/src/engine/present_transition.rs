//! Present transition: the animation between prototype frames.
//!
//! Ported from figcraft's `ui-egui/src/present/transition.rs`, the pure placement logic: where
//! the outgoing and incoming frames are drawn at progress `t`, and the easing that progress
//! runs through. The easing reuses [`Ease`] from [`super::motion`]; drawing the two frames is
//! the drawing unit's job.

use std::collections::{HashMap, HashSet};

use figcraft_doc::color::{Paint, PaintKind};
use figcraft_doc::proto::{match_layers, Direction, Easing, OverlayPosition, Transition};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::{Affine, Point, Rect, Vec2};

use super::motion::{Ease, SpringAlgorithm};

/// A number between `a` and `b` at `t`.
pub fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Centre, rotation and scale of a node box `(w, h)` placed by `m`.
fn decompose(m: Affine, (w, h): (f64, f64)) -> Option<[f64; 5]> {
    let [a, b, c, d, _, _] = m.as_coeffs();
    let sx = a.hypot(b);
    if !sx.is_finite() || sx < 1e-9 {
        return None;
    }
    let sy = (a * d - b * c) / sx;
    let center = m * Point::new(w / 2.0, h / 2.0);
    Some([center.x, center.y, b.atan2(a), sx, sy])
}

/// Interpolate two placements of a box: centre, rotation (the shortest way round) and scale;
/// the box size is `size` (already interpolated).
pub fn lerp_transform(
    a: Affine,
    sa: (f64, f64),
    b: Affine,
    sb: (f64, f64),
    size: (f64, f64),
    t: f64,
) -> Affine {
    match (decompose(a, sa), decompose(b, sb)) {
        (Some(x), Some(y)) if (x[4] < 0.0) == (y[4] < 0.0) => {
            let mut da = y[2] - x[2];
            while da > std::f64::consts::PI {
                da -= std::f64::consts::TAU;
            }
            while da < -std::f64::consts::PI {
                da += std::f64::consts::TAU;
            }
            let (cx, cy) = (lerp(x[0], y[0], t), lerp(x[1], y[1], t));
            let angle = x[2] + da * t;
            let (sx, sy) = (lerp(x[3], y[3], t), lerp(x[4], y[4], t));
            Affine::translate((cx, cy))
                * Affine::rotate(angle)
                * Affine::scale_non_uniform(sx, sy)
                * Affine::translate((-size.0 / 2.0, -size.1 / 2.0))
        }
        // A flip or a degenerate box: cut rather than spin through it.
        _ => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

/// Tween solid fills and opacities of `to` towards `from` by `t`.
fn lerp_paints(from: &[Paint], to: &mut [Paint], t: f64) {
    for (f, p) in from.iter().zip(to.iter_mut()) {
        if let (PaintKind::Solid { color: fc }, PaintKind::Solid { color: tc }) =
            (&f.kind, &mut p.kind)
        {
            *tc = fc.lerp(*tc, t.clamp(0.0, 1.0) as f32);
            p.opacity = lerp(
                f64::from(f.opacity),
                f64::from(p.opacity),
                t.clamp(0.0, 1.0),
            ) as f32;
        }
    }
}

/// The document as it looks at eased progress `t` of a smart-animate transition from
/// `from_root` (in `from`) to `to_root` (in `to`): matched layers tween position, size,
/// rotation, opacity, corner radius and solid fill colours; layers only in the destination
/// fade in, and layers only in the source are copied in and fade out. Render `to_root` of the
/// result.
pub fn smart_interpolate(
    from: &Document,
    from_root: NodeId,
    to: &Document,
    to_root: NodeId,
    t: f64,
) -> Document {
    let mut out = to.clone();
    // Springs and back easings go past 1 before they settle: matched layers overshoot too.
    if !t.is_finite() || t == 1.0 {
        return out;
    }
    let t = t.max(-1.0);
    let fade = t.clamp(0.0, 1.0);
    let pairs = match_layers(from, from_root, to, to_root);
    let src_of: HashMap<NodeId, NodeId> = pairs.iter().map(|(f, d)| (*d, *f)).collect();
    let dst_of: HashMap<NodeId, NodeId> = pairs.iter().copied().collect();
    let fw_inv = from.world_transform(from_root).inverse();
    let tw_inv = to.world_transform(to_root).inverse();
    if let (Some(fr), Some(m)) = (from.node(from_root), out.node_mut(to_root)) {
        lerp_paints(&fr.fills, &mut m.fills, t);
    }
    let mut interp: HashMap<NodeId, Affine> = HashMap::new();
    interp.insert(to_root, Affine::IDENTITY);
    let mut faded: HashSet<NodeId> = HashSet::new();
    for id in to.subtree(to_root).into_iter().skip(1) {
        let Some(n) = to.node(id) else { continue };
        let parent = n.parent.unwrap_or(to_root);
        let p_interp = interp.get(&parent).copied().unwrap_or(Affine::IDENTITY);
        match src_of
            .get(&id)
            .and_then(|s| from.node(*s).map(|sn| (*s, sn)))
        {
            Some((s, sn)) => {
                let rel_s = fw_inv * from.world_transform(s);
                let rel_d = tw_inv * to.world_transform(id);
                let (w, h) = (
                    lerp(sn.width, n.width, t).max(0.0),
                    lerp(sn.height, n.height, t).max(0.0),
                );
                let xf = lerp_transform(
                    rel_s,
                    (sn.width, sn.height),
                    rel_d,
                    (n.width, n.height),
                    (w, h),
                    t,
                );
                interp.insert(id, xf);
                if let Some(m) = out.node_mut(id) {
                    m.width = w;
                    m.height = h;
                    m.transform = p_interp.inverse() * xf;
                    m.opacity = lerp(f64::from(sn.opacity), f64::from(n.opacity), fade) as f32;
                    for (r, (a, b)) in m
                        .corners
                        .radii
                        .iter_mut()
                        .zip(sn.corners.radii.iter().zip(n.corners.radii.iter()))
                    {
                        *r = lerp(*a, *b, t).max(0.0);
                    }
                    lerp_paints(&sn.fills, &mut m.fills, t);
                    lerp_paints(&sn.strokes, &mut m.strokes, t);
                }
            }
            None => {
                interp.insert(id, p_interp * n.transform);
                if !faded.contains(&parent) {
                    if let Some(m) = out.node_mut(id) {
                        m.opacity *= fade as f32;
                    }
                }
                faded.insert(id);
            }
        }
    }
    // Layers only in the source: copy the top-most ones in, fading out.
    let tops: Vec<NodeId> = from
        .subtree(from_root)
        .into_iter()
        .skip(1)
        .filter(|id| !dst_of.contains_key(id))
        .filter(|id| {
            from.node(*id)
                .and_then(|n| n.parent)
                .is_some_and(|p| p == from_root || dst_of.contains_key(&p))
        })
        .collect();
    for id in tops {
        let Some(n) = from.node(id) else { continue };
        let pf = n.parent.unwrap_or(from_root);
        let matched_parent = dst_of
            .get(&pf)
            .copied()
            .filter(|p| out.node(*p).is_some_and(|pn| pn.kind.is_container()));
        let (parent, local) = match matched_parent {
            Some(p) if pf != from_root => (p, n.transform),
            _ => (to_root, fw_inv * from.world_transform(id)),
        };
        let nodes: Vec<figcraft_doc::Node> = from
            .subtree(id)
            .into_iter()
            .filter_map(|i| from.node(i).cloned())
            .collect();
        let mut map = std::collections::BTreeMap::new();
        for nn in &nodes {
            map.insert(nn.id, out.alloc_id());
        }
        let index = from.index_in_parent(id);
        if let Ok(new) = out.paste_nodes(&nodes, &map, id, parent, index) {
            if let Some(m) = out.node_mut(new) {
                m.transform = local;
                m.opacity *= (1.0 - fade) as f32;
            }
        }
    }
    out
}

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

    // --- the smart-animate interpolation ------------------------------------

    #[test]
    fn a_transform_midway_is_between_its_two_places() {
        let a = Affine::translate((0.0, 0.0));
        let b = Affine::translate((100.0, 40.0));
        let mid = lerp_transform(a, (10.0, 10.0), b, (10.0, 10.0), (10.0, 10.0), 0.5);
        let p = mid * Point::new(5.0, 5.0);
        assert!(
            (p.x - 55.0).abs() < 1e-6 && (p.y - 25.0).abs() < 1e-6,
            "{p:?}"
        );
    }

    #[test]
    fn a_rotation_takes_the_shortest_way_round() {
        use std::f64::consts::PI;

        // From 170° to -170° is 20° forward, not 340° back.
        let a = Affine::rotate(PI * 170.0 / 180.0);
        let b = Affine::rotate(-PI * 170.0 / 180.0);
        let mid = lerp_transform(a, (0.0, 0.0), b, (0.0, 0.0), (0.0, 0.0), 0.5);
        let [x, y, ..] = mid.as_coeffs();
        let angle = y.atan2(x).abs();
        assert!((angle - PI).abs() < 1e-6, "halfway is 180°: {angle}");
    }

    #[test]
    fn a_flipped_box_cuts_instead_of_spinning_through_it() {
        let a = Affine::scale(1.0);
        let flipped = Affine::scale_non_uniform(-1.0, 1.0);
        assert_eq!(
            lerp_transform(a, (10.0, 10.0), flipped, (10.0, 10.0), (10.0, 10.0), 0.25),
            a,
            "before halfway it is still the first"
        );
        assert_eq!(
            lerp_transform(a, (10.0, 10.0), flipped, (10.0, 10.0), (10.0, 10.0), 0.75),
            flipped,
            "after halfway it is the second"
        );
    }

    /// A frame with one child rectangle at `x`.
    fn screen(x: f64) -> (Document, NodeId, NodeId) {
        use figcraft_doc::NodeKind;

        let mut doc = Document::new("screen");
        let page = doc.pages[0];
        let root = doc
            .create(page, NodeKind::Frame, "Root", 0.0, 0.0, 200.0, 100.0)
            .expect("a frame");
        let child = doc
            .create(root, NodeKind::Rectangle, "Box", x, 0.0, 50.0, 20.0)
            .expect("a box");
        (doc, root, child)
    }

    #[test]
    fn a_matched_layer_tweens_between_the_two_screens() {
        let (from, from_root, _) = screen(0.0);
        let (to, to_root, to_child) = screen(100.0);
        let mid = smart_interpolate(&from, from_root, &to, to_root, 0.5);
        let n = mid.node(to_child).expect("the layer");
        assert!((n.width - 50.0).abs() < 1e-9, "the size is unchanged");
        let centre = mid.world_transform(to_child) * Point::new(n.width / 2.0, n.height / 2.0);
        assert!(
            (centre.x - 75.0).abs() < 1e-6,
            "halfway from 25 to 125: {centre:?}"
        );
        assert_eq!(
            smart_interpolate(&from, from_root, &to, to_root, 1.0),
            to,
            "the end is the destination, untouched"
        );
    }

    #[test]
    fn layers_only_on_one_side_fade_in_and_out() {
        use figcraft_doc::NodeKind;

        let (mut from, from_root, _) = screen(0.0);
        let extra = from
            .create(
                from_root,
                NodeKind::Rectangle,
                "Extra",
                0.0,
                30.0,
                10.0,
                10.0,
            )
            .expect("a layer");
        let (mut to, to_root, _) = screen(0.0);
        let fresh = to
            .create(to_root, NodeKind::Rectangle, "Fresh", 0.0, 30.0, 10.0, 10.0)
            .expect("a layer");
        let mid = smart_interpolate(&from, from_root, &to, to_root, 0.5);
        let out_extra = mid
            .nodes()
            .find(|n| n.name == "Extra")
            .expect("the source-only layer is copied in");
        assert!(
            (out_extra.opacity - 0.5).abs() < 1e-6,
            "it fades out: {}",
            out_extra.opacity
        );
        assert_ne!(out_extra.id, extra, "it is a fresh layer");
        let out_fresh = mid.node(fresh).expect("the destination's layer");
        assert!(
            (out_fresh.opacity - 0.5).abs() < 1e-6,
            "it fades in: {}",
            out_fresh.opacity
        );
    }
}
