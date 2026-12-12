//! Selection handles on the canvas: the corner and edge grips a layer shows.
//!
//! Ported 1:1 from figcraft's selection-handle model and hit geometry,
//! `crates/engine/src/canvas/tools/handles.rs` (`handle_at`, `handles_among`,
//! `handle_cursor`, `selection_box`, `box_sides_px`, `locked_in`). The drawing
//! half lived in `crates/ui-egui/src/handles.rs`, which is not in this
//! repository's vendored engine (the egui front end is deliberately excluded
//! from the workspace), so the picture is rebuilt here from the same model: an
//! upright square on each handle, white with the accent ring, and the pointer's
//! resize (or rotate) cursor over it.
//!
//! # What a selection shows
//!
//! A selection has one handle box ([`figcraft_engine::tools::selection_box`]):
//! one layer's own box, or the page-aligned bounds of several. The handles on
//! it are:
//!
//! - a box: its four corners (edges and the rotation zones outside the corners
//!   answer the pointer too, they are just not drawn);
//! - a line (zero height): its two end corners only;
//! - a width-only box (a code block or a strip of tape, `board::width_only`):
//!   only its left and right edges;
//! - nothing when nothing is selected, when a selected layer is locked (or is
//!   inside a locked layer), or when the box is smaller than its handles on
//!   screen ([`SMALL_BOX_PX`]): a tiny box shows just its outline, and its
//!   handles still answer just outside it.
//!
//! The hit geometry is the engine's own [`handles_among`]: the nearest corner
//! within reach, then the nearest edge, then the rotation zone outside a
//! corner. Inside the box the reaches shrink to a quarter of its shorter side,
//! so a press in the middle of a small layer moves it instead of resizing it.
//!
//! [`handles_among`]: figcraft_engine::tools::handle_at_corners

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::tools::{box_sides_px, locked_in, Handle, SMALL_BOX_PX};
use figcraft_geom::Point;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// How near the pointer must be to a handle to grab it, in screen pixels.
///
/// figcraft's `handles::HANDLE_PX`, private to the engine.
const HANDLE_PX: f64 = 5.0;

/// How far outside a corner the rotation zone reaches, in screen pixels.
///
/// figcraft's `handles::ROTATE_PX`, private to the engine.
const ROTATE_PX: f64 = 18.0;

/// What the selection's handle box is, which decides the handles it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoxKind {
    /// A box: four corners, four edges and four rotation zones.
    Box,
    /// A line (zero height): its two ends only, no edges and no rotation.
    Line,
    /// A width-only box (a code block or tape): only its left and right edges.
    WidthOnly,
}

impl BoxKind {
    /// The kind of `sel`'s box, from the layers it holds.
    fn of(doc: &Document, sel: &[NodeId]) -> Self {
        let is_line = matches!(sel, [id] if doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Line)));
        if is_line {
            return Self::Line;
        }
        if figcraft_engine::board::width_only(doc, sel) {
            return Self::WidthOnly;
        }
        Self::Box
    }
}

/// The selection's handle box: where it is, and which handles it shows.
///
/// Built by [`Self::of`]; `None` is "no handles", and each reason is a
/// condition documented on that function.
#[derive(Clone, Debug, PartialEq)]
pub struct HandleModel {
    /// The box's corners in page coordinates: tl, tr, br, bl.
    corners: [Point; 4],
    /// What the box is, which decides the handles drawn and grabbable.
    kind: BoxKind,
}

impl HandleModel {
    /// The handles `sel` shows at `zoom`, or `None` when they are hidden.
    ///
    /// Hidden when:
    ///
    /// - nothing is selected;
    /// - a selected layer is locked, or inside a locked layer
    ///   ([`locked_in`]): it can be selected in the layers panel but not moved
    ///   or resized on the canvas;
    /// - the box has no size on screen: both sides shorter than
    ///   [`SMALL_BOX_PX`], where the handles would cover the box (the handles
    ///   still answer just outside it, which this layer does not draw);
    /// - the zoom is not a positive finite number.
    pub fn of(doc: &Document, sel: &[NodeId], zoom: f64) -> Option<Self> {
        if sel.is_empty() || sel.iter().any(|i| locked_in(doc, *i)) {
            return None;
        }
        if !(zoom.is_finite() && zoom > 0.0) {
            return None;
        }
        let corners = figcraft_engine::tools::selection_box(doc, sel)?;
        if box_sides_px(&corners, zoom).1 < SMALL_BOX_PX {
            return None;
        }
        Some(Self {
            corners,
            kind: BoxKind::of(doc, sel),
        })
    }

    /// The box's corners (tl, tr, br, bl), in page coordinates.
    pub fn corners(&self) -> &[Point; 4] {
        &self.corners
    }

    /// What the box is.
    pub fn kind(&self) -> BoxKind {
        self.kind
    }

