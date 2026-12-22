//! Board connect: the "+" handles beside the one selected sticky or shape.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/board_connect.rs`, which is
//! the specification. A "+" sits beside each side of the selected object.
//! Hovering one shows where the next one goes; clicking it makes the next of the
//! same kind there, joined by a connector, and starts typing in it
//! (`board.addConnected`). Dragging one carries the preview: let go on empty
//! board and a picker of the kinds opens there (the dragged-from one's own kind
//! first); let go on another sticky or shape and `board.connector` joins the two.
//! Under the kinds, a row of connector types (straight, elbow, curved): the one
//! chosen last this session, else the Connector tool's.
//!
//! # The model
//!
//! [`shows`] is the session's part of the gate, [`target`] the document's. The
//! geometry ([`handle_at`], [`side_middle`], [`pick_cell`], [`pick_size`],
//! [`pick_origin`]) is shared by the painter and the pointer, so a handle cannot
//! be drawn where it cannot be clicked.
//!
//! # What is not here
//!
//! The reference's picker takes the keyboard while it is open (arrows over the
//! kinds and the connector row, Enter to choose). Spool's canvas overlays have
//! no focus model yet, so the picker is click-only, as the board bar's menus and
//! the fit button are. The floating bottom toolbar is not excluded from the
//! handles' reach either, since no overlay knows its rectangle.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{BoardItem, BoardShape, Document, NodeId, Routing};
use figcraft_engine::board::{connected_place, is_board, sticky_or_shape_at, STICKY};
use figcraft_engine::{Session, ToolId, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, Bounds, Hsla, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point as GPoint, Styled,
    Window,
};
use serde_json::json;

use super::board_bar::BarPainter;
use super::{page_to_screen, screen_to_page, Viewport};
use crate::theme;

/// How far each "+" sits outside the object, from its edge to its centre
/// (screen points): clear of the selection's handles and of the size label
/// under it.
pub const REACH: f32 = 36.0;
/// A "+" handle's radius.
pub const RADIUS: f32 = 9.0;
/// The sides, in the order the reference draws and tests them.
pub const SIDES: [&str; 4] = ["above", "right", "below", "left"];

/// The picker's cells: their size, the room round them and between them, and
/// how many in a row.
pub const CELL: f32 = 28.0;
pub const PICK_PAD: f32 = 6.0;
pub const PICK_GAP: f32 = 2.0;
pub const PICK_COLUMNS: usize = 6;
/// The room between the kinds and the row of connector types under them.
pub const LINE_GAP: f32 = 9.0;

/// The connector types the picker's row offers, in order.
pub const ROUTINGS: [Routing; 3] = [Routing::Straight, Routing::Elbow, Routing::Curved];

/// The selected object the handles are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    /// Its id.
    pub id: NodeId,
    /// Its box on the page.
    pub bounds: figcraft_geom::Rect,
    /// The size the next one gets.
    pub next: (f64, f64),
}

/// Whether the handles may show at all: the Move tool is on and free, and the
/// file can be edited.
pub fn shows(session: &Session) -> bool {
    !session.tool.busy()
        && session.tool.tool == ToolId::Move
        && session.active_read_only().is_none()
}

/// The handles' object: one selected sticky or shape on a board, with no text
/// being edited.
pub fn target(doc: &Document, selection: &[NodeId], text_edit: bool) -> Option<Target> {
    if text_edit || !is_board(doc) {
        return None;
    }
    let [id] = selection else { return None };
    let id = *id;
    let n = doc.node(id)?;
    let next = match n.board {
        Some(BoardItem::Sticky { .. }) => (STICKY, STICKY),
        Some(BoardItem::Shape { .. }) => (n.width, n.height),
        _ => return None,
    };
    Some(Target {
        id,
        bounds: doc.world_bounds(id)?,
        next,
    })
}

/// The centre of the "+" for `side` of the object's screen box `r`.
pub fn handle_at(r: Bounds<Pixels>, side: &str) -> GPoint<f32> {
    let (left, top, right, bottom) = edges(r);
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    match side {
        "above" => point(cx, top - REACH),
        "right" => point(right + REACH, cy),
        "below" => point(cx, bottom + REACH),
        _ => point(left - REACH, cy),
    }
}

/// The middle of `side` of the object's screen box `r`, where its connector
/// leaves.
pub fn side_middle(r: Bounds<Pixels>, side: &str) -> GPoint<f32> {
    let (left, top, right, bottom) = edges(r);
    let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
    match side {
        "above" => point(cx, top),
        "right" => point(right, cy),
        "below" => point(cx, bottom),
        _ => point(left, cy),
    }
}

