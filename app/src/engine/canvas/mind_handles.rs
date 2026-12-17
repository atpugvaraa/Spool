//! Mind handles: the round "+" handles beside a selected mind map node, and the fold toggle
//! beside a node with branches under it.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/mind_handles.rs` (the engine's
//! `boards/board/mindmap.rs` and `mindmap/fold.rs` supply the model). A "+" sits on each side
//! the selected node's children grow on: right of it in a map growing right, left in one
//! growing left, below it in an org chart, and both sides for a first node. A node with a
//! parent also gets a sibling handle where its next sibling goes: below it in a sideways map,
//! right of it in an org chart. Clicking one runs `board.mindMapAdd` and starts typing in the
//! new node.
//!
//! A node with branches under it shows a fold toggle at the edge its branches leave from: a
//! click runs `board.mindMapFold`, folding them away; folded, the toggle shows how many nodes
//! it hides, whether the node is selected or not.
//!
//! This file is the model and the hit geometry ([`MindHandles`], [`FoldToggle`], [`Handle`]).
//! The drawing layer is [`MindHandlesLayer`], mounted over the canvas like the selection
//! handles layer.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{BoardItem, Document, NodeId};
use figcraft_engine::board::{
    edit_text, is_board, mind_child_sides, mind_fold, mind_folded_nodes, mind_sibling,
    owner_of_text, MindFold,
};
use figcraft_engine::{Session, ToolId, ViewState};
use figcraft_geom::Rect;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseUpEvent, PaintQuad, ParentElement, Pixels, Point, SharedString, Styled, TextAlign,
    TextRun, Window,
};
use serde_json::json;

use crate::theme;

use super::{cursors, page_to_screen, Viewport};

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The radius of a "+" handle, in logical pixels.
pub const RADIUS: f32 = 9.0;

/// How far a handle's centre stands off the node's edge, in logical pixels.
pub const REACH: f32 = 36.0;

/// The fold toggle's radius, in logical pixels.
pub const FOLD_RADIUS: f32 = 8.0;

/// How far the fold toggle's centre stands off the node's edge: its radius and a small gap.
pub const FOLD_OFF: f32 = FOLD_RADIUS + 3.0;

/// The side of the node a handle sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Right of the node.
    Right,
    /// Left of the node.
    Left,
    /// Below the node.
    Below,
}

impl Side {
    /// The side a child's way (`right`, `left` or `down`) grows on.
    fn of(way: &str) -> Self {
        match way {
            "left" => Self::Left,
            "down" => Self::Below,
            _ => Self::Right,
        }
    }

    /// Where a handle on this side has its centre, on a node whose box on screen is `b`.
    pub fn centre(self, b: Bounds<Pixels>) -> Point<Pixels> {
        let c = b.center();
        let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        match self {
            Self::Right => point(px(x0 + w + REACH), c.y),
            Self::Left => point(px(x0 - REACH), c.y),
            Self::Below => point(c.x, px(y0 + h + REACH)),
        }
    }
}

/// What clicking a handle adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Adds {
    /// A child, on the way it grows: `right`, `left` or `down`.
    Child(&'static str),
    /// A sibling, right after the node.
    Sibling,
}

impl Adds {
    /// Its key among the handles: a child's way, or `sibling`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Child(way) => way,
            Self::Sibling => "sibling",
        }
    }

    /// The `board.mindMapAdd` parameters for adding to `node` and starting to type in it.
    fn params(self, node: NodeId) -> serde_json::Value {
        match self {
            Self::Sibling => json!({"id": node, "relation": "sibling", "edit": true}),
            Self::Child(side) => json!({"id": node, "side": side, "edit": true}),
        }
    }
}

/// A "+" handle: what it adds, and the side of the node it sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    /// What a click adds.
    pub adds: Adds,
    /// Where it sits.
    pub side: Side,
}

impl Handle {
    /// Its centre, on a node whose box on screen is `b`.
    pub fn centre(self, b: Bounds<Pixels>) -> Point<Pixels> {
        self.side.centre(b)
    }