    /// The handles drawn on the box, in drawing order.
    pub fn drawn(&self) -> Vec<Handle> {
        match self.kind {
            BoxKind::Box => (0..4).map(Handle::Corner).collect(),
            BoxKind::Line => vec![Handle::Corner(0), Handle::Corner(1)],
            BoxKind::WidthOnly => vec![Handle::Edge(1), Handle::Edge(3)],
        }
    }

    /// Where handle `h` sits on the box, in page coordinates: a corner, an
    /// edge's middle, or (for a rotation zone) the corner it turns about.
    pub fn at(&self, h: Handle) -> Option<Point> {
        let i = match h {
            Handle::Corner(i) | Handle::Edge(i) | Handle::Rotate(i) => usize::from(i),
        };
        let a = *self.corners.get(i)?;
        Some(match h {
            Handle::Edge(_) => {
                let b = self.corners[(i + 1) % 4];
                Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0)
            }
            Handle::Corner(_) | Handle::Rotate(_) => a,
        })
    }

    /// Which handle of the box is under `p`: the engine's `handles_among`, with
    /// the corners and edges this box kind allows (the rotation zones stay), so
    /// one left out never hides an allowed one near it.
    pub fn handle_at(&self, p: Point, zoom: f64) -> Option<Handle> {
        if !(zoom.is_finite() && zoom > 0.0) {
            return None;
        }
        let tol = HANDLE_PX / zoom;
        let is_line = self.kind == BoxKind::Line;
        // Inside the box, handles reach in at most a quarter of its shorter
        // side, so that a press in the middle of a small layer moves it;
        // outside it they reach as far as ever.
        let inner = if !is_line && in_quad(&self.corners, p) {
            box_sides_px(&self.corners, zoom).0 / 4.0 / zoom
        } else {
            f64::INFINITY
        };
        let (corner_reach, edge_reach) = ((tol * 1.6).min(inner), tol.min(inner));
        let resizes = |h: Handle| {
            self.kind != BoxKind::WidthOnly || matches!(h, Handle::Edge(1 | 3))
        };
        // The nearest corner, then the nearest edge, in reach (a small box's
        // reaches overlap).
        let nearest = |mut hits: Vec<(f64, Handle)>| {
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            hits.first().map(|(_, h)| *h)
        };
        let corner = nearest(
            self.corners
                .iter()
                .enumerate()
                .filter(|(i, _)| !(is_line && *i >= 2))
                .map(|(i, c)| ((*c - p).hypot(), Handle::Corner(i as u8)))
                .filter(|(d, h)| *d <= corner_reach && resizes(*h))
                .collect(),
        );
        if corner.is_some() {
            return corner;
        }
        if !is_line {
            let edge = nearest(
                (0..4)
                    .filter_map(|i| {
                        let (a, b) = (self.corners[i], self.corners[(i + 1) % 4]);
                        let (d, t) = nearest_on_segment(p, a, b);
                        (d <= edge_reach && t > 0.05 && t < 0.95 && resizes(Handle::Edge(i as u8)))
                            .then_some((d, Handle::Edge(i as u8)))
                    })
                    .collect(),
            );
            if edge.is_some() {
                return edge;
            }
        }
        // Rotation zones: just outside each corner.
        let center = Point::new(
            self.corners.iter().map(|c| c.x).sum::<f64>() / 4.0,
            self.corners.iter().map(|c| c.y).sum::<f64>() / 4.0,
        );
        let rot = ROTATE_PX / zoom;
        for (i, c) in self.corners.iter().enumerate() {
            let d = (*c - p).hypot();
            let outward = (p - *c).dot(*c - center) > 0.0;
            if d <= rot && d > tol && outward {
                return Some(Handle::Rotate(i as u8));
            }
        }
        None
    }
}

/// Whether `p` is inside the convex quadrilateral `q` (either winding; edges
/// included).
fn in_quad(q: &[Point; 4], p: Point) -> bool {
    let (mut left, mut right) = (false, false);
    for (a, b) in q.iter().zip(q.iter().cycle().skip(1)) {
        let side = (*b - *a).cross(p - *a);
        if !side.is_finite() {
            return false;
        }
        left |= side < 0.0;
        right |= side > 0.0;
    }
    // On one side of every edge (a point can't be on all four edges of a quad
    // with an area).
    left != right
}

/// How far `p` is from the segment `a`–`b`, and where along it (0..1) the
/// nearest point lies: `figcraft_geom::kurbo::Line::nearest`, without the
/// dependency on kurbo's curve API.
fn nearest_on_segment(p: Point, a: Point, b: Point) -> (f64, f64) {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if !(len2 > 0.0) || !len2.is_finite() {
        return ((p - a).hypot(), 0.0);
    }
    let ap = p - a;
    let t = ((ap.x * ab.x + ap.y * ab.y) / len2).clamp(0.0, 1.0);
    let q = Point::new(a.x + ab.x * t, a.y + ab.y * t);
    ((p - q).hypot(), t)
}