/// A "+" side as `board.connector` names it.
pub fn connector_side(side: &str) -> &'static str {
    match side {
        "above" => "top",
        "below" => "bottom",
        "left" => "left",
        _ => "right",
    }
}

/// What the picker offers after a sticky (`None`) or a shape: its own kind
/// first, then the shapes.
pub fn kinds(own: Option<BoardShape>) -> Vec<Option<BoardShape>> {
    std::iter::once(own)
        .chain(
            BoardShape::ALL
                .into_iter()
                .filter(|b| Some(*b) != own)
                .map(Some),
        )
        .collect()
}

/// Cell `i` of the picker whose box is `area`.
pub fn pick_cell(area: Bounds<Pixels>, i: usize) -> Bounds<Pixels> {
    let (col, row) = ((i % PICK_COLUMNS) as f32, (i / PICK_COLUMNS) as f32);
    Bounds::new(
        point(
            px(f32::from(area.origin.x) + PICK_PAD + col * (CELL + PICK_GAP)),
            px(f32::from(area.origin.y) + PICK_PAD + row * (CELL + PICK_GAP)),
        ),
        size(px(CELL), px(CELL)),
    )
}

/// Connector type `j`'s cell in the row along the bottom of the picker whose
/// box is `area`.
pub fn line_cell(area: Bounds<Pixels>, j: usize) -> Bounds<Pixels> {
    Bounds::new(
        point(
            px(f32::from(area.origin.x) + PICK_PAD + j as f32 * (CELL + PICK_GAP)),
            px(f32::from(area.origin.y) + f32::from(area.size.height) - PICK_PAD - CELL),
        ),
        size(px(CELL), px(CELL)),
    )
}

/// The picker's size for `count` kinds: the cells, the connector row under
/// them, and the padding.
pub fn pick_size(count: usize) -> (f32, f32) {
    let rows = count.div_ceil(PICK_COLUMNS) as f32;
    (
        PICK_COLUMNS as f32 * (CELL + PICK_GAP) - PICK_GAP + 2.0 * PICK_PAD,
        rows * (CELL + PICK_GAP) - PICK_GAP + LINE_GAP + CELL + 2.0 * PICK_PAD,
    )
}

/// Where the picker's box goes: right of the next one's box `ghost`, or left of
/// it when the canvas ends first, kept inside the canvas.
pub fn pick_origin(ghost: Bounds<Pixels>, size: (f32, f32), canvas: Bounds<Pixels>) -> GPoint<f32> {
    let (left, top) = (f32::from(canvas.origin.x), f32::from(canvas.origin.y));
    let (right, bottom) = (
        left + f32::from(canvas.size.width),
        top + f32::from(canvas.size.height),
    );
    let ghost_left = f32::from(ghost.origin.x);
    let ghost_right = ghost_left + f32::from(ghost.size.width);
    let ghost_top = f32::from(ghost.origin.y);
    let right_of = ghost_right + 8.0;
    let x = if right_of + size.0 <= right - 8.0 {
        right_of
    } else {
        ghost_left - 8.0 - size.0
    };
    let x = x.min(right - size.0 - 8.0).max(left + 8.0);
    let y = ghost_top.min(bottom - size.1 - 8.0).max(top + 8.0);
    point(x, y)
}

/// Where the next one goes for `side`, faintly: its box and the connector's
/// line to it, both in window coordinates.
pub fn preview_geom(
    view: &ViewState,
    viewport: Viewport,
    b: figcraft_geom::Rect,
    next: (f64, f64),
    side: &str,
) -> Option<(Bounds<Pixels>, GPoint<f32>, GPoint<f32>)> {
    let ((x, y), ..) = connected_place((b.x0, b.y0), (b.width(), b.height()), next, side)?;
    let ghost = screen_box(
        view,
        viewport,
        figcraft_geom::Rect::new(x, y, x + next.0, y + next.1),
    );
    let from = screen_box(view, viewport, b);
    let (a, z) = match side {
        "above" => (side_middle(from, "above"), side_middle(ghost, "below")),
        "right" => (side_middle(from, "right"), side_middle(ghost, "left")),
        "below" => (side_middle(from, "below"), side_middle(ghost, "above")),
        _ => (side_middle(from, "left"), side_middle(ghost, "right")),
    };
    Some((ghost, a, z))
}