    /// The square it answers the pointer in: `2 * RADIUS` a side, centred on [`Self::centre`].
    pub fn rect(self, b: Bounds<Pixels>) -> Bounds<Pixels> {
        let c = self.centre(b);
        Bounds::new(
            point(px(f32::from(c.x) - RADIUS), px(f32::from(c.y) - RADIUS)),
            size(px(2.0 * RADIUS), px(2.0 * RADIUS)),
        )
    }

    /// Whether `at` is on the handle, on a node whose box on screen is `b`.
    pub fn hit(self, b: Bounds<Pixels>, at: Point<Pixels>) -> bool {
        self.rect(b).contains(&at)
    }
}

/// The handles a selected mind map node shows.
#[derive(Clone, Debug, PartialEq)]
pub struct MindHandles {
    /// The node the handles are for: the owner of the edited text.
    node: NodeId,
    /// The node's box, in page coordinates.
    box_world: Rect,
    /// The "+" handles, in drawing order.
    handles: Vec<Handle>,
}

impl MindHandles {
    /// The handles the one selected node shows, or `None` when they are hidden.
    ///
    /// Hidden when:
    ///
    /// - the board cannot be edited, or a drag is in progress;
    /// - the Move tool is not the one in hand;
    /// - the document is not a board, or the selection is not exactly one layer, or text is
    ///   being edited;
    /// - the layer (or the node whose text it is) is not a visible mind map node;
    /// - the node has no place or no sides ([`mind_child_sides`]).
    pub fn of(session: &Session) -> Option<Self> {
        let editable = session.active_read_only().is_none();
        if session.tool.busy()
            || !editable
            || session.tool.tool != ToolId::Move
            || !session.doc().ok().is_some_and(is_board)
        {
            return None;
        }
        let ds = session.ds().ok()?;
        let [id] = ds.selection.as_slice() else {
            return None;
        };
        if ds.text_edit.is_some() {
            return None;
        }
        let node = owner_of_text(&ds.doc, *id).unwrap_or(*id);
        let n = ds.doc.node(node)?;
        if !matches!(n.board, Some(BoardItem::MindNode { .. })) || !n.visible {
            return None;
        }
        let ways = mind_child_sides(&ds.doc, node)?;
        let down = ways.len() == 1 && ways[0] == "down";
        let mut handles: Vec<Handle> = ways
            .into_iter()
            .map(|way| Handle {
                adds: Adds::Child(way),
                side: Side::of(way),
            })
            .collect();
        // Only a node with a parent has siblings (the first node has none).
        if mind_sibling(&ds.doc, node, 0).is_some() {
            handles.push(Handle {
                adds: Adds::Sibling,
                side: if down { Side::Right } else { Side::Below },
            });
        }
        Some(Self {
            node,
            box_world: ds.doc.world_bounds(node)?,
            handles,
        })
    }

    /// The node the handles are for.
    pub fn node(&self) -> NodeId {
        self.node
    }

    /// The node's box, in page coordinates.
    pub fn box_world(&self) -> Rect {
        self.box_world
    }

    /// The "+" handles, in drawing order.
    pub fn handles(&self) -> &[Handle] {
        &self.handles
    }
}

/// A node's fold toggle, as the layer draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FoldToggle {
    /// The node it folds.
    pub node: NodeId,
    /// Its fold: whether it is folded, how many nodes it hides, and the side they leave from.
    pub fold: MindFold,
}

impl FoldToggle {
    /// The toggles to draw: the one selected node's when it has nodes under it, and every
    /// folded node of the page in sight (its count shows whether it is selected or not).
    ///
    /// Empty when the board cannot be edited, a drag is in progress, the Move tool is not the
    /// one in hand, or the document is not a board.
    pub fn targets(session: &Session) -> Vec<Self> {
        let editable = session.active_read_only().is_none();
        if session.tool.busy()
            || !editable
            || session.tool.tool != ToolId::Move
            || !session.doc().ok().is_some_and(is_board)
        {
            return Vec::new();
        }
        let (Ok(ds), Ok(page)) = (session.ds(), session.page()) else {
            return Vec::new();
        };
        let mut nodes = mind_folded_nodes(&ds.doc, page);
        if let [id] = ds.selection.as_slice() {
            if ds.text_edit.is_none() {
                let node = owner_of_text(&ds.doc, *id).unwrap_or(*id);
                // A node selected in the outline while folded away shows no toggle where it
                // is not.
                if !nodes.contains(&node) && ds.doc.node(node).is_some_and(|n| n.visible) {
                    nodes.push(node);
                }
            }
        }
        nodes
            .into_iter()
            .filter_map(|n| mind_fold(&ds.doc, n).map(|fold| Self { node: n, fold }))
            .collect()
    }

