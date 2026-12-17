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

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::tools::{
    box_sides_px, locked_in, Cursor, Handle, PointerKind, ToolId, SMALL_BOX_PX,
};
use figcraft_engine::{Session, ViewState};
use figcraft_geom::{Point, Vec2};
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, Modifiers, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, Pixels, Point as GPoint, Styled,
    Window,
};

use crate::theme;

use super::{cursors, page_to_screen, pointer_event, screen_to_page, Mods, Viewport};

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
        let is_line =
            matches!(sel, [id] if doc.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Line)));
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
        let resizes =
            |h: Handle| self.kind != BoxKind::WidthOnly || matches!(h, Handle::Edge(1 | 3));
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

    /// The axis handle `h` drags along, in degrees (0 = right, 90 = down): the
    /// engine's `handle_cursor` angles.
    ///
    /// A corner is the bisector of its two sides, taken along the box's own
    /// axes (not the diagonal), so a wide or tall box still gets a diagonal
    /// cursor; a box with no width or height falls back to the diagonal. An
    /// edge is its side turned a quarter; a rotation zone is the ray from the
    /// box's centre to its corner.
    pub fn handle_degrees(&self, h: Handle) -> Option<f64> {
        let c = &self.corners;
        let angle = |a: Point, b: Point| (b - a).atan2().to_degrees();
        let i = match h {
            Handle::Corner(i) | Handle::Edge(i) | Handle::Rotate(i) => usize::from(i).min(3),
        };
        Some(match h {
            Handle::Corner(_) => {
                let a = c[i];
                let unit = |v: Vec2| {
                    let len = v.hypot();
                    (len.is_finite() && len > 1e-9).then(|| v / len)
                };
                match (unit(c[(i + 1) % 4] - a), unit(c[(i + 3) % 4] - a)) {
                    (Some(u), Some(v)) => (u + v).atan2().to_degrees(),
                    _ => angle(a, c[(i + 2) % 4]),
                }
            }
            Handle::Edge(_) => angle(c[i], c[(i + 1) % 4]) + 90.0,
            Handle::Rotate(_) => {
                let centre = Point::new(
                    c.iter().map(|p| p.x).sum::<f64>() / 4.0,
                    c.iter().map(|p| p.y).sum::<f64>() / 4.0,
                );
                angle(centre, c[i])
            }
        })
    }

    /// What the pointer shows over `h`: the nearest system resize arrow for a
    /// corner or edge, the drawn rotate glyph for a rotation zone.
    pub fn cursor(&self, h: Handle) -> Option<cursors::Shown> {
        let degrees = self.handle_degrees(h)?;
        if !degrees.is_finite() {
            return Some(cursors::Shown::System(gpui::CursorStyle::Arrow));
        }
        Some(match h {
            Handle::Rotate(_) => cursors::of(Cursor::Rotate(degrees)),
            _ => cursors::Shown::System(cursors::resize_style(degrees)),
        })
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

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// The side of a handle square, in logical pixels: figcraft's
/// `CORNER_SQUARE_PX` is 4, its half-side, so the square is 8 across.
const CORNER_PX: f32 = 8.0;

/// The side of the square under the pointer, or one being dragged: a little
/// larger, so the grab reads.
const HOVER_PX: f32 = 10.0;

/// The width of a handle's border, in logical pixels.
const LINE_PX: f32 = 1.0;

/// What the handles layer remembers between frames.
#[derive(Clone, Debug)]
pub struct HandleState {
    /// The handle a press grabbed, until the release.
    drag: Option<Handle>,
    /// Where the canvas is: the layer's own bounds.
    viewport: Viewport,
    /// The hitbox the pointer is captured on while a handle is dragged.
    hitbox: Option<Hitbox>,
}

impl Default for HandleState {
    fn default() -> Self {
        Self {
            drag: None,
            viewport: Viewport::empty(),
            hitbox: None,
        }
    }
}

/// The selection-handles layer: the handle squares over the canvas, their
/// cursors, and the drag that resizes through the engine.
///
/// A plain element rather than an entity, for the same reason as the guides
/// layer: it is mounted over the canvas and must be drawn again whenever the
/// canvas is (a pan moves every handle), so it must not be cached the way an
/// entity's element is. What it remembers between frames lives in a cell the
/// canvas owns ([`HandleState`]).
///
/// It writes nothing itself: a handle drag is forwarded to the engine as
/// pointer events, and the engine's Move tool resizes or rotates the layers
/// through its own gesture and history (`node.set` under the hood). Moving and
/// resizing are geometry, Owner A, and the save path writes them back to the
/// authored source (`app/src/engine/source_edits.rs::geometry` emits the
/// width, height and placement edits).
pub struct HandlesLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The canvas's keyboard focus: a press on a handle gives the canvas the
    /// keyboard, since the canvas never sees the press (it is stopped here).
    focus: FocusHandle,
    /// The gesture in progress, and where the canvas is.
    state: Rc<RefCell<HandleState>>,
}