/// The dragged preview's parts: the box it would land in (the object under the
/// pointer, or the next one centred on it), where the line starts and the side
/// of the box it arrives at.
pub fn drag_geom(
    view: &ViewState,
    viewport: Viewport,
    b: figcraft_geom::Rect,
    next: (f64, f64),
    side: &str,
    pointer: GPoint<f32>,
    over: Option<figcraft_geom::Rect>,
) -> (Bounds<Pixels>, GPoint<f32>, GPoint<f32>) {
    let from = screen_box(view, viewport, b);
    let to_box = match over {
        Some(ob) => screen_box(view, viewport, ob),
        None => {
            let scale = page_to_screen(view, viewport, next.0, next.1);
            let origin = page_to_screen(view, viewport, 0.0, 0.0);
            let w = scale.x - origin.x;
            let h = scale.y - origin.y;
            Bounds::new(
                point(px(pointer.x - w / 2.0), px(pointer.y - h / 2.0)),
                size(px(w), px(h)),
            )
        }
    };
    let d = point(
        centre(to_box).x - centre(from).x,
        centre(to_box).y - centre(from).y,
    );
    let z = if d.x.abs() >= d.y.abs() {
        if d.x >= 0.0 {
            side_middle(to_box, "left")
        } else {
            side_middle(to_box, "right")
        }
    } else if d.y >= 0.0 {
        side_middle(to_box, "above")
    } else {
        side_middle(to_box, "below")
    };
    (to_box, side_middle(from, side), z)
}

// --- geometry helpers ------------------------------------------------------

/// A rectangle's edges, as floats.
fn edges(r: Bounds<Pixels>) -> (f32, f32, f32, f32) {
    let (left, top) = (f32::from(r.origin.x), f32::from(r.origin.y));
    (
        left,
        top,
        left + f32::from(r.size.width),
        top + f32::from(r.size.height),
    )
}

/// A rectangle's centre.
fn centre(r: Bounds<Pixels>) -> GPoint<f32> {
    let (left, top, right, bottom) = edges(r);
    point((left + right) / 2.0, (top + bottom) / 2.0)
}

/// A page rectangle as a window box.
fn screen_box(view: &ViewState, viewport: Viewport, r: figcraft_geom::Rect) -> Bounds<Pixels> {
    let a = page_to_screen(view, viewport, r.x0, r.y0);
    let c = page_to_screen(view, viewport, r.x1, r.y1);
    Bounds::new(
        point(px(a.x.min(c.x)), px(a.y.min(c.y))),
        size(px((c.x - a.x).abs()), px((c.y - a.y).abs())),
    )
}

/// Whether `c`, with `reach` round it, is on the canvas.
fn on_canvas(canvas: Bounds<Pixels>, c: GPoint<f32>, reach: f32) -> bool {
    let (left, top, right, bottom) = edges(canvas);
    c.x >= left + reach && c.y >= top + reach && c.x <= right - reach && c.y <= bottom - reach
}

/// The round handle centred on `c`.
fn disc(c: GPoint<f32>) -> Bounds<Pixels> {
    Bounds::new(
        point(px(c.x - RADIUS), px(c.y - RADIUS)),
        size(px(RADIUS * 2.0), px(RADIUS * 2.0)),
    )
}

// --- colours ---------------------------------------------------------------

fn accent() -> Hsla {
    Hsla::from(rgb(theme::canvas_accent(theme::tokens_now().canvas)))
}

fn panel() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().panel))
}

fn border_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().border))
}

fn secondary() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().text_secondary))
}

fn menu_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().menu))
}

fn menu_hover() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().menu_hover))
}

fn menu_text() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().menu_text))
}

fn icon_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().icon))
}

fn focus_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().focus))
}

fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

fn faint(colour: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..colour }
}

// --- glyphs ----------------------------------------------------------------

/// A "+" handle centred on `c`, filled with the accent while `hot`.
fn paint_plus(p: &mut BarPainter, c: GPoint<f32>, hot: bool, accent: Hsla) {
    p.circle(c, RADIUS, if hot { accent } else { panel() });
    ring(p, c, RADIUS, if hot { accent } else { border_colour() });
    let ink = if hot { white() } else { secondary() };
    let arm = RADIUS * 0.45;
    p.line(point(c.x - arm, c.y), point(c.x + arm, c.y), 1.5, ink);
    p.line(point(c.x, c.y - arm), point(c.x, c.y + arm), 1.5, ink);
}

/// A one-point circle outline.
fn ring(p: &mut BarPainter, c: GPoint<f32>, radius: f32, colour: Hsla) {
    let steps = 24;
    let mut prev = point(c.x + radius, c.y);
    for i in 1..=steps {
        let a = i as f32 / steps as f32 * std::f32::consts::TAU;
        let next = point(c.x + radius * a.cos(), c.y + radius * a.sin());
        p.line(prev, next, 1.0, colour);
        prev = next;
    }
}