    /// The pill's size for count text `text_width` wide: as wide as the number needs, and
    /// never narrower than the disc it is when open.
    pub fn size(&self, text_width: f32) -> gpui::Size<Pixels> {
        let w = if self.fold.folded {
            (text_width + 8.0).max(2.0 * FOLD_RADIUS)
        } else {
            2.0 * FOLD_RADIUS
        };
        size(px(w), px(2.0 * FOLD_RADIUS))
    }

    /// Its centre beside a node whose box on screen is `b`.
    pub fn centre(&self, b: Bounds<Pixels>, text_width: f32) -> Point<Pixels> {
        let half = f32::from(self.size(text_width).width) * 0.5;
        let c = b.center();
        let (x0, y0) = (f32::from(b.origin.x), f32::from(b.origin.y));
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        match self.fold.side {
            "left" => point(px(x0 - FOLD_OFF - (half - FOLD_RADIUS)), c.y),
            "down" => point(c.x, px(y0 + h + FOLD_OFF)),
            _ => point(px(x0 + w + FOLD_OFF + (half - FOLD_RADIUS)), c.y),
        }
    }

    /// The area it answers the pointer in, beside a node whose box on screen is `b`.
    pub fn rect(&self, b: Bounds<Pixels>, text_width: f32) -> Bounds<Pixels> {
        let s = self.size(text_width);
        let c = self.centre(b, text_width);
        Bounds::new(
            point(
                px(f32::from(c.x) - f32::from(s.width) * 0.5),
                px(f32::from(c.y) - f32::from(s.height) * 0.5),
            ),
            s,
        )
    }
}

/// Add a child or sibling to `node` and start typing in it: what a click on a "+" does.
/// Returns whether the command ran.
pub fn add(session: &mut Session, node: NodeId, adds: Adds) -> bool {
    if session
        .execute("board.mindMapAdd", &adds.params(node))
        .is_err()
    {
        return false;
    }
    // The command asks the UI to start typing; there is no UI beyond this layer, so the
    // request is drained here.
    drain_edit_text(session);
    true
}

/// Fold or unfold `node`'s branches: what a click on its fold toggle does. Returns whether
/// the command ran.
pub fn set_folded(session: &mut Session, node: NodeId, folded: bool) -> bool {
    session
        .execute("board.mindMapFold", &json!({"id": node, "folded": folded}))
        .is_ok()
}

/// Start typing in each board object a `board.editText` request names, and put every other
/// request back for the rest of the app.
fn drain_edit_text(session: &mut Session) {
    let requests = std::mem::take(&mut session.ui_requests);
    for request in requests {
        if request.kind != "board.editText" {
            session.ui_requests.push(request);
            continue;
        }
        let id = request
            .data
            .get("id")
            .and_then(|v| serde_json::from_value::<NodeId>(v.clone()).ok());
        if let Some(id) = id {
            if let Err(error) = edit_text(session, id) {
                eprintln!("spool_mind_edit_text_failed error={error}");
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// The width of a handle's ring, in logical pixels.
const LINE_PX: f32 = 1.0;

/// The thickness of the glyphs inside a handle, in logical pixels.
const GLYPH_PX: f32 = 1.5;

/// How far a glyph's arm reaches from its centre, in logical pixels.
const ARM_PX: f32 = 4.5;

/// The size of the count text in a folded toggle, in points.
const COUNT_PT: f32 = 9.0;

/// What a press on the layer grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    /// A "+": the node it adds to, and what it adds.
    Add { node: NodeId, adds: Adds },
    /// A fold toggle: the node it folds, and whether it is folded now.
    Fold { node: NodeId, folded: bool },
}

/// What the layer remembers between frames.
pub(super) struct LayerState {
    /// Where the canvas is: the layer's own bounds, set in prepaint.
    viewport: Viewport,
    /// The control held down, until the release.
    press: Option<Pressed>,
}

impl Default for LayerState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            press: None,
        }
    }
}