impl HandlesLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(
        session: Rc<RefCell<Session>>,
        focus: FocusHandle,
        state: Rc<RefCell<HandleState>>,
    ) -> Self {
        Self {
            session,
            focus,
            state,
        }
    }

    /// The layer's element: the handle squares, and the pointer handlers.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_focus = self.focus.clone();
        let down_state = Rc::clone(&self.state);
        let move_session = Rc::clone(&self.session);
        let move_state = Rc::clone(&self.state);
        let up_session = Rc::clone(&self.session);
        let up_state = Rc::clone(&self.state);
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        div()
            .id("handles-layer")
            .debug_selector(|| "handles-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, &down_focus, &down_state, event, window, cx);
            })
            .on_mouse_move(move |event, window, cx| {
                on_mouse_move(&move_session, &move_state, event, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                on_mouse_up(&up_session, &up_state, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: the pointer is captured on it
                        // while a handle is dragged, and the cursor is set on it.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let mut state = prepaint_state.borrow_mut();
                        state.viewport = Viewport::new(bounds);
                        state.hitbox = Some(hitbox);
                        bounds
                    },
                    move |bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app, bounds);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// What the layer reads from the session, owned so the borrow ends before the
/// engine is asked to act.
struct Read {
    doc: Arc<Document>,
    selection: Vec<NodeId>,
    view: ViewState,
    tool: ToolId,
    editing: bool,
}

fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        selection: ds.selection.clone(),
        view: ds.view.clone(),
        tool: session.tool.tool,
        editing: ds.text_edit.is_some() || ds.vector_edit.is_some(),
    })
}

/// Send one pointer event to the engine. The only path a handle drag takes:
/// the engine's Move tool starts the resize on the press, previews it on the
/// moves, and commits it (one undo step) on the release.
fn forward(
    session: &Rc<RefCell<Session>>,
    view: &ViewState,
    viewport: Viewport,
    kind: PointerKind,
    at: GPoint<f32>,
    modifiers: &Modifiers,
) {
    let m = Mods::of(modifiers);
    let ev = pointer_event(
        view,
        viewport,
        kind,
        at,
        m.shift,
        m.alt,
        m.command(),
        m.ctrl,
        false,
        None,
    );
    if let Err(error) = session.borrow_mut().pointer(&ev) {
        eprintln!("spool_engine_pointer_failed error={error}");
    }
}

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    focus: &FocusHandle,
    state: &Rc<RefCell<HandleState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(r) = read(session) else { return };
    // Only the Move tool resizes from the handle box, and never while text or
    // a vector is being edited: the engine's own gesture would not start then.
    if r.editing || r.tool != ToolId::Move {
        return;
    }
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let (viewport, hitbox) = {
        let state = state.borrow();
        (state.viewport, state.hitbox.clone())
    };
    let p = screen_to_page(&r.view, viewport, at);
    let zoom = r.view.zoom.max(1e-9);
    let Some(model) = HandleModel::of(&r.doc, &r.selection, zoom) else {
        return;
    };
    let Some(h) = model.handle_at(p, zoom) else {
        return;
    };
    state.borrow_mut().drag = Some(h);
    let captured = hitbox;
    if let Some(hitbox) = captured {
        window.capture_pointer(hitbox.id);
    }
    focus.focus(window, cx);
    forward(
        session,
        &r.view,
        viewport,
        PointerKind::Down,
        at,
        &event.modifiers,
    );
    // The canvas must not see this press: it would start a move or a marquee
    // under the handle that was grabbed.
    cx.stop_propagation();
    window.refresh();
}

fn on_mouse_move(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<HandleState>>,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if state.borrow().drag.is_none() {
        return;
    }
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    forward(
        session,
        &r.view,
        viewport,
        PointerKind::Move,
        at,
        &event.modifiers,
    );
    // The canvas must not hover a layer under a handle that is being dragged.
    cx.stop_propagation();
    window.refresh();
}

fn on_mouse_up(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<HandleState>>,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if state.borrow_mut().drag.take().is_none() {
        return;
    }
    window.release_pointer();
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    forward(
        session,
        &r.view,
        viewport,
        PointerKind::Up,
        at,
        &event.modifiers,
    );
    cx.stop_propagation();
    window.refresh();
}