/// The sticky-note mark: a rounded outline with a folded corner.
fn sticky_art(p: &mut BarPainter, rect: Bounds<Pixels>, ink: Hsla) {
    let c = centre(rect);
    let half = 7.0;
    let b = Bounds::new(
        point(px(c.x - half), px(c.y - half)),
        size(px(half * 2.0), px(half * 2.0)),
    );
    p.stroke(b, 2.0, ink);
    p.line(
        point(c.x + half - 5.0, c.y - half),
        point(c.x + half, c.y - half + 5.0),
        1.2,
        ink,
    );
}

/// A dashed outline round `r`, `on` long then `off` long.
fn dashed_rect(p: &mut BarPainter, r: Bounds<Pixels>, colour: Hsla, width: f32) {
    let (left, top, right, bottom) = edges(r);
    let corners = [
        point(left, top),
        point(right, top),
        point(right, bottom),
        point(left, bottom),
        point(left, top),
    ];
    for pair in corners.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let len = ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        if len <= 0.0 {
            continue;
        }
        let dir = point((b.x - a.x) / len, (b.y - a.y) / len);
        let (on, off) = (6.0, 4.0);
        let mut at = 0.0;
        while at < len {
            let end = (at + on).min(len);
            p.line(
                point(a.x + dir.x * at, a.y + dir.y * at),
                point(a.x + dir.x * end, a.y + dir.y * end),
                width,
                colour,
            );
            at += on + off;
        }
    }
}

/// The next one's box, faintly: a tint and a dashed outline.
fn ghost_box(p: &mut BarPainter, ghost: Bounds<Pixels>, accent: Hsla) {
    p.fill(ghost, 8.0, faint(accent, 0.08));
    dashed_rect(p, ghost, faint(accent, 0.6), 1.5);
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// A drag from a "+": the object, the side it started from, and where the
/// button went down (so a click is told from a drag).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    pub from: NodeId,
    pub side: &'static str,
    pub start: GPoint<f32>,
}

/// A "+" let go on empty board: the picker of the next one's kind, open at `at`
/// (a point of the page).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub from: NodeId,
    pub side: &'static str,
    pub at: (f64, f64),
}

/// What the layer remembers between frames.
pub struct BoardConnectState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The "+" being dragged, if one is.
    pub drag: Option<Drag>,
    /// The open picker, if one is.
    pub pick: Option<Pick>,
    /// The connector type chosen last in the picker this session.
    pub routing: Option<Routing>,
}

impl Default for BoardConnectState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            drag: None,
            pick: None,
            routing: None,
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    doc: std::sync::Arc<Document>,
    selection: Vec<NodeId>,
    page: NodeId,
    text_edit: bool,
    view: ViewState,
    routing: Routing,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    if !shows(&session) {
        return None;
    }
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        selection: ds.selection.clone(),
        page: ds.page,
        text_edit: ds.text_edit.is_some(),
        view: ds.view.clone(),
        routing: session.tool.board.routing,
    })
}

/// The handles' object in the session, if any.
fn target_of(r: &Read) -> Option<Target> {
    target(&r.doc, &r.selection, r.text_edit)
}

/// The "+" handles: their pointer handling, their drags, and the picker.
pub struct BoardConnectLayer {
    session: Rc<RefCell<Session>>,
    state: Rc<RefCell<BoardConnectState>>,
}