/// The mind handles layer: the "+" handles, the sibling handle and the fold toggles drawn over
/// the canvas, and the click that runs their command.
///
/// A plain element like the selection handles layer, mounted over the canvas. It keeps no state
/// of its own between frames beyond what the window keeps for it ([`LayerState`]): the canvas
/// owns no slot for it, so the viewport and the pressed control live in the window's state.
pub struct MindHandlesLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The canvas's keyboard focus: a press on a handle gives the canvas the keyboard, so the
    /// text edit a "+" starts can take typing.
    focus: FocusHandle,
    /// What the layer remembers between frames: the canvas owns it.
    state: Rc<RefCell<LayerState>>,
}

impl MindHandlesLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, focus: FocusHandle) -> Self {
        Self::with_state(session, focus, Rc::new(RefCell::new(LayerState::default())))
    }

    /// A layer over the canvas with a state the canvas already owns.
    pub fn with_state(
        session: Rc<RefCell<Session>>,
        focus: FocusHandle,
        state: Rc<RefCell<LayerState>>,
    ) -> Self {
        Self {
            session,
            focus,
            state,
        }
    }

    /// The layer's element: the handles and toggles, and the pointer handlers.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_focus = self.focus.clone();
        let down_state = Rc::clone(&self.state);
        let up_session = Rc::clone(&self.session);
        let up_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("mind-handles-layer")
            .debug_selector(|| "mind-handles-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, &down_focus, &down_state, event, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                on_mouse_up(&up_session, &up_state, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: the pointer cursor is set on it.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let viewport = Viewport::new(bounds);
                        let state = self.state.borrow_mut();
                        (viewport, hitbox, state.press)
                    },
                    move |bounds, (viewport, hitbox, press), window, app| {
                        paint(&paint_session, window, app, bounds, viewport, hitbox, press);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// What the layer reads from the session, owned so the borrow ends before a click acts.
struct Read {
    doc: Arc<Document>,
    view: ViewState,
    handles: Option<MindHandles>,
    toggles: Vec<FoldToggle>,
}

fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        view: ds.view.clone(),
        handles: MindHandles::of(&session),
        toggles: FoldToggle::targets(&session),
    })
}

/// `r`'s box, in page coordinates, as a box on screen.
fn screen_box(r: Rect, view: &ViewState, viewport: Viewport) -> Bounds<Pixels> {
    let tl = page_to_screen(view, viewport, r.x0, r.y0);
    let br = page_to_screen(view, viewport, r.x1, r.y1);
    Bounds::new(
        point(px(tl.x), px(tl.y)),
        size(px(br.x - tl.x), px(br.y - tl.y)),
    )
}

/// The control under `at` on screen, if any: the "+" handles first, then the fold toggles.
fn hit_test(
    read: &Read,
    viewport: Viewport,
    at: Point<Pixels>,
    window: &mut Window,
) -> Option<Pressed> {
    if let Some(handles) = &read.handles {
        let b = screen_box(handles.box_world(), &read.view, viewport);
        for handle in handles.handles() {
            if handle.hit(b, at) {
                return Some(Pressed::Add {
                    node: handles.node(),
                    adds: handle.adds,
                });
            }
        }
    }
    for toggle in &read.toggles {
        let Some(world) = read.doc.world_bounds(toggle.node) else {
            continue;
        };
        let b = screen_box(world, &read.view, viewport);
        let width = count_width(window, toggle.fold);
        if toggle.rect(b, width).contains(&at) {
            return Some(Pressed::Fold {
                node: toggle.node,
                folded: toggle.fold.folded,
            });
        }
    }
    None
}

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    focus: &FocusHandle,
    state: &Rc<RefCell<LayerState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let viewport = state.borrow().viewport;
    let at = event.position;
    let Some(r) = read(session) else { return };
    let Some(pressed) = hit_test(&r, viewport, at, window) else {
        return;
    };
    state.borrow_mut().press = Some(pressed);
    focus.focus(window, cx);
    // The canvas must not see this press: it would start a move or a marquee under the handle.
    cx.stop_propagation();
    window.refresh();
}

