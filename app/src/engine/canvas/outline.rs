//! Canvas outlines: the outlines drawn over the page, and the badges that go
//! with them.
//!
//! Ported from figcraft's `ui-egui/src/canvas/outline.rs`, which is the
//! specification. The canvas already paints the plain shape and box outlines
//! inline ([`super::EngineCanvas`]); this module owns what that inline code does
//! not do:
//!
//! - **rounded-corner outlines.** A rectangle, frame, component, set, instance
//!   or section with a corner radius is outlined along each corner's radius and
//!   its smoothing, whatever the stroke's alignment, instead of along its box.
//!   The inline code only knows ellipses, vectors, polygons, stars and boolean
//!   groups.
//! - **adaptive flattening.** [`outline_tolerance`] keeps a curve at 0.02 pt on
//!   screen up to [`SMOOTH_CURVES`] curved segments and coarsens a heavy path
//!   towards 0.5 pt, instead of flattening everything at a fixed 0.5 pt.
//! - **slot badges.** The dashed component-coloured outline, slot icon and name
//!   of the slots of the selected components and instances, of a slot being
//!   dropped onto, and of the empty instance slots whose settings outline them.
//! - **the swap highlight.** The tinted box, the 2 px component outline and the
//!   "Swap instance" pill with the instance icon.
//!
//! # Where an outline comes from
//!
//! [`outline_path`] is the layer's own geometry when that is not just its box:
//! the path the fill draws (`figcraft_render::node_outline`), in the layer's
//! local space. [`outline_polylines`] puts it through the world transform,
//! flattens it at the screen tolerance for the curve count, and projects it to
//! window pixels, so a rotated or nested layer is outlined where it is drawn.
//!
//! # The painter
//!
//! [`OutlinePainter`] turns page coordinates into GPUI primitives, the same
//! way `GuidesLayer` and the drag sprite do: a `&mut Window`, a `&mut App`, the
//! camera, the viewport and the canvas's [`Palette`]. The canvas owns where it
//! paints; this module owns what an outline looks like.
//!
//! # What is not here
//!
//! Nothing depends on the editor's runtime state beyond the camera: no
//! selection, hover or drop target is read from the session. The caller passes
//! the layers it wants outlined, so the same functions serve the canvas, a
//! panel and a test.

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_engine::ViewState;
use figcraft_geom::kurbo::{BezPath, PathEl};
use gpui::{Hsla, Point as GPoint};

use super::{page_to_screen, Palette, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How far, in screen points, a flattened outline may stray from its curve
/// while it is still counted as smooth.
const SMOOTH_TOLERANCE: f64 = 0.02;

/// The coarsest an outline is flattened, in screen points: the fixed tolerance
/// the canvas used before, kept for paths heavy enough that a finer one would
/// cost more than it shows.
const COARSE_TOLERANCE: f64 = 0.5;

/// The most curved segments an outline flattens at the smooth 0.02 pt
/// ([`outline_tolerance`]).
pub const SMOOTH_CURVES: usize = 200;

/// The dash pattern of a slot's outline (on, off), in logical pixels.
pub const SLOT_DASH: [f32; 2] = [4.0, 3.0];

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// How an outline is drawn: its width, its colour and, for the outlines that
/// are dashed, the dash pattern.
///
/// The constructors name what is being outlined rather than how, so a caller
/// says [`OutlineStyle::hover`] instead of passing a width and a dash around,
/// and a bool never has to stand for "dashed".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutlineStyle {
    /// The line width, in logical pixels.
    pub width: f32,
    /// The line colour.
    pub colour: Hsla,
    /// The dash pattern (on, off) in logical pixels, or `None` for a solid line.
    pub dash: Option<[f32; 2]>,
}

impl OutlineStyle {
    /// The outline under the pointer: thin and solid, a little heavier than a
    /// selection so it reads over it.
    pub fn hover(colour: Hsla) -> Self {
        Self {
            width: 1.5,
            colour,
            dash: None,
        }
    }

    /// A selected layer.
    pub fn selection(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: None,
        }
    }

    /// An operand of a boolean group being edited: faded, so the live result
    /// stays the thing that reads.
    pub fn operand(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour: colour.alpha(0.6),
            dash: None,
        }
    }

    /// A mask, which does not draw itself.
    pub fn mask(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: None,
        }
    }

    /// A frame, when frame outlines are shown.
    pub fn frame(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: None,
        }
    }

    /// A slice, when slices are shown: dashed, because a slice is an export
    /// region rather than a drawn layer.
    pub fn slice(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: Some(SLOT_DASH),
        }
    }

    /// The layer a drag would drop into.
    pub fn drop_target(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: None,
        }
    }

    /// The instance an Alt-drop of a component would swap: heavy, in the
    /// component colour.
    pub fn swap_target(colour: Hsla) -> Self {
        Self {
            width: 2.0,
            colour,
            dash: None,
        }
    }

    /// A slot: dashed, in the component colour.
    pub fn slot(colour: Hsla) -> Self {
        Self {
            width: 1.0,
            colour,
            dash: Some(SLOT_DASH),
        }
    }
}

/// The path a layer's hover and selection outline follows, in its own space,
/// when that is not just its box: the shape of ellipses, vectors, polygons,
/// stars and boolean groups, and of rectangles and frames with rounded corners
/// (each corner's radius and the smoothing, as the fill draws them, whatever
/// the stroke's alignment).
pub fn outline_path(doc: &Document, n: &Node) -> Option<BezPath> {
    let shaped = match n.kind {
        NodeKind::Ellipse { .. }
        | NodeKind::Vector { .. }
        | NodeKind::Polygon { .. }
        | NodeKind::Star { .. }
        | NodeKind::BooleanOp { .. } => true,
        NodeKind::Rectangle
        | NodeKind::Frame
        | NodeKind::Component { .. }
        | NodeKind::ComponentSet { .. }
        | NodeKind::Instance { .. }
        | NodeKind::Section { .. } => n.corners.radii.iter().any(|r| *r > 0.0),
        _ => false,
    };
    if !shaped {
        return None;
    }
    figcraft_render::node_outline(doc, n).map(|(p, _)| p)
}