impl BoardConnectLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, state: Rc<RefCell<BoardConnectState>>) -> Self {
        Self { session, state }
    }

    /// The layer's element: the handles and picker, and the pointer handlers.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_state = Rc::clone(&self.state);
        let move_state = Rc::clone(&self.state);
        let up_session = Rc::clone(&self.session);
        let up_state = Rc::clone(&self.state);
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        div()
            .id("board-connect-layer")
            .debug_selector(|| "board-connect-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, &down_state, event, window, cx);
            })
            .on_mouse_move(move |event, window, _cx| {
                on_mouse_move(&move_state, event, window);
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                on_mouse_up(&up_session, &up_state, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, _window, _app| {
                        prepaint_state.borrow_mut().viewport = Viewport::new(bounds);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: serde_json::Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

// --- the pointer -----------------------------------------------------------

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<BoardConnectState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    let Some(t) = target_of(&r) else {
        let mut s = state.borrow_mut();
        s.drag = None;
        s.pick = None;
        return;
    };
    let r_box = screen_box(&r.view, viewport, t.bounds);
    let canvas = viewport.bounds();
    let at = event.position;

    // A "+" under the press starts a drag; a click without movement is one too.
    for side in SIDES {
        let c = handle_at(r_box, side);
        if on_canvas(canvas, c, RADIUS) && disc(c).contains(&at) {
            let mut s = state.borrow_mut();
            s.drag = Some(Drag {
                from: t.id,
                side,
                start: point(f32::from(at.x), f32::from(at.y)),
            });
            drop(s);
            cx.stop_propagation();
            window.refresh();
            return;
        }
    }

    // The picker: a kind or a connector type, or a press elsewhere closes it.
    let pick = state.borrow().pick.clone();
    let Some(pick) = pick else { return };
    let routing = state.borrow().routing.unwrap_or(r.routing);
    let own = own_shape(&r.doc, pick.from);
    let panel = picker_panel(&r.view, viewport, &pick, own, t.next);
    for (i, kind) in kinds(own).iter().enumerate() {
        if pick_cell(panel, i).contains(&at) {
            choose(session, &pick, *kind, routing);
            state.borrow_mut().pick = None;
            cx.stop_propagation();
            window.refresh();
            return;
        }
    }
    for (j, routing) in ROUTINGS.iter().enumerate() {
        if line_cell(panel, j).contains(&at) {
            state.borrow_mut().routing = Some(*routing);
            cx.stop_propagation();
            window.refresh();
            return;
        }
    }
    if !panel.contains(&at) {
        state.borrow_mut().pick = None;
        window.refresh();
    }
}

fn on_mouse_move(
    state: &Rc<RefCell<BoardConnectState>>,
    event: &MouseMoveEvent,
    window: &mut Window,
) {
    // The button came up without the layer hearing of it (the pointer left the
    // window): the drag is over.
    if event.pressed_button.is_none() && state.borrow().drag.is_some() {
        state.borrow_mut().drag = None;
        window.refresh();
    }
}

fn on_mouse_up(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<BoardConnectState>>,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(drag) = state.borrow_mut().drag.take() else {
        return;
    };
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    let pointer = point(f32::from(event.position.x), f32::from(event.position.y));
    let moved = (pointer.x - drag.start.x).hypot(pointer.y - drag.start.y) > 4.0;
    if !moved {
        // A click: the next one beside it, of its own kind, and typing starts.
        run(
            session,
            "board.addConnected",
            json!({ "id": drag.from, "side": drag.side, "edit": true }),
        );
        cx.stop_propagation();
        window.refresh();
        return;
    }
    let canvas = viewport.bounds();
    if !canvas.contains(&event.position) {
        window.refresh();
        return;
    }
    let over = object_under(&r, viewport, pointer, drag.from);
    match over {
        Some(to) => run(
            session,
            "board.connector",
            json!({ "from": drag.from, "to": to, "fromSide": connector_side(drag.side) }),
        ),
        None => {
            let q = screen_to_page(&r.view, viewport, pointer);
            state.borrow_mut().pick = Some(Pick {
                from: drag.from,
                side: drag.side,
                at: (q.x, q.y),
            });
        }
    }
    cx.stop_propagation();
    window.refresh();
}

/// The sticky or shape under the window point `at`, other than `except`.
fn object_under(r: &Read, viewport: Viewport, at: GPoint<f32>, except: NodeId) -> Option<NodeId> {
    if !viewport.bounds().contains(&gpui::point(px(at.x), px(at.y))) {
        return None;
    }
    let p = screen_to_page(&r.view, viewport, at);
    sticky_or_shape_at(&r.doc, r.page, p, Some(except))
}

/// The shape a picker's source is, for its first kind (`None` for a sticky).
fn own_shape(doc: &Document, id: NodeId) -> Option<BoardShape> {
    match doc.node(id).and_then(|n| n.board.as_ref()) {
        Some(BoardItem::Shape { shape, .. }) => Some(*shape),
        _ => None,
    }
}

/// The picker's box on the canvas.
fn picker_panel(
    view: &ViewState,
    viewport: Viewport,
    pick: &Pick,
    own: Option<BoardShape>,
    next: (f64, f64),
) -> Bounds<Pixels> {
    let centre = page_to_screen(view, viewport, pick.at.0, pick.at.1);
    let ghost = ghost_at(view, viewport, centre, next);
    let panel_size = pick_size(kinds(own).len());
    let at = pick_origin(ghost, panel_size, viewport.bounds());
    Bounds::new(
        point(px(at.x), px(at.y)),
        size(px(panel_size.0), px(panel_size.1)),
    )
}

/// The next one's box centred on `centre`.
fn ghost_at(
    view: &ViewState,
    viewport: Viewport,
    centre: GPoint<f32>,
    next: (f64, f64),
) -> Bounds<Pixels> {
    let scale = page_to_screen(view, viewport, next.0, next.1);
    let origin = page_to_screen(view, viewport, 0.0, 0.0);
    let w = scale.x - origin.x;
    let h = scale.y - origin.y;
    Bounds::new(
        point(px(centre.x - w / 2.0), px(centre.y - h / 2.0)),
        size(px(w), px(h)),
    )
}

/// Make the picked kind at the picked point and start typing in it.
fn choose(session: &Rc<RefCell<Session>>, pick: &Pick, kind: Option<BoardShape>, routing: Routing) {
    let shape = kind.map_or("sticky", |b| b.id());
    run(
        session,
        "board.addConnected",
        json!({
            "id": pick.from,
            "side": pick.side,
            "at": [pick.at.0, pick.at.1],
            "shape": shape,
            "style": routing.id(),
            "edit": true,
        }),
    );
}

// --- the picture -----------------------------------------------------------

fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<BoardConnectState>>,
    window: &mut Window,
    app: &mut gpui::App,
) {
    let Some(r) = read(session) else { return };
    let (viewport, drag, pick, routing) = {
        let s = state.borrow();
        (s.viewport, s.drag, s.pick.clone(), s.routing)
    };
    let Some(t) = target_of(&r) else { return };
    let r_box = screen_box(&r.view, viewport, t.bounds);
    // Too small on screen to tell the handles from the object.
    if f32::from(r_box.size.width) < 2.0 * RADIUS || f32::from(r_box.size.height) < 2.0 * RADIUS {
        return;
    }
    let hover = window.mouse_position();
    let hover = point(f32::from(hover.x), f32::from(hover.y));
    let canvas = viewport.bounds();
    let accent = accent();
    let mut p = BarPainter::new(window, app);
    for side in SIDES {
        let c = handle_at(r_box, side);
        if !on_canvas(canvas, c, RADIUS) {
            continue;
        }
        let hot = disc(c).contains(&gpui::point(px(hover.x), px(hover.y)))
            || drag.is_some_and(|d| d.side == side);
        paint_plus(&mut p, c, hot, accent);
        // Where a click puts the next one; a drag shows its own preview.
        if hot && drag.is_none() {
            if let Some((ghost, a, z)) = preview_geom(&r.view, viewport, t.bounds, t.next, side) {
                ghost_box(&mut p, ghost, accent);
                p.line(a, z, 1.5, faint(accent, 0.6));
            }
        }
    }
    if let Some(pick) = &pick {
        paint_picker(
            &mut p,
            &r,
            viewport,
            pick,
            routing.unwrap_or(r.routing),
            t.next,
            hover,
            accent,
        );
    }
    if let Some(drag) = drag {
        if drag.from == t.id && canvas.contains(&gpui::point(px(hover.x), px(hover.y))) {
            let over =
                object_under(&r, viewport, hover, drag.from).and_then(|o| r.doc.world_bounds(o));
            let (to_box, a, z) =
                drag_geom(&r.view, viewport, t.bounds, t.next, drag.side, hover, over);
            match over {
                Some(_) => p.stroke(to_box, 4.0, accent),
                None => ghost_box(&mut p, to_box, accent),
            }
            p.line(a, z, 1.5, faint(accent, 0.6));
        }
    }
}

/// The picker: the next one's box at the drop point, a cell for each kind, and
/// the connector types under them.
#[expect(
    clippy::too_many_arguments,
    reason = "the picker paints independent pieces of one widget"
)]
fn paint_picker(
    p: &mut BarPainter,
    r: &Read,
    viewport: Viewport,
    pick: &Pick,
    routing: Routing,
    next: (f64, f64),
    hover: GPoint<f32>,
    accent: Hsla,
) {
    let own = own_shape(&r.doc, pick.from);
    let centre = page_to_screen(&r.view, viewport, pick.at.0, pick.at.1);
    let ghost = ghost_at(&r.view, viewport, centre, next);
    ghost_box(p, ghost, accent);
    let kinds = kinds(own);
    let panel_size = pick_size(kinds.len());
    let at = pick_origin(ghost, panel_size, viewport.bounds());
    let panel = Bounds::new(
        point(px(at.x), px(at.y)),
        size(px(panel_size.0), px(panel_size.1)),
    );
    let hover_px = gpui::point(px(hover.x), px(hover.y));
    p.fill(panel, 8.0, menu_colour());
    p.stroke(panel, 8.0, border_colour());
    for (i, kind) in kinds.iter().enumerate() {
        let cell = pick_cell(panel, i);
        let lit = cell.contains(&hover_px);
        if lit {
            p.fill(cell, 5.0, menu_hover());
        }
        let ink = if lit { menu_text() } else { icon_colour() };
        let art = Bounds::new(
            point(
                px(f32::from(cell.origin.x) + 6.0),
                px(f32::from(cell.origin.y) + 6.0),
            ),
            size(px(CELL - 12.0), px(CELL - 12.0)),
        );
        match kind {
            Some(shape) => p.shape_art(art, *shape, ink),
            None => sticky_art(p, art, ink),
        }
    }
    let divider = f32::from(line_cell(panel, 0).origin.y) - LINE_GAP / 2.0;
    p.line(
        point(f32::from(panel.origin.x) + PICK_PAD, divider),
        point(
            f32::from(panel.origin.x) + f32::from(panel.size.width) - PICK_PAD,
            divider,
        ),
        1.0,
        border_colour(),
    );
    for (j, rt) in ROUTINGS.iter().enumerate() {
        let cell = line_cell(panel, j);
        let lit = cell.contains(&hover_px) || *rt == routing;
        if cell.contains(&hover_px) {
            p.fill(cell, 5.0, menu_hover());
        }
        p.routing_art(cell, *rt, if lit { menu_text() } else { icon_colour() });
        if *rt == routing {
            p.stroke(cell, 5.0, focus_colour());
        }
    }
}