fn on_mouse_up(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<LayerState>>,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(pressed) = state.borrow_mut().press.take() else {
        return;
    };
    let viewport = state.borrow().viewport;
    let at = event.position;
    // Only a release over the control that was pressed runs it, as a button does.
    let over = {
        let Some(r) = read(session) else { return };
        hit_test(&r, viewport, at, window)
    };
    if over != Some(pressed) {
        return;
    }
    {
        let mut session = session.borrow_mut();
        match pressed {
            Pressed::Add { node, adds } => {
                add(&mut session, node, adds);
            }
            Pressed::Fold { node, folded } => {
                set_folded(&mut session, node, !folded);
            }
        }
    }
    cx.stop_propagation();
    window.refresh();
}

// --- the picture -----------------------------------------------------------

fn paint(
    session: &Rc<RefCell<Session>>,
    window: &mut Window,
    app: &mut App,
    bounds: Bounds<Pixels>,
    viewport: Viewport,
    hitbox: Hitbox,
    press: Option<Pressed>,
) {
    let Some(r) = read(session) else { return };
    let pointer = window.mouse_position();
    let cursor_at = point(f32::from(pointer.x), f32::from(pointer.y));
    let hover = if bounds.contains(&pointer) {
        hit_test(&r, viewport, pointer, window)
    } else {
        None
    };
    if hover.is_some() || press.is_some() {
        cursors::Shown::System(gpui::CursorStyle::PointingHand).show(
            window,
            Some(&hitbox),
            cursor_at,
        );
    }
    if let Some(handles) = &r.handles {
        let b = screen_box(handles.box_world(), &r.view, viewport);
        for handle in handles.handles() {
            let pressed = Pressed::Add {
                node: handles.node(),
                adds: handle.adds,
            };
            let lit = hover == Some(pressed) || press == Some(pressed);
            paint_plus(window, handle.rect(b), lit);
        }
    }
    for toggle in &r.toggles {
        let Some(world) = r.doc.world_bounds(toggle.node) else {
            continue;
        };
        let b = screen_box(world, &r.view, viewport);
        let width = count_width(window, toggle.fold);
        let pressed = Pressed::Fold {
            node: toggle.node,
            folded: toggle.fold.folded,
        };
        let lit = hover == Some(pressed) || press == Some(pressed);
        paint_fold(window, app, toggle.rect(b, width), toggle.fold, lit);
    }
}

/// A round "+" handle in `rect`, filled with the accent when lit.
fn paint_plus(window: &mut Window, rect: Bounds<Pixels>, lit: bool) {
    let accent = Hsla::from(rgb(theme::tokens_now().accent));
    let white = Hsla::from(rgb(0xffffff));
    window.paint_quad(PaintQuad {
        bounds: rect,
        corner_radii: Corners::all(px(RADIUS)),
        background: if lit { accent } else { white }.into(),
        border_widths: ring(),
        border_color: accent,
        border_style: Default::default(),
    });
    let ink = if lit { white } else { accent };
    let c = rect.center();
    window.paint_quad(bar(c, 2.0 * ARM_PX, GLYPH_PX, ink));
    window.paint_quad(bar(c, GLYPH_PX, 2.0 * ARM_PX, ink));
}

