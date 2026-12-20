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
use gpui::{
    point, px, size, App, Bounds, Corners, Edges, FontWeight, Hsla, PaintQuad, PathBuilder, Pixels,
    Point as GPoint, SharedString, TextAlign, TextRun, Window,
};

use super::{page_to_screen, px_point, Palette, Viewport};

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
    (SMOOTH_TOLERANCE * curves as f64 / SMOOTH_CURVES as f64)
        .clamp(SMOOTH_TOLERANCE, COARSE_TOLERANCE)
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
    figcraft_geom::kurbo::flatten(
        path.iter(),
        outline_tolerance(curves) / zoom,
        |el| match el {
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
        },
    );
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

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A badge's text size, in logical points.
const LABEL_PT: f32 = 10.0;

/// A badge's line box, as a multiple of the point size.
const LABEL_LINE: f32 = 1.2;

/// A badge's horizontal padding, in logical points.
const BADGE_PAD_X: f32 = 5.0;

/// A badge's vertical padding, in logical points.
const BADGE_PAD_Y: f32 = 3.0;

/// The gap between a badge's glyph and its text, in logical points.
const BADGE_GAP: f32 = 4.0;

/// A badge glyph's size, in logical points.
const GLYPH_PT: f32 = 10.0;

/// A badge's height, in logical points: its line box plus its padding.
const BADGE_H: f32 = LABEL_PT * LABEL_LINE + BADGE_PAD_Y * 2.0;

/// The small mark a badge leads with, drawn from GPUI primitives rather than an
/// asset.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Glyph {
    /// A slot: a socket, an outlined square with a dot in it.
    Slot,
    /// An instance: a diamond.
    Instance,
}

/// Page coordinates in, GPUI primitives out, for the outlines and badges over
/// the canvas.
///
/// The same shape as the guides layer's painter: the canvas owns where it
/// paints, and this owns what an outline looks like.
pub struct OutlinePainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
    view: ViewState,
    viewport: Viewport,
    palette: Palette,
}

impl<'a> OutlinePainter<'a> {
    /// A painter for the canvas at `viewport`, on the camera `view`.
    pub fn new(
        window: &'a mut Window,
        app: &'a mut App,
        view: ViewState,
        viewport: Viewport,
        palette: Palette,
    ) -> Self {
        Self {
            window,
            app,
            view,
            viewport,
            palette,
        }
    }

    /// A page point on screen.
    fn at(&self, x: f64, y: f64) -> GPoint<f32> {
        page_to_screen(&self.view, self.viewport, x, y)
    }

    /// One polyline as a solid stroke.
    fn stroke(&mut self, points: &[GPoint<f32>], width: f32, colour: Hsla) {
        let Some((first, rest)) = points.split_first() else {
            return;
        };
        if rest.is_empty() {
            return;
        }
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(px_point(*first));
        for p in rest {
            path.line_to(px_point(*p));
        }
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// One polyline in dashes: `dash[0]` drawn, `dash[1]` skipped.
    fn dash(&mut self, points: &[GPoint<f32>], width: f32, colour: Hsla, dash: [f32; 2]) {
        for pair in points.windows(2) {
            self.dash_line(pair[0], pair[1], width, colour, dash);
        }
    }

    /// One segment in dashes.
    fn dash_line(
        &mut self,
        a: GPoint<f32>,
        b: GPoint<f32>,
        width: f32,
        colour: Hsla,
        dash: [f32; 2],
    ) {
        let on = dash[0].max(0.1);
        let off = dash[1].max(0.0);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = (dx * dx + dy * dy).sqrt();
        if length <= f32::EPSILON {
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let mut start = 0.0;
        while start < length {
            let end = (start + on).min(length);
            let mut path = PathBuilder::stroke(px(width));
            path.move_to(px_point(point(a.x + ux * start, a.y + uy * start)));
            path.line_to(px_point(point(a.x + ux * end, a.y + uy * end)));
            if let Ok(p) = path.build() {
                self.window.paint_path(p, colour);
            }
            start += on + off;
        }
    }

    /// The outlines of hovered, selected and operand layers, styled once.
    pub fn draw_outline(&mut self, style: OutlineStyle, polylines: &[Vec<GPoint<f32>>]) {
        for line in polylines {
            match style.dash {
                Some(dash) => self.dash(line, style.width, style.colour, dash),
                None => self.stroke(line, style.width, style.colour),
            }
        }
    }

    /// A rounded rectangle in `colour`.
    fn fill(&mut self, bounds: Bounds<Pixels>, radius: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: colour.into(),
            border_widths: Default::default(),
            border_color: self.palette.none,
            border_style: Default::default(),
        });
    }

