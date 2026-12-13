//! Present scrolling
//!
//! Ported from figcraft's `ui-egui/src/present/scroll.rs`: the pure scroll
//! logic. How far a frame's content can scroll, the fling and rubber-band
//! physics, and how a device's screen, scroll offsets and fixed layers change
//! what a presentation shows.
//!
//! The presenter's own scroll state (an offset per frame, the fling in flight
//! and an animated scroll) is a later slice: Spool's player does not carry it
//! yet, and a module cannot add fields to another module's struct.

use std::collections::HashMap;

use figcraft_doc::proto::{Overflow, PrototypeSettings, ScrollPosition};
use figcraft_doc::{Document, HConstraint, NodeId, NodeKind, VConstraint};
use figcraft_geom::{transform_rect_bbox, Affine};

/// Stiffness of the spring that pulls an overscroll back (1/s, critically damped).
const SPRING: f64 = 16.0;

/// A fling inside its range stops below this speed (units/s).
const FLING_STOP: f64 = 6.0;

/// What a fling does when it runs past an end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlingEdge {
    /// Stop at the end.
    Stop,
    /// Spring back to the end.
    Bounce,
}

/// How far `frame`'s content can scroll `(x, y)` (0 when it doesn't overflow or doesn't scroll).
pub fn scroll_range(doc: &Document, frame: NodeId) -> (f64, f64) {
    scroll_range_in(doc, frame, None)
}

/// How far `frame`'s content can scroll when `viewport` (page units, from its top-left) of it
/// shows, as a device's screen shows a top-level frame: the frame itself is content then, so a
/// frame bigger than the screen scrolls through its whole size whatever its overflow (as in
/// Figma, a top-level frame needs no overflow setting for that). Without a viewport the frame
/// shows at its own size and what overflows it scrolls. Content past the frame's own edges
/// scrolls only on the axes its overflow allows.
pub fn scroll_range_in(doc: &Document, frame: NodeId, viewport: Option<(f64, f64)>) -> (f64, f64) {
    let Some(n) = doc.node(frame) else {
        return (0.0, 0.0);
    };
    if n.overflow == Overflow::None && viewport.is_none() {
        return (0.0, 0.0);
    }
    let (mut x1, mut y1) = (0.0f64, 0.0f64);
    for c in &n.children {
        let Some(cn) = doc.node(*c) else { continue };
        if !cn.visible || cn.scroll_position == ScrollPosition::Fixed {
            continue;
        }
        let b = transform_rect_bbox(cn.transform, cn.local_rect());
        x1 = x1.max(b.x1);
        y1 = y1.max(b.y1);
    }
    if let Some(l) = &n.layout {
        x1 += l.padding[1];
        y1 += l.padding[2];
    }
    // Axes the overflow doesn't scroll clip what lies past the frame's edges.
    if !matches!(n.overflow, Overflow::Horizontal | Overflow::Both) {
        x1 = 0.0;
    }
    if !matches!(n.overflow, Overflow::Vertical | Overflow::Both) {
        y1 = 0.0;
    }
    let (vw, vh) = match viewport {
        Some(v) => {
            x1 = x1.max(n.width);
            y1 = y1.max(n.height);
            v
        }
        None => (n.width, n.height),
    };
    let (rx, ry) = ((x1 - vw).max(0.0), (y1 - vh).max(0.0));
    (
        if rx.is_finite() { rx } else { 0.0 },
        if ry.is_finite() { ry } else { 0.0 },
    )
}

/// `(x, y)` kept within `0..=range` on each axis (0 for non-finite values).
pub fn clamp_scroll((x, y): (f64, f64), (rx, ry): (f64, f64)) -> (f64, f64) {
    let c = |v: f64, r: f64| {
        if v.is_finite() && r.is_finite() {
            v.clamp(0.0, r.max(0.0))
        } else {
            0.0
        }
    };
    (c(x, rx), c(y, ry))
}

/// One axis of a fling after `dt` seconds: from offset `x` moving at `v` (units/s) in a range
/// `0..=r`. Inside the range it slows down exponentially (`decay`, 1/s: it travels `v / decay`);
/// past an end it either stops there or, with [`FlingEdge::Bounce`], a critically damped spring
/// pulls it back. Both are solved exactly over short sub-steps, so the motion doesn't depend on
/// the frame rate. Returns the new offset and speed, and whether it has come to rest.
pub fn fling_axis(
    x: f64,
    v: f64,
    r: f64,
    dt: f64,
    decay: f64,
    edge: FlingEdge,
) -> (f64, f64, bool) {
    let bounce = edge == FlingEdge::Bounce;
    if !(x.is_finite() && v.is_finite() && r.is_finite() && dt.is_finite() && decay > 0.0)
        || r <= 0.0
    {
        return (
            if r.is_finite() && x.is_finite() {
                x.clamp(0.0, r.max(0.0))
            } else {
                0.0
            },
            0.0,
            true,
        );
    }
    // A frame is never longer than a second, nor a fling faster than a million units a second.
    let dt = dt.clamp(0.0, 1.0);
    let steps = (dt * 240.0).ceil().clamp(1.0, 64.0);
    let h = dt / steps;
    let (mut x, mut v) = (x, v.clamp(-1e6, 1e6));
    for _ in 0..steps as usize {
        if (0.0..=r).contains(&x) {
            let e = (-decay * h).exp();
            x += v * (1.0 - e) / decay;
            v *= e;
            if !bounce && !(0.0..=r).contains(&x) {
                x = x.clamp(0.0, r);
                v = 0.0;
            }
        } else {
            let end = x.clamp(0.0, r);
            let (d, e) = (x - end, (-SPRING * h).exp());
            let c = v + SPRING * d;
            x = end + (d + c * h) * e;
            v = (v - SPRING * c * h) * e;
        }
    }
    if !x.is_finite() || !v.is_finite() {
        return (0.0, 0.0, true);
    }
    let end = x.clamp(0.0, r);
    if x == end && v.abs() < FLING_STOP {
        return (x, 0.0, true);
    }
    if x != end && (x - end).abs() < 0.5 && v.abs() < FLING_STOP * 4.0 {
        return (end, 0.0, true);
    }
    (x, v, false)
}