/// A fold toggle in `rect`: the count of hidden nodes when folded, a minus when open.
fn paint_fold(window: &mut Window, app: &mut App, rect: Bounds<Pixels>, fold: MindFold, lit: bool) {
    let accent = Hsla::from(rgb(theme::tokens_now().accent));
    let white = Hsla::from(rgb(0xffffff));
    window.paint_quad(PaintQuad {
        bounds: rect,
        corner_radii: Corners::all(px(FOLD_RADIUS)),
        background: if lit { accent } else { white }.into(),
        border_widths: ring(),
        border_color: accent,
        border_style: Default::default(),
    });
    let ink = if lit { white } else { accent };
    let c = rect.center();
    if !fold.folded {
        window.paint_quad(bar(c, 2.0 * ARM_PX * 0.7, GLYPH_PX, ink));
        return;
    }
    let text = fold.count.to_string();
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: ink.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text), px(COUNT_PT), &[run], None);
    let w = f32::from(line.width());
    let _ = line.paint(
        point(
            px(f32::from(c.x) - w / 2.0),
            px(f32::from(c.y) - COUNT_PT / 2.0),
        ),
        px(COUNT_PT),
        TextAlign::Left,
        None,
        window,
        app,
    );
}

/// The width of a toggle's count text, shaped at the pill's size: zero when it shows no count.
fn count_width(window: &mut Window, fold: MindFold) -> f32 {
    if !fold.folded {
        return 0.0;
    }
    let text = fold.count.to_string();
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: Hsla::from(rgb(theme::tokens_now().accent)).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line =
        window
            .text_system()
            .shape_line(SharedString::from(text), px(COUNT_PT), &[run], None);
    f32::from(line.width())
}

/// A glyph bar centred on `c`.
fn bar(c: Point<Pixels>, w: f32, h: f32, ink: Hsla) -> PaintQuad {
    let bounds = Bounds::new(
        point(px(f32::from(c.x) - w / 2.0), px(f32::from(c.y) - h / 2.0)),
        size(px(w), px(h)),
    );
    PaintQuad {
        bounds,
        corner_radii: Corners::all(px(h / 2.0)),
        background: ink.into(),
        border_widths: Edges {
            top: px(0.0),
            bottom: px(0.0),
            left: px(0.0),
            right: px(0.0),
        },
        border_color: ink,
        border_style: Default::default(),
    }
}