// --- the picture -----------------------------------------------------------

/// Draw the handle squares, and give the pointer the cursor of the handle it is
/// over (or of the one it is dragging).
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<HandleState>>,
    window: &mut Window,
    _app: &mut App,
    bounds: Bounds<Pixels>,
) {
    let Some(r) = read(session) else { return };
    let zoom = r.view.zoom;
    if !(zoom.is_finite() && zoom > 0.0) {
        return;
    }
    let (drag, viewport, hitbox) = {
        let state = state.borrow();
        (state.drag, state.viewport, state.hitbox.clone())
    };
    let model = HandleModel::of(&r.doc, &r.selection, zoom);
    let pointer = window.mouse_position();
    let at = point(f32::from(pointer.x), f32::from(pointer.y));
    let inside = bounds.contains(&pointer);
    let p = screen_to_page(&r.view, viewport, at);
    let grab = drag.or_else(|| {
        if inside {
            model.as_ref().and_then(|m| m.handle_at(p, zoom))
        } else {
            None
        }
    });
    if let (Some(h), Some(m)) = (grab, &model) {
        if let Some(shown) = m.cursor(h) {
            shown.show(window, hitbox.as_ref(), at);
        }
    }
    let Some(m) = model else { return };
    let accent = Hsla::from(rgb(theme::tokens_now().accent));
    let white = Hsla::from(rgb(0xffffff));
    for h in m.drawn() {
        let Some(q) = m.at(h) else { continue };
        let c = page_to_screen(&r.view, viewport, q.x, q.y);
        let lit = drag == Some(h) || grab == Some(h);
        let side = if lit { HOVER_PX } else { CORNER_PX };
        let handle = Bounds::new(
            point(px(c.x - side / 2.0), px(c.y - side / 2.0)),
            size(px(side), px(side)),
        );
        window.paint_quad(PaintQuad {
            bounds: handle,
            corner_radii: Corners::all(px(1.0)),
            background: if lit { accent } else { white }.into(),
            border_widths: Edges {
                top: px(LINE_PX),
                bottom: px(LINE_PX),
                left: px(LINE_PX),
                right: px(LINE_PX),
            },
            border_color: accent,
            border_style: Default::default(),
        });
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A document with one rectangle at `(40, 30)` sized `w × h`.
    fn rect_doc(w: f64, h: f64) -> (Document, NodeId) {
        let mut doc = Document::new("handles-test");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, NodeKind::Rectangle, "Rect", 40.0, 30.0, w, h)
            .expect("a rectangle can be created on a page");
        (doc, id)
    }

    #[test]
    fn a_box_shows_its_four_corners() {
        let (doc, id) = rect_doc(80.0, 60.0);
        let m = HandleModel::of(&doc, &[id], 1.0).expect("a big unlocked box shows handles");
        assert_eq!(m.kind(), BoxKind::Box);
        assert_eq!(
            m.drawn(),
            vec![
                Handle::Corner(0),
                Handle::Corner(1),
                Handle::Corner(2),
                Handle::Corner(3)
            ]
        );
        assert_eq!(
            m.corners(),
            &[
                Point::new(40.0, 30.0),
                Point::new(120.0, 30.0),
                Point::new(120.0, 90.0),
                Point::new(40.0, 90.0)
            ]
        );
    }

    #[test]
    fn a_selection_with_no_handles() {
        let (doc, id) = rect_doc(80.0, 60.0);
        assert_eq!(HandleModel::of(&doc, &[], 1.0), None, "nothing selected");
        assert_eq!(HandleModel::of(&doc, &[id], 0.0), None, "no zoom");
        assert_eq!(HandleModel::of(&doc, &[id], f64::NAN), None, "no zoom");
        // A 10x10 box at zoom 1 is shorter than its handles on screen.
        let (small, sid) = rect_doc(10.0, 10.0);
        assert_eq!(
            HandleModel::of(&small, &[sid], 1.0),
            None,
            "smaller than its handles"
        );
        assert!(
            HandleModel::of(&small, &[sid], 4.0).is_some(),
            "zoomed in, they show"
        );
        // A locked layer can be selected in the layers panel but not resized.
        let (mut locked, lid) = rect_doc(80.0, 60.0);
        locked.node_mut(lid).expect("the rectangle is there").locked = true;
        assert_eq!(
            HandleModel::of(&locked, &[lid], 1.0),
            None,
            "locked layers have none"
        );
    }

    #[test]
    fn a_line_shows_its_two_ends() {
        let mut doc = Document::new("handles-line");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, NodeKind::Line, "Line", 0.0, 0.0, 100.0, 0.0)
            .expect("a line can be created on a page");
        let m = HandleModel::of(&doc, &[id], 1.0).expect("a line shows handles");
        assert_eq!(m.kind(), BoxKind::Line);
        assert_eq!(m.drawn(), vec![Handle::Corner(0), Handle::Corner(1)]);
        // A zero-height line's bottom corners coincide with its top ones, so a
        // point can't tell them apart; what matters is that no bottom edge
        // answers below the line.
        assert_eq!(m.handle_at(Point::new(50.0, 5.0), 1.0), None);
    }

    #[test]
    fn hit_geometry_follows_the_engine() {
        let (doc, id) = rect_doc(80.0, 60.0);
        let m = HandleModel::of(&doc, &[id], 1.0).expect("handles");
        let [tl, tr, _, _] = *m.corners();
        assert_eq!(
            m.handle_at(tl, 1.0),
            Some(Handle::Corner(0)),
            "on the corner"
        );
        assert_eq!(
            m.handle_at(Point::new((tl.x + tr.x) / 2.0, tl.y), 1.0),
            Some(Handle::Edge(0)),
            "the top edge's middle"
        );
        assert_eq!(
            m.handle_at(Point::new(80.0, 60.0), 1.0),
            None,
            "the middle moves, it does not resize"
        );
        // Just outside the corner, in the rotation zone.
        assert_eq!(
            m.handle_at(Point::new(tl.x - 8.0, tl.y - 8.0), 1.0),
            Some(Handle::Rotate(0))
        );
        // Inside the corner the corner still wins.
        assert_eq!(
            m.handle_at(Point::new(tl.x + 2.0, tl.y + 2.0), 1.0),
            Some(Handle::Corner(0))
        );
    }

    #[test]
    fn a_width_only_box_keeps_only_its_side_handles() {
        let corners = [
            Point::new(0.0, 0.0),
            Point::new(100.0, 0.0),
            Point::new(100.0, 50.0),
            Point::new(0.0, 50.0),
        ];
        let m = HandleModel {
            corners,
            kind: BoxKind::WidthOnly,
        };
        assert_eq!(m.drawn(), vec![Handle::Edge(1), Handle::Edge(3)]);
        assert_eq!(
            m.handle_at(Point::new(100.0, 25.0), 1.0),
            Some(Handle::Edge(1)),
            "the right edge"
        );
        assert_eq!(
            m.handle_at(Point::new(0.0, 25.0), 1.0),
            Some(Handle::Edge(3)),
            "the left edge"
        );
        assert_eq!(
            m.handle_at(Point::new(0.0, 0.0), 1.0),
            None,
            "a corner is not a handle"
        );
        assert_eq!(
            m.handle_at(Point::new(50.0, 0.0), 1.0),
            None,
            "nor is the top edge"
        );
    }

    #[test]
    fn a_handle_knows_the_axis_it_drags() {
        let (doc, id) = rect_doc(80.0, 60.0);
        let m = HandleModel::of(&doc, &[id], 1.0).expect("handles");
        // A corner of an upright box is the diagonal: right and down.
        assert_eq!(m.handle_degrees(Handle::Corner(0)), Some(45.0));
        // The right edge resizes sideways.
        assert_eq!(
            m.handle_degrees(Handle::Edge(1))
                .map(|d| d.rem_euclid(180.0)),
            Some(0.0)
        );
        // A rotation zone points from the centre out to its corner: up and left.
        let d = m.handle_degrees(Handle::Rotate(0)).expect("an angle");
        assert!((d + 143.13).abs() < 0.01, "up and to the left: {d}");
        assert_eq!(
            m.cursor(Handle::Corner(0)),
            Some(cursors::Shown::System(
                gpui::CursorStyle::ResizeUpLeftDownRight
            ))
        );
    }

    #[test]
    fn an_edge_handle_sits_at_its_side_middle() {
        let (doc, id) = rect_doc(80.0, 60.0);
        let m = HandleModel::of(&doc, &[id], 1.0).expect("handles");
        assert_eq!(
            m.at(Handle::Edge(0)),
            Some(Point::new(80.0, 30.0)),
            "the top edge"
        );
        assert_eq!(
            m.at(Handle::Edge(1)),
            Some(Point::new(120.0, 60.0)),
            "the right edge"
        );
        assert_eq!(m.at(Handle::Corner(2)), Some(Point::new(120.0, 90.0)));
    }
}