#[cfg(test)]
mod tests {
    use figcraft_doc::{BoardShape, FileKind, NodeKind};

    use super::*;

    fn viewport() -> Viewport {
        Viewport {
            origin: point(0.0, 0.0),
            size: (800.0, 600.0),
        }
    }

    /// The default view with page (0,0) at the viewport's top-left.
    fn view() -> ViewState {
        let mut view = ViewState::default();
        view.cx = view.vw / 2.0;
        view.cy = view.vh / 2.0;
        view
    }

    /// A board with one sticky at (0,0), 200 x 200, selected.
    fn board() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        doc.kind = FileKind::Board;
        let page = doc.add_page("Page 1");
        let sticky = doc
            .create(page, NodeKind::Frame, "Sticky", 0.0, 0.0, STICKY, STICKY)
            .expect("a sticky");
        if let Some(n) = doc.node_mut(sticky) {
            n.board = Some(BoardItem::Sticky {
                author: String::new(),
            });
        }
        (doc, sticky)
    }

    #[test]
    fn the_handles_need_one_selected_sticky_or_shape() {
        let (doc, sticky) = board();
        assert_eq!(target(&doc, &[sticky], false).map(|t| t.id), Some(sticky));
        assert!(target(&doc, &[], false).is_none());
        assert!(target(&doc, &[sticky, sticky], false).is_none());
        assert!(target(&doc, &[sticky], true).is_none());
    }

    #[test]
    fn the_handles_need_a_board() {
        let (mut doc, sticky) = board();
        doc.kind = FileKind::Design;
        assert!(target(&doc, &[sticky], false).is_none());
    }

    #[test]
    fn the_handles_need_the_move_tool() {
        let mut session = Session::new();
        assert!(shows(&session), "a fresh session is the Move tool");
        session.tool.tool = ToolId::Marker;
        assert!(!shows(&session));
    }

    #[test]
    fn each_handle_sits_reach_outside_its_side() {
        let r = Bounds::new(point(px(100.0), px(100.0)), size(px(80.0), px(60.0)));
        assert_eq!(handle_at(r, "above"), point(140.0, 64.0));
        assert_eq!(handle_at(r, "right"), point(216.0, 130.0));
        assert_eq!(handle_at(r, "below"), point(140.0, 196.0));
        assert_eq!(handle_at(r, "left"), point(64.0, 130.0));
        assert_eq!(side_middle(r, "above"), point(140.0, 100.0));
        assert_eq!(side_middle(r, "right"), point(180.0, 130.0));
        assert_eq!(side_middle(r, "below"), point(140.0, 160.0));
        assert_eq!(side_middle(r, "left"), point(100.0, 130.0));
    }

    #[test]
    fn a_side_is_named_for_the_connector_command() {
        assert_eq!(connector_side("above"), "top");
        assert_eq!(connector_side("below"), "bottom");
        assert_eq!(connector_side("left"), "left");
        assert_eq!(connector_side("right"), "right");
    }

    #[test]
    fn the_picker_offers_the_own_kind_first_then_every_shape() {
        let all = kinds(None);
        assert_eq!(all.len(), 1 + BoardShape::ALL.len());
        assert_eq!(all[0], None);
        let own = kinds(Some(BoardShape::Ellipse));
        assert_eq!(own[0], Some(BoardShape::Ellipse));
        // A shape's own kind takes the sticky's place, so there is one less.
        assert_eq!(own.len(), BoardShape::ALL.len());
        assert_eq!(all.len(), BoardShape::ALL.len() + 1);
        assert_eq!(
            own.iter()
                .filter(|k| **k == Some(BoardShape::Ellipse))
                .count(),
            1
        );
    }

    #[test]
    fn the_picker_cells_tile_a_row_of_columns() {
        let area = Bounds::new(point(px(10.0), px(10.0)), size(px(200.0), px(100.0)));
        assert_eq!(
            pick_cell(area, 0),
            Bounds::new(
                point(px(10.0 + PICK_PAD), px(10.0 + PICK_PAD)),
                size(px(CELL), px(CELL))
            )
        );
        let second = pick_cell(area, 1);
        assert_eq!(
            f32::from(second.origin.x),
            10.0 + PICK_PAD + CELL + PICK_GAP
        );
        let wrapped = pick_cell(area, PICK_COLUMNS);
        assert_eq!(f32::from(wrapped.origin.x), 10.0 + PICK_PAD);
        assert_eq!(
            f32::from(wrapped.origin.y),
            10.0 + PICK_PAD + CELL + PICK_GAP
        );
        let line = line_cell(area, 2);
        assert_eq!(
            f32::from(line.origin.x),
            10.0 + PICK_PAD + 2.0 * (CELL + PICK_GAP)
        );
        assert_eq!(f32::from(line.origin.y), 110.0 - PICK_PAD - CELL);
    }

    #[test]
    fn the_picker_is_as_big_as_its_rows_and_the_connector_row() {
        let (w, h) = pick_size(PICK_COLUMNS);
        assert_eq!(
            w,
            PICK_COLUMNS as f32 * (CELL + PICK_GAP) - PICK_GAP + 2.0 * PICK_PAD
        );
        assert_eq!(
            h,
            (CELL + PICK_GAP) - PICK_GAP + LINE_GAP + CELL + 2.0 * PICK_PAD
        );
        let (_, two_rows) = pick_size(PICK_COLUMNS + 1);
        assert_eq!(two_rows, h + CELL + PICK_GAP);
    }

    #[test]
    fn the_picker_stays_on_the_canvas_beside_the_next_one() {
        let canvas = Bounds::new(point(px(0.0), px(0.0)), size(px(400.0), px(300.0)));
        let ghost = Bounds::new(point(px(100.0), px(100.0)), size(px(50.0), px(50.0)));
        let panel = (100.0, 80.0);
        assert_eq!(pick_origin(ghost, panel, canvas), point(158.0, 100.0));
        // No room on the right: it flips to the left.
        let near_right = Bounds::new(point(px(350.0), px(100.0)), size(px(40.0), px(50.0)));
        assert_eq!(pick_origin(near_right, panel, canvas), point(242.0, 100.0));
        // And it is kept inside at either edge.
        let off = Bounds::new(point(px(-50.0), px(-50.0)), size(px(20.0), px(20.0)));
        assert_eq!(pick_origin(off, panel, canvas), point(8.0, 8.0));
    }

    #[test]
    fn the_preview_reaches_from_the_side_to_the_next_one() {
        let (doc, sticky) = board();
        let b = doc.world_bounds(sticky).expect("a box");
        let (ghost, a, z) =
            preview_geom(&view(), viewport(), b, (STICKY, STICKY), "below").expect("a preview");
        // Below: the next one's top is the sticky's bottom, the line runs down.
        assert!(a.y <= z.y);
        assert_eq!(a.x, z.x);
        assert!(f32::from(ghost.origin.y) >= 200.0);
    }

    #[test]
    fn the_dragged_preview_faces_the_object_it_is_over() {
        let (doc, sticky) = board();
        let b = doc.world_bounds(sticky).expect("a box");
        let other = figcraft_geom::Rect::new(400.0, 0.0, 500.0, 100.0);
        let (to_box, _a, z) = drag_geom(
            &view(),
            viewport(),
            b,
            (STICKY, STICKY),
            "right",
            point(450.0, 50.0),
            Some(other),
        );
        // The other is to the right, so the line arrives on its left side.
        assert_eq!(f32::from(to_box.origin.x), 400.0);
        assert_eq!(z.x, 400.0);
        // With nothing under it, the ghost is centred on the pointer.
        let (ghost, _, _) = drag_geom(
            &view(),
            viewport(),
            b,
            (STICKY, STICKY),
            "right",
            point(450.0, 50.0),
            None,
        );
        assert_eq!(
            f32::from(ghost.origin.x) + f32::from(ghost.size.width) / 2.0,
            450.0
        );
        assert_eq!(
            f32::from(ghost.origin.y) + f32::from(ghost.size.height) / 2.0,
            50.0
        );
    }
}