    /// A rounded rectangle's outline, `width` wide, in `colour`.
    fn ring(&mut self, bounds: Bounds<Pixels>, width: f32, radius: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: self.palette.none.into(),
            border_widths: Edges::all(px(width)),
            border_color: colour,
            border_style: Default::default(),
        });
    }

    /// A badge glyph at `at`, `extent` points square, in `colour`.
    fn glyph(&mut self, glyph: Glyph, at: GPoint<f32>, extent: f32, colour: Hsla) {
        match glyph {
            Glyph::Instance => {
                // A diamond: the mark of an instance.
                let c = point(at.x + extent / 2.0, at.y + extent / 2.0);
                let mut path = PathBuilder::fill();
                path.move_to(px_point(point(c.x, at.y)));
                path.line_to(px_point(point(at.x + extent, c.y)));
                path.line_to(px_point(point(c.x, at.y + extent)));
                path.line_to(px_point(point(at.x, c.y)));
                path.close();
                if let Ok(p) = path.build() {
                    self.window.paint_path(p, colour);
                }
            }
            Glyph::Slot => {
                // A socket: an outlined square with a dot in it.
                let b = Bounds::new(point(px(at.x), px(at.y)), size(px(extent), px(extent)));
                self.ring(b, 1.0, 2.0, colour);
                let dot = extent * 0.4;
                let d = Bounds::new(
                    point(
                        px(at.x + (extent - dot) / 2.0),
                        px(at.y + (extent - dot) / 2.0),
                    ),
                    size(px(dot), px(dot)),
                );
                self.fill(d, dot / 2.0, colour);
            }
        }
    }

    /// A badge: `glyph`, then `text` in semibold, on a rounded pill whose
    /// top-left is `at`.
    fn pill(&mut self, glyph: Glyph, text: &str, at: GPoint<f32>, fill: Hsla, ink: Hsla) {
        let height = LABEL_PT * LABEL_LINE;
        let mut font = self.window.text_style().font();
        font.weight = FontWeight::SEMIBOLD;
        let run = TextRun {
            len: text.len(),
            font,
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(LABEL_PT),
            &[run],
            None,
        );
        let w = f32::from(line.width());
        let b = Bounds::new(
            point(px(at.x), px(at.y)),
            size(
                px(BADGE_PAD_X * 2.0 + GLYPH_PT + BADGE_GAP + w),
                px(BADGE_H),
            ),
        );
        self.fill(b, BADGE_H / 2.0, fill);
        self.glyph(
            glyph,
            point(
                at.x + BADGE_PAD_X,
                at.y + BADGE_PAD_Y + (height - GLYPH_PT) / 2.0,
            ),
            GLYPH_PT,
            ink,
        );
        let _ = line.paint(
            point(
                px(at.x + BADGE_PAD_X + GLYPH_PT + BADGE_GAP),
                px(at.y + BADGE_PAD_Y),
            ),
            px(height),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// Where a badge for `bounds` sits: just above its top-left corner, kept
    /// inside the viewport.
    fn badge_at(&self, bounds: Bounds<Pixels>) -> GPoint<f32> {
        let viewport = self.viewport.bounds();
        let (left, top) = (f32::from(viewport.left()), f32::from(viewport.top()));
        point(
            f32::from(bounds.left()).max(left + 2.0),
            (f32::from(bounds.top()) - BADGE_H - 2.0).max(top + 2.0),
        )
    }

    /// The slots [`slots_shown`] names: each slot's dashed component-coloured
    /// outline, and a badge with the slot icon and the slot's name.
    pub fn slot_badges(
        &mut self,
        doc: &Document,
        sel: &[NodeId],
        drop: Option<NodeId>,
        page: NodeId,
    ) {
        for (id, name) in slots_shown(doc, sel, drop, page) {
            let Some(rect) = doc.world_bounds(id) else {
                continue;
            };
            let a = self.at(rect.x0, rect.y0);
            let b = self.at(rect.x1, rect.y1);
            let outline = vec![
                point(a.x, a.y),
                point(b.x, a.y),
                point(b.x, b.y),
                point(a.x, b.y),
                point(a.x, a.y),
            ];
            self.draw_outline(OutlineStyle::slot(self.palette.component), &[outline]);
            let bounds = Bounds::from_corners(px_point(a), px_point(b));
            let at = self.badge_at(bounds);
            self.pill(
                Glyph::Slot,
                &name,
                at,
                self.palette.component,
                self.palette.white,
            );
        }
    }

    /// The instance an Alt-drop of a component would swap: its box tinted, a
    /// 2 px component outline, and a badge with the instance icon and `label`.
    pub fn swap_highlight(&mut self, bounds: Bounds<Pixels>, label: &str) {
        self.fill(bounds, 2.0, self.palette.component.alpha(0.12));
        self.ring(bounds, 2.0, 2.0, self.palette.component);
        let at = self.badge_at(bounds);
        self.pill(
            Glyph::Instance,
            label,
            at,
            self.palette.component,
            self.palette.white,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{
        canvas, div, rgb, Context, InteractiveElement, IntoElement, ParentElement, Render, Styled,
        TestAppContext,
    };

    fn colour() -> Hsla {
        Hsla::from(rgb(0xff0000))
    }

    #[test]
    fn the_tolerance_stays_smooth_until_the_curve_count_grows() {
        assert_eq!(outline_tolerance(0), SMOOTH_TOLERANCE);
        assert_eq!(outline_tolerance(SMOOTH_CURVES), SMOOTH_TOLERANCE);
        assert_eq!(outline_tolerance(25 * SMOOTH_CURVES), COARSE_TOLERANCE);
        assert_eq!(outline_tolerance(usize::MAX), COARSE_TOLERANCE);
        let mut last = 0.0;
        for curves in [0, 1, SMOOTH_CURVES, 2 * SMOOTH_CURVES, 25 * SMOOTH_CURVES] {
            let tolerance = outline_tolerance(curves);
            assert!(
                tolerance >= last,
                "{curves} curves: {tolerance} after {last}"
            );
            last = tolerance;
        }
    }

    #[test]
    fn each_style_names_what_it_outlines() {
        let colour = colour();
        assert_eq!(
            OutlineStyle::hover(colour),
            OutlineStyle {
                width: 1.5,
                colour,
                dash: None
            },
            "the hover reads over a selection"
        );
        assert_eq!(OutlineStyle::selection(colour).width, 1.0);
        assert_eq!(
            OutlineStyle::operand(colour).colour,
            colour.alpha(0.6),
            "an operand is faded"
        );
        assert_eq!(OutlineStyle::slice(colour).dash, Some(SLOT_DASH));
        assert_eq!(OutlineStyle::slot(colour).dash, Some(SLOT_DASH));
        assert_eq!(
            OutlineStyle::swap_target(colour).width,
            2.0,
            "a swap target is heavy"
        );
        assert_eq!(OutlineStyle::mask(colour).dash, None);
    }

    /// A 100 by 50 ellipse at (10, 20).
    fn ellipse(doc: &mut Document) -> NodeId {
        doc.create(
            doc.pages[0],
            NodeKind::Ellipse {
                start: 0.0,
                sweep: std::f64::consts::TAU,
                inner: 0.0,
            },
            "Ellipse",
            10.0,
            20.0,
            100.0,
            50.0,
        )
        .expect("an ellipse")
    }

    /// A camera showing the page at `zoom`.
    fn camera(zoom: f64) -> ViewState {
        ViewState {
            zoom,
            vw: 800.0,
            vh: 600.0,
            ..ViewState::default()
        }
    }

    /// A viewport at the window's top-left, 800 x 600.
    fn viewport() -> Viewport {
        Viewport {
            origin: point(0.0, 0.0),
            size: (800.0, 600.0),
        }
    }

    #[test]
    fn a_box_layer_has_no_path_but_a_shaped_or_rounded_one_does() {
        let mut doc = Document::new("outline");
        let page = doc.pages[0];
        let plain = doc
            .create(page, NodeKind::Rectangle, "Plain", 0.0, 0.0, 20.0, 10.0)
            .expect("a rectangle");
        assert!(
            outline_path(&doc, doc.node(plain).expect("the layer")).is_none(),
            "a plain box is drawn as its box"
        );
        let rounded = doc
            .create(page, NodeKind::Rectangle, "Rounded", 0.0, 0.0, 20.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(rounded).expect("the layer").corners.radii[2] = 4.0;
        assert!(
            outline_path(&doc, doc.node(rounded).expect("the layer")).is_some(),
            "a rounded box is outlined along its corners"
        );
        let ellipse = ellipse(&mut doc);
        assert!(
            outline_path(&doc, doc.node(ellipse).expect("the layer")).is_some(),
            "an ellipse is shaped"
        );
    }

    #[test]
    fn a_shaped_outline_is_flattened_into_the_windows_pixels() {
        let mut doc = Document::new("outline");
        let id = ellipse(&mut doc);
        let at = |zoom: f64| {
            outline_polylines(&doc, id, &camera(zoom), viewport())
                .expect("the ellipse has an outline")
        };
        let one = at(1.0);
        assert!(!one.is_empty(), "the outline is a polyline");
        let min = page_to_screen(&camera(1.0), viewport(), 10.0, 20.0);
        let max = page_to_screen(&camera(1.0), viewport(), 110.0, 70.0);
        let (x0, y0, x1, y1) = (min.x, min.y, max.x, max.y);
        for line in &one {
            for p in line {
                assert!(
                    p.x >= x0 - 1.0 && p.x <= x1 + 1.0 && p.y >= y0 - 1.0 && p.y <= y1 + 1.0,
                    "{p:?} escapes the ellipse's box ({x0}, {y0}) to ({x1}, {y1})"
                );
            }
        }
        let points = |lines: &[Vec<GPoint<f32>>]| lines.iter().map(Vec::len).sum::<usize>();
        assert!(
            points(&at(2.0)) >= points(&one),
            "zoomed in, the same curve flattens at least as finely"
        );
    }

    /// A document with a component whose slot property `Content` sits on `slot`:
    /// (doc, page, component, slot).
    fn slot_doc() -> (Document, NodeId, NodeId, NodeId) {
        use figcraft_doc::{PropDef, SlotSettings};
        use figcraft_engine::components::SLOT;

        let mut doc = Document::new("slots");
        let page = doc.pages[0];
        let component = doc
            .create(page, NodeKind::Frame, "Card", 0.0, 0.0, 100.0, 100.0)
            .expect("a component");
        let slot = doc
            .create(component, NodeKind::Frame, "Content", 0.0, 0.0, 50.0, 50.0)
            .expect("a slot");
        doc.get_mut(slot)
            .expect("the slot")
            .prop_refs
            .insert(SLOT.to_owned(), "Content".to_owned());
        doc.get_mut(component).expect("the component").kind = NodeKind::Component {
            description: String::new(),
            props: [(
                "Content".to_owned(),
                PropDef::Slot {
                    preferred: Vec::new(),
                    settings: SlotSettings::default(),
                },
            )]
            .into_iter()
            .collect(),
            prop_order: vec!["Content".to_owned()],
        };
        (doc, page, component, slot)
    }

    #[test]
    fn a_selected_components_slot_is_badged() {
        let (doc, page, component, slot) = slot_doc();
        assert_eq!(
            slots_shown(&doc, &[component], None, page),
            vec![(slot, "Content".to_owned())],
            "the selected component's slot is badged"
        );
        assert!(
            slots_shown(&doc, &[], None, page).is_empty(),
            "no selection, no badge"
        );
    }

    #[test]
    fn a_component_is_outlined_in_the_component_colour() {
        let mut doc = Document::new("outline");
        let page = doc.pages[0];
        let plain = doc
            .create(page, NodeKind::Rectangle, "Plain", 0.0, 0.0, 20.0, 10.0)
            .expect("a rectangle");
        let component = doc
            .create(page, NodeKind::Frame, "Component", 0.0, 0.0, 20.0, 10.0)
            .expect("a frame");
        doc.get_mut(component).expect("the layer").kind = NodeKind::Component {
            description: String::new(),
            props: Default::default(),
            prop_order: Vec::new(),
        };
        let palette = Palette::new();
        assert_eq!(
            outline_colour(&doc, plain, palette),
            palette.accent,
            "an ordinary layer is the accent"
        );
        assert_eq!(
            outline_colour(&doc, component, palette),
            palette.component,
            "a component names itself"
        );
    }

    // --- the painter, in a real window -------------------------------------

    /// A view painting an outline and a slot badge through the painter.
    struct PainterView {
        doc: Document,
        component: NodeId,
        page: NodeId,
    }

    impl Render for PainterView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let doc = self.doc.clone();
            let (component, page) = (self.component, self.page);
            div()
                .id("outline-painter")
                .debug_selector(|| "outline-painter".to_owned())
                .w(px(400.0))
                .h(px(300.0))
                .child(
                    canvas(
                        |bounds, _window, _app| bounds,
                        move |bounds, _prepainted, window, app| {
                            let view = ViewState {
                                zoom: 1.0,
                                vw: f64::from(bounds.size.width),
                                vh: f64::from(bounds.size.height),
                                ..ViewState::default()
                            };
                            let viewport = Viewport {
                                origin: point(
                                    f32::from(bounds.origin.x),
                                    f32::from(bounds.origin.y),
                                ),
                                size: (f32::from(bounds.size.width), f32::from(bounds.size.height)),
                            };
                            let palette = Palette::new();
                            let a = page_to_screen(&view, viewport, 10.0, 10.0);
                            let b = page_to_screen(&view, viewport, 110.0, 60.0);
                            let line = vec![
                                point(a.x, a.y),
                                point(b.x, a.y),
                                point(b.x, b.y),
                                point(a.x, b.y),
                                point(a.x, a.y),
                            ];
                            let mut painter =
                                OutlinePainter::new(window, app, view, viewport, palette);
                            painter.draw_outline(OutlineStyle::selection(palette.accent), &[line]);
                            painter.slot_badges(&doc, &[component], None, page);
                        },
                    )
                    .absolute()
                    .size_full(),
                )
        }
    }

    #[gpui::test]
    fn the_painter_draws_an_outline_and_a_slot_badge(cx: &mut TestAppContext) {
        let (doc, page, component, _slot) = slot_doc();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| PainterView {
            doc,
            component,
            page,
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(400.0), px(300.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("outline-painter").is_some(),
            "the painter drew in the window"
        );
    }
}