/// How far, in screen points, the flattened outline of a path with `curves`
/// curved segments may stray from it.
///
/// Up to [`SMOOTH_CURVES`] curves it is 0.02, so the outline bends smoothly.
/// Above that it grows with the count, up to 0.5 at 25 times as many. The
/// outline is flattened again each frame the view moves or the layer is
/// hovered, so a heavy vector keeps about as many points as the fixed 0.5 gave
/// it.
pub fn outline_tolerance(curves: usize) -> f64 {
    (SMOOTH_TOLERANCE * curves as f64 / SMOOTH_CURVES as f64).clamp(SMOOTH_TOLERANCE, COARSE_TOLERANCE)
}

/// [`outline_path`] on screen, flattened into polylines: the path in window
/// pixels, world-transformed and flattened at [`outline_tolerance`] for its
/// curve count, divided by the zoom so the tolerance is in screen points.
///
/// `None` for a box-shaped layer (see [`outline_path`]): the caller draws its
/// box instead.
pub fn outline_polylines(
    doc: &Document,
    id: NodeId,
    view: &ViewState,
    viewport: Viewport,
) -> Option<Vec<Vec<GPoint<f32>>>> {
    let n = doc.node(id)?;
    let path = outline_path(doc, n)?;
    let world = doc.world_transform(id);
    let curves = path
        .elements()
        .iter()
        .filter(|el| matches!(el, PathEl::QuadTo(..) | PathEl::CurveTo(..)))
        .count();
    let zoom = view.zoom.max(1e-9);
    let mut out = Vec::new();
    let mut cur: Vec<GPoint<f32>> = Vec::new();
    figcraft_geom::kurbo::flatten(path.iter(), outline_tolerance(curves) / zoom, |el| {
        match el {
            PathEl::MoveTo(p) => {
                if cur.len() > 1 {
                    out.push(std::mem::take(&mut cur));
                }
                cur.clear();
                let q = world * p;
                cur.push(page_to_screen(view, viewport, q.x, q.y));
            }
            PathEl::LineTo(p) => {
                let q = world * p;
                cur.push(page_to_screen(view, viewport, q.x, q.y));
            }
            PathEl::ClosePath => {
                if let Some(f) = cur.first().copied() {
                    cur.push(f);
                }
            }
            _ => {}
        }
    });
    if cur.len() > 1 {
        out.push(cur);
    }
    Some(out)
}

/// The outline colour for a layer: the component colour for components, sets
/// and instances and every layer in them, the page's overlay `accent`
/// otherwise.
pub fn outline_colour(doc: &Document, id: NodeId, palette: Palette) -> Hsla {
    use figcraft_engine::components::{owning_component, owning_instance};
    let set = matches!(
        doc.node(id).map(|n| &n.kind),
        Some(NodeKind::ComponentSet { .. })
    );
    if set || owning_component(doc, id).is_some() || owning_instance(doc, id).is_some() {
        palette.component
    } else {
        palette.accent
    }
}

/// The slots to badge on `page`, with their names: those of the selected
/// components and instances (and of the ones the selected layers are in), the
/// slot being dropped onto, and the empty instance slots whose settings
/// outline them.
///
/// Hidden layers, and the contents of sections that hide them, are passed
/// over with everything in them. Only an instance's copy of a slot has a
/// source, so the emptiness test is cheap before the walk.
pub fn slots_shown(
    doc: &Document,
    sel: &[NodeId],
    drop: Option<NodeId>,
    page: NodeId,
) -> Vec<(NodeId, String)> {
    use figcraft_engine::components::{
        owning_component, owning_instance, slot_def, slot_name, slots_of,
    };
    let mut roots: Vec<NodeId> = Vec::new();
    for id in sel {
        let root = match doc.node(*id).map(|n| &n.kind) {
            Some(
                NodeKind::Instance { .. }
                | NodeKind::Component { .. }
                | NodeKind::ComponentSet { .. },
            ) => Some(*id),
            _ => owning_instance(doc, *id).or_else(|| owning_component(doc, *id)),
        };
        if let Some(r) = root.filter(|r| !roots.contains(r)) {
            roots.push(r);
        }
    }
    let mut slots: Vec<(NodeId, String)> = roots.iter().flat_map(|r| slots_of(doc, *r)).collect();
    if let Some(d) = drop {
        if !slots.iter().any(|(s, _)| *s == d) {
            if let Some(name) = slot_name(doc, d) {
                slots.push((d, name));
            }
        }
    }
    let mut stack: Vec<NodeId> = doc
        .node(page)
        .map(|p| p.children.clone())
        .unwrap_or_default();
    while let Some(d) = stack.pop() {
        let Some(n) = doc.node(d).filter(|n| n.visible) else {
            continue;
        };
        if !n.hides_contents() {
            stack.extend(n.children.iter().copied());
        }
        if !matches!(n.kind, NodeKind::Frame)
            || !n.children.is_empty()
            || n.source.is_none()
            || slots.iter().any(|(s, _)| *s == d)
        {
            continue;
        }
        if let Some((name, ..)) = slot_def(doc, d).filter(|(_, _, s)| s.show_empty) {
            if owning_instance(doc, d).is_some() {
                slots.push((d, name.to_string()));
            }
        }
    }
    slots
}