/// A one-pixel ring on every side.
fn ring() -> Edges<Pixels> {
    Edges {
        top: px(LINE_PX),
        bottom: px(LINE_PX),
        left: px(LINE_PX),
        right: px(LINE_PX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::NodeKind;
    use gpui::{Context, Render, TestAppContext};

    /// A 100 by 50 box at (10, 20).
    fn boxed() -> Bounds<Pixels> {
        Bounds::new(point(px(10.0), px(20.0)), size(px(100.0), px(50.0)))
    }

    /// A fold toggle on `side`, folded or not.
    fn toggle(folded: bool, side: &'static str) -> FoldToggle {
        FoldToggle {
            node: NodeId(1),
            fold: MindFold {
                folded,
                count: 3,
                side,
            },
        }
    }

    #[test]
    fn a_side_places_its_handle_off_the_box() {
        assert_eq!(Side::of("right"), Side::Right);
        assert_eq!(Side::of("left"), Side::Left);
        assert_eq!(Side::of("down"), Side::Below);
        assert_eq!(Side::of("anything else"), Side::Right);
        let b = boxed();
        assert_eq!(
            Side::Right.centre(b),
            point(px(10.0 + 100.0 + REACH), px(45.0)),
            "off the right edge, at the middle"
        );
        assert_eq!(Side::Left.centre(b), point(px(10.0 - REACH), px(45.0)));
        assert_eq!(
            Side::Below.centre(b),
            point(px(60.0), px(20.0 + 50.0 + REACH))
        );
    }

    #[test]
    fn a_handle_answers_the_pointer_in_its_square() {
        let b = boxed();
        let handle = Handle {
            adds: Adds::Child("right"),
            side: Side::Right,
        };
        let centre = handle.centre(b);
        let rect = handle.rect(b);
        assert_eq!(rect.size, size(px(2.0 * RADIUS), px(2.0 * RADIUS)));
        assert_eq!(rect.center(), centre);
        assert!(handle.hit(b, centre));
        assert!(
            !handle.hit(b, point(centre.x + px(RADIUS + 1.0), centre.y)),
            "past the edge is a miss"
        );
    }

    #[test]
    fn an_adds_spells_the_engines_params() {
        assert_eq!(Adds::Child("left").key(), "left");
        assert_eq!(Adds::Sibling.key(), "sibling");
        let node = NodeId(7);
        let child = Adds::Child("down").params(node);
        assert_eq!(child["side"], json!("down"));
        assert_eq!(child["edit"], json!(true), "the new node starts typing");
        let sibling = Adds::Sibling.params(node);
        assert_eq!(sibling["relation"], json!("sibling"));
        assert_eq!(sibling["edit"], json!(true));
    }

    #[test]
    fn the_fold_pill_is_a_disc_open_and_grows_with_its_count() {
        let open = toggle(false, "right");
        assert_eq!(
            open.size(40.0),
            size(px(2.0 * FOLD_RADIUS), px(2.0 * FOLD_RADIUS))
        );
        let folded = toggle(true, "right");
        assert_eq!(
            folded.size(4.0),
            size(px(2.0 * FOLD_RADIUS), px(2.0 * FOLD_RADIUS)),
            "a short count still fits the disc"
        );
        assert_eq!(folded.size(40.0).width, px(48.0), "a long count widens it");
        assert_eq!(folded.size(40.0).height, px(2.0 * FOLD_RADIUS));
    }

    #[test]
    fn a_fold_toggle_sits_beside_the_node_on_the_side_its_branches_leave() {
        let b = boxed();
        let right = toggle(true, "right");
        let left = toggle(true, "left");
        let down = toggle(true, "down");
        assert!(
            right.centre(b, 40.0).x > b.origin.x + b.size.width,
            "right of the box"
        );
        assert_eq!(right.centre(b, 40.0).y, b.center().y);
        assert!(left.centre(b, 40.0).x < b.origin.x, "left of the box");
        assert!(
            down.centre(b, 40.0).y > b.origin.y + b.size.height,
            "below the box"
        );
        assert_eq!(down.centre(b, 40.0).x, b.center().x);
        // A wider count moves the pill out by half of what it gained.
        let wider = right.centre(b, 40.0).x - right.centre(b, 10.0).x;
        assert_eq!(wider, px((48.0 - 18.0) * 0.5));
        let rect = right.rect(b, 40.0);
        assert_eq!(rect.size, right.size(40.0));
        assert_eq!(rect.center(), right.centre(b, 40.0));
    }

    #[test]
    fn a_page_box_maps_to_the_screen_at_the_zoom() {
        let view = ViewState {
            zoom: 2.0,
            vw: 800.0,
            vh: 600.0,
            ..ViewState::default()
        };
        let viewport = Viewport {
            origin: point(0.0, 0.0),
            size: (800.0, 600.0),
        };
        let b = screen_box(Rect::new(10.0, 20.0, 60.0, 70.0), &view, viewport);
        assert_eq!(b.size, size(px(100.0), px(100.0)), "the zoom doubles it");
    }

    #[test]
    fn a_plain_document_shows_no_handles() {
        let session = Session::new();
        assert!(
            MindHandles::of(&session).is_none(),
            "a design file is not a mind map"
        );
        assert!(FoldToggle::targets(&session).is_empty());
        assert_eq!(
            session.tool.tool,
            ToolId::Move,
            "the tool is not the reason"
        );
    }

    /// The layer in a window of its own.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        focus: FocusHandle,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(800.0)).h(px(600.0)).child(
                MindHandlesLayer::new(Rc::clone(&self.session), self.focus.clone()).element(),
            )
        }
    }

    #[gpui::test]
    fn the_layer_fills_the_window(cx: &mut TestAppContext) {
        let session = Rc::new(RefCell::new(Session::new()));
        let (view, window) = cx.add_window_view(move |_, cx| LayerView {
            session,
            focus: cx.focus_handle(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let bounds = window
            .debug_bounds("mind-handles-layer")
            .expect("the mind handles layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            (800.0, 600.0),
            "the layer fills the window it is drawn in"
        );
    }
}