/// Where a drag to offset `x` shows in a range `0..=r`: past an end it stretches less the further
/// it goes, never more than `limit` past.
pub fn rubber_band(x: f64, r: f64, limit: f64) -> f64 {
    if !x.is_finite() || !r.is_finite() || r <= 0.0 || !limit.is_finite() || limit <= 0.0 {
        return if x.is_finite() && r.is_finite() {
            x.clamp(0.0, r.max(0.0))
        } else {
            0.0
        };
    }
    let band = |over: f64| limit * (1.0 - 1.0 / (over * 0.55 / limit + 1.0));
    if x < 0.0 {
        -band(-x)
    } else if x > r {
        r + band(x - r)
    } else {
        x
    }
}

/// The prototype settings of the page holding `id` (defaults when there's none).
///
/// Mirrors the helper `present` and `present_player` keep until the player's
/// settings have one home.
fn page_settings(doc: &Document, id: NodeId) -> PrototypeSettings {
    doc.page_of(id)
        .and_then(|page| doc.node(page))
        .and_then(|n| match &n.kind {
            NodeKind::Page { prototype, .. } => Some(prototype.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The part of top-level `frame` its page's device shows (page units): the frame clipped to the
/// device's screen. None without a device: the frame then shows whole.
pub fn viewport(doc: &Document, frame: NodeId) -> Option<(f64, f64)> {
    let d = page_settings(doc, frame).device()?;
    let n = doc.node(frame)?;
    Some((n.width.min(d.width), n.height.min(d.height)))
}

/// Size `frame` to the `(w, h)` of it a screen shows. The content keeps its place (what doesn't
/// fit is clipped or scrolls); fixed layers follow their constraints to the screen's edges, so a
/// tab bar pinned to the frame's bottom sits at the bottom of the screen (stretching constraints
/// keep the layer's size).
pub fn fit_viewport(doc: &mut Document, frame: NodeId, (w, h): (f64, f64)) {
    let Some(n) = doc.node(frame) else { return };
    let (dw, dh) = (w - n.width, h - n.height);
    if !dw.is_finite() || !dh.is_finite() || (dw == 0.0 && dh == 0.0) {
        return;
    }
    let fixed: Vec<NodeId> = n
        .children
        .iter()
        .copied()
        .filter(|c| {
            doc.node(*c)
                .is_some_and(|c| c.scroll_position == ScrollPosition::Fixed)
        })
        .collect();
    for c in fixed {
        if let Some(m) = doc.node_mut(c) {
            let dx = match m.constraints.horizontal {
                HConstraint::Right => dw,
                HConstraint::Center => dw / 2.0,
                _ => 0.0,
            };
            let dy = match m.constraints.vertical {
                VConstraint::Bottom => dh,
                VConstraint::Center => dh / 2.0,
                _ => 0.0,
            };
            m.transform = Affine::translate((dx, dy)) * m.transform;
        }
    }
    if let Some(m) = doc.node_mut(frame) {
        m.width = w;
        m.height = h;
    }
}

/// Shift scrolling frames' children by their scroll offsets. Fixed children stay put; sticky
/// children scroll until they reach the frame's top/left edge, then stay there.
pub fn apply_scroll(doc: &Document, scroll: &HashMap<NodeId, (f64, f64)>) -> Document {
    let mut out = doc.clone();
    let sticky = |pos: f64, s: f64| {
        if pos >= 0.0 && pos - s < 0.0 {
            -pos
        } else {
            -s
        }
    };
    for (&frame, &(sx, sy)) in scroll {
        if !sx.is_finite() || !sy.is_finite() || (sx == 0.0 && sy == 0.0) {
            continue;
        }
        let Some(n) = doc.node(frame) else { continue };
        for &c in &n.children {
            let Some(cn) = doc.node(c) else { continue };
            let (dx, dy) = match cn.scroll_position {
                ScrollPosition::Fixed => continue,
                ScrollPosition::Scrolls => (-sx, -sy),
                ScrollPosition::Sticky => {
                    let b = transform_rect_bbox(cn.transform, cn.local_rect());
                    (sticky(b.x0, sx), sticky(b.y0, sy))
                }
            };
            if let Some(m) = out.node_mut(c) {
                m.transform = Affine::translate((dx, dy)) * m.transform;
            }
        }
    }
    out
}

/// Fixed layers draw (and take clicks) above the content that scrolls under them: each frame's
/// fixed children move to the top of its children, keeping their order (for the player's copy).
pub fn raise_fixed(doc: &mut Document) {
    let fixed = |c: &NodeId| {
        doc.node(*c)
            .is_some_and(|c| c.scroll_position == ScrollPosition::Fixed)
    };
    let moves: Vec<(NodeId, Vec<NodeId>)> = doc
        .nodes()
        .filter(|n| !matches!(n.kind, NodeKind::Page { .. }) && n.children.iter().any(fixed))
        .filter_map(|n| {
            let (top, mut order): (Vec<NodeId>, Vec<NodeId>) =
                n.children.iter().partition(|c| fixed(c));
            order.extend(top);
            (order != n.children).then_some((n.id, order))
        })
        .collect();
    for (id, order) in moves {
        if let Some(n) = doc.node_mut(id) {
            n.children = order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_keeps_offsets_inside_the_range() {
        assert_eq!(clamp_scroll((5.0, 9.0), (10.0, 4.0)), (5.0, 4.0));
        assert_eq!(clamp_scroll((-3.0, -1.0), (10.0, 4.0)), (0.0, 0.0));
        assert_eq!(
            clamp_scroll((f64::NAN, 2.0), (10.0, 4.0)),
            (0.0, 2.0),
            "a non-finite offset is no scroll"
        );
        assert_eq!(
            clamp_scroll((3.0, 2.0), (-1.0, f64::INFINITY)),
            (0.0, 0.0),
            "no range means no scroll"
        );
    }

    #[test]
    fn a_fling_inside_the_range_slows_down_and_stops() {
        let range = 1000.0;
        let (x, v, done) = fling_axis(0.0, 100.0, range, 0.1, 8.0, FlingEdge::Stop);
        assert!(x > 0.0 && x < range);
        assert!(v > 0.0 && v < 100.0, "the fling slows");
        assert!(!done, "it is still moving");

        // It never leaves the range, and it comes to rest.
        let mut state = (x, v);
        let mut rested = false;
        for _ in 0..600 {
            let (nx, nv, stop) =
                fling_axis(state.0, state.1, range, 1.0 / 120.0, 8.0, FlingEdge::Stop);
            assert!((0.0..=range).contains(&nx), "a stop never overscrolls");
            state = (nx, nv);
            if stop {
                rested = true;
                break;
            }
        }
        assert!(rested, "a fling inside its range settles");
        assert_eq!(state.1, 0.0);
    }

    #[test]
    fn a_stop_ends_at_the_edge_and_a_bounce_springs_back() {
        let range = 10.0;
        let (x, v, done) = fling_axis(range - 1.0, 100.0, range, 0.1, 8.0, FlingEdge::Stop);
        assert_eq!((x, v, done), (range, 0.0, true), "a stop lands on the edge");

        let (over, _, _) = fling_axis(range + 50.0, 100.0, range, 0.05, 8.0, FlingEdge::Bounce);
        assert!(
            over > range,
            "a bounce keeps the overscroll while it springs"
        );

        // Stepping the bounce pulls it back to the edge.
        let mut state = (over, 0.0);
        let mut rested = false;
        for _ in 0..600 {
            let (nx, nv, stop) =
                fling_axis(state.0, state.1, range, 1.0 / 120.0, 8.0, FlingEdge::Bounce);
            state = (nx, nv);
            if stop {
                rested = true;
                break;
            }
        }
        assert!(rested, "the spring settles");
        assert!((state.0 - range).abs() < 0.5);
    }

    #[test]
    fn a_zero_range_fling_rests_at_zero() {
        assert_eq!(
            fling_axis(3.0, 5.0, 0.0, 0.1, 8.0, FlingEdge::Bounce),
            (0.0, 0.0, true)
        );
        assert_eq!(
            fling_axis(f64::NAN, 5.0, 100.0, 0.1, 8.0, FlingEdge::Stop),
            (0.0, 0.0, true),
            "a non-finite offset is no fling"
        );
    }

    #[test]
    fn the_rubber_band_stretches_less_the_further_it_goes() {
        let (r, limit) = (100.0, 240.0);
        assert_eq!(
            rubber_band(50.0, r, limit),
            50.0,
            "inside the range it is the offset"
        );
        let over_10 = rubber_band(110.0, r, limit) - r;
        let over_100 = rubber_band(200.0, r, limit) - r;
        assert!(over_10 > 0.0);
        assert!(over_100 > over_10, "further is still further");
        assert!(over_100 < 100.0, "the stretch is damped");
        assert!(
            rubber_band(1_000_000.0, r, limit) - r < limit,
            "never more than the limit past"
        );
        let under = rubber_band(-50.0, r, limit);
        assert!(under < 0.0 && under > -limit);
        assert_eq!(rubber_band(f64::NAN, r, limit), 0.0);
    }
}
