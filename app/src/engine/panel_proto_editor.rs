//! The prototype editor: interactions, wires and condition builders.
//!
//! Ported from figcraft's `ui-egui/src/panels/proto_editor.rs` and
//! `ui-egui/src/canvas/proto_canvas.rs`, split the way Spool's engine tree is:
//! the model and the command builders here, the overlay that draws the wires
//! over the canvas below them.
//!
//! # The commands
//!
//! Every edit is an engine command, like everything else in Spool:
//!
//! | command | params |
//! |---|---|
//! | `proto.interaction.add` | `ids`, and `dest` (a Navigate) or `action` (any other action) |
//! | `proto.interaction.remove` | `id`, `index` |
//! | `proto.action.add` / `.set` / `.remove` / `.move` | `ids`, `index`, `path`, then `action` or `to` |
//! | `proto.conditional.addBlock` / `.setCondition` / `.removeBlock` | `ids`, `index`, `path`, then `else`, `block`, `condition` |
//!
//! `ids`, `index` and `path` address one action: `index` is the interaction in
//! the layer's list, and `path` is the action's place in it (`[i]`, or
//! `[i, block, j, …]` inside conditional actions).
//!
//! # Where an interaction lives
//!
//! An interaction is one of the facts `lamine.yaml` owns (Owner B in
//! `docs/02-document-and-source-model.md`): the manifest already has the
//! spelling, `spool_source::manifest::NodeRecord::interactions`, and the
//! reader puts it back on the node. The save path is the gap: the manifest
//! builder in `app/src/engine/source_edits.rs` has no interaction edit, so an
//! interaction added in the editor lives in the open document and does not
//! reach `lamine.yaml` on save yet. That is reported rather than papered over
//! with a second source format.
//!
//! # The model
//!
//! [`Target`] is where a dragged wire would land, [`Slot`] addresses an action,
//! and [`Simple`] is a condition the builder can edit.
//!
//! # The overlay
//!
//! [`ProtoEditorLayer`] is a plain element over the canvas, like the ruler
//! guides: it draws the wires between layers and the frames they act on, a "+"
//! handle on selected layers that drags out a new interaction, and it opens an
//! interaction when its wire is clicked. It is a plain element rather than an
//! entity because it must be drawn again whenever the canvas is (a pan moves
//! every wire), so it cannot be cached the way an entity's element is; the
//! state it remembers between frames lives in a cell the canvas owns.
//!
//! Delete is the secondary click on a wire. The overlay is a child of the
//! canvas and cannot take the keyboard from it -- the canvas's own Delete
//! already belongs to the layer selection -- so removing an interaction has to
//! be a pointer gesture here.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::proto::{walk, Action, Expr, ExprOp};
use figcraft_doc::{Document, NodeId, VariableType, VariableValue, Variables};
use figcraft_engine::cmd::proto_actions::start_value;
use figcraft_engine::{Session, ViewState};
use figcraft_geom::Point;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, CursorStyle, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, PathBuilder, Pixels, Point as GPoint, Styled,
    Window,
};
use serde_json::{json, Value};

use super::canvas::{page_to_screen, screen_to_page, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Radius of the "+" handle a selected layer shows, in logical pixels.
pub const HANDLE_R: f32 = 7.0;

/// How close the pointer must be to a wire to hit it, in logical pixels.
pub const HIT_PX: f32 = 5.0;

// ---------------------------------------------------------------------------
// The wire being dragged
// ---------------------------------------------------------------------------

/// A connection being dragged out of a layer's handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drag {
    /// The layer the connection leaves.
    pub source: NodeId,
    /// Where it leaves the layer, on the page.
    ///
    /// A page point, not a screen one: the view can pan under the pointer while
    /// a wire is dragged, and the wire must keep leaving its layer.
    pub from: Point,
    /// The pointer, in window points.
    pub pos: GPoint<f32>,
}

// ---------------------------------------------------------------------------
// Where a wire would land
// ---------------------------------------------------------------------------

/// Where a dragged connection would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A top-level frame or section: a Navigate to it.
    Navigate(NodeId),
    /// A sibling variant of the source's own variant: a Change to it.
    ChangeTo(NodeId),
}

impl Target {
    /// The layer the wire points at.
    pub fn node(self) -> NodeId {
        match self {
            Target::Navigate(n) | Target::ChangeTo(n) => n,
        }
    }
}

/// The variant (a child of a component set) the layer is, or sits inside.
pub fn variant_of(doc: &Document, source: NodeId) -> Option<NodeId> {
    let is_set = |i: NodeId| {
        doc.node(i)
            .is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }))
    };
    std::iter::once(source)
        .chain(doc.ancestors(source))
        .find(|v| doc.node(*v).and_then(|n| n.parent).is_some_and(is_set))
}

/// The top-level frame under a page point (top-most first), else the innermost
/// section there: a connection to a section opens the frame of it shown last.
pub fn frame_at(doc: &Document, page: NodeId, p: Point) -> Option<NodeId> {
    let under = |i: &NodeId| doc.world_bounds(*i).is_some_and(|b| b.contains(p));
    doc.top_frames(page)
        .into_iter()
        .rev()
        .find(under)
        .or_else(|| doc.sections_in(page).into_iter().rev().find(under))
}

/// What a connection dragged from `source` and released at page point `p`
/// targets.
///
/// A sibling variant of the source's own variant (Change to), else a frame
/// other than the source's own (Navigate to). `None` over the source's own
/// variant, over the rest of its set (its background), and where no frame or
/// section is under the pointer.
pub fn target_at(doc: &Document, page: NodeId, source: NodeId, p: Point) -> Option<Target> {
    if let Some(v) = variant_of(doc, source) {
        if let Some(set) = doc.node(v).and_then(|n| n.parent) {
            if doc
                .node(set)
                .is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::ComponentSet { .. }))
            {
                let siblings = doc
                    .node(set)
                    .map(|n| n.children.clone())
                    .unwrap_or_default();
                if let Some(w) = siblings
                    .into_iter()
                    .rev()
                    .find(|w| doc.world_bounds(*w).is_some_and(|b| b.contains(p)))
                {
                    return (w != v).then_some(Target::ChangeTo(w));
                }
                // The set's own background: nothing, as in Figma, whatever
                // holds the set. (A set in a group has no top-level frame, so
                // the fallback below would offer a section around it.)
                if doc.world_bounds(set).is_some_and(|b| b.contains(p)) {
                    return None;
                }
            }
        }
    }
    frame_at(doc, page, p)
        .filter(|f| doc.top_level_frame(source) != Some(*f))
        .map(Target::Navigate)
}

/// Handle centres of the selected layers: the right edge, vertically centred,
/// offset clear of the selection outline.
pub fn handles(
    doc: &Document,
    view: &ViewState,
    viewport: Viewport,
    selection: &[NodeId],
) -> Vec<(NodeId, GPoint<f32>)> {
    selection
        .iter()
        .take(32)
        .filter(|i| doc.node(**i).is_some_and(|n| !n.is_page()))
        .filter_map(|i| {
            let b = doc.world_bounds(*i)?;
            let centre = page_to_screen(view, viewport, b.x1, (b.y0 + b.y1) / 2.0);
            Some((*i, point(centre.x + HANDLE_R + 4.0, centre.y)))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Addressing an action
// ---------------------------------------------------------------------------

/// An action of an interaction being edited: the layer, the interaction, and
/// the action's path (`[i]`, or `[i, block, j, …]` inside conditional actions).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Slot {
    /// The layer the interaction belongs to.
    pub node: NodeId,
    /// The interaction's index in the layer's list.
    pub k: usize,
    /// The action's path in the interaction's action tree.
    pub path: Vec<usize>,
}

impl Slot {
    /// The slot of the action at `path` of interaction `k` on `node`.
    pub fn new(node: NodeId, k: usize, path: Vec<usize>) -> Self {
        Self { node, k, path }
    }

    /// The slot of an action nested under this one: `path` extended.
    pub fn child(&self, path: &[usize]) -> Self {
        let mut next = self.path.clone();
        next.extend_from_slice(path);
        Self {
            node: self.node,
            k: self.k,
            path: next,
        }
    }
}

/// Where a variable picked in the variable picker goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VarPart {
    /// A set variable action's variable.
    SetVariable,
    /// The variable the condition of block `.0` tests.
    Lhs(usize),
    /// What the condition of block `.0` compares it with.
    Rhs(usize),
}

/// A variable picker target in a prototype action.
#[derive(Clone, Debug, PartialEq)]
pub struct VarSlot {
    /// The action whose variable is being picked.
    pub slot: Slot,
    /// Which of its variables the pick sets.
    pub part: VarPart,
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

/// One engine command: the id to run and the params to run it with.
#[derive(Clone, Debug, PartialEq)]
pub struct ProtoCommand {
    /// The engine's command id.
    pub id: &'static str,
    /// Its params object.
    pub params: Value,
}

impl ProtoCommand {
    /// A command with its params.
    pub fn new(id: &'static str, params: Value) -> Self {
        Self { id, params }
    }

    /// A command at `slot`, with `extra` merged into the addressing params.
    ///
    /// The ids are the one layer the slot names. figcraft's editor can edit
    /// several instances together; Spool has no multi-edit yet, so the list is
    /// always one long.
    pub fn at(slot: &Slot, id: &'static str, extra: Value) -> Self {
        let mut params = json!({
            "ids": [slot.node],
            "index": slot.k,
            "path": slot.path,
        });
        if let (Some(base), Value::Object(extra)) = (params.as_object_mut(), extra) {
            base.extend(extra);
        }
        Self { id, params }
    }

    /// A new interaction from `source` to `target`: a Navigate, or a Change to.
    pub fn add_interaction(source: NodeId, target: Target) -> Self {
        let params = match target {
            Target::Navigate(dest) => json!({ "ids": [source], "dest": dest }),
            Target::ChangeTo(dest) => {
                json!({ "ids": [source], "action": { "type": "changeTo", "dest": dest } })
            }
        };
        Self::new("proto.interaction.add", params)
    }

    /// Remove interaction `index` from `source`.
    pub fn remove_interaction(source: NodeId, index: usize) -> Self {
        Self::new(
            "proto.interaction.remove",
            json!({ "id": source, "index": index }),
        )
    }

    /// Replace the action at `slot`.
    pub fn set_action(slot: &Slot, action: Action) -> Self {
        Self::at(slot, "proto.action.set", json!({ "action": action }))
    }

    /// Add `action` after the last action of the list `slot` addresses.
    pub fn add_action(slot: &Slot, action: Action) -> Self {
        Self::at(slot, "proto.action.add", json!({ "action": action }))
    }

    /// Remove the action at `slot`.
    pub fn remove_action(slot: &Slot) -> Self {
        Self::at(slot, "proto.action.remove", json!({}))
    }

    /// Move the action at `slot` to `to` in its own list.
    pub fn move_action(slot: &Slot, to: usize) -> Self {
        Self::at(slot, "proto.action.move", json!({ "to": to }))
    }

    /// Add a block to the conditional action at `slot`: an else if before the
    /// else, or the else itself.
    pub fn add_block(slot: &Slot, otherwise: bool) -> Self {
        Self::at(
            slot,
            "proto.conditional.addBlock",
            json!({ "else": otherwise }),
        )
    }

    /// Set block `block`'s condition in the conditional action at `slot`.
    pub fn set_condition(slot: &Slot, block: usize, condition: Expr) -> Self {
        Self::at(
            slot,
            "proto.conditional.setCondition",
            json!({ "block": block, "condition": condition }),
        )
    }

    /// Remove block `block` from the conditional action at `slot`.
    pub fn remove_block(slot: &Slot, block: usize) -> Self {
        Self::at(
            slot,
            "proto.conditional.removeBlock",
            json!({ "block": block }),
        )
    }
}

// ---------------------------------------------------------------------------
// Conditions the builder can edit
// ---------------------------------------------------------------------------

/// What a simple condition compares its variable with.
#[derive(Clone, Debug, PartialEq)]
pub enum Rhs {
    /// A literal value.
    Value(VariableValue),
    /// Another variable.
    Variable(String),
    /// `not variable`.
    Nothing,
}

/// A condition the builder edits: a variable, an operator, and a value or
/// another variable.
#[derive(Clone, Debug, PartialEq)]
pub struct Simple {
    /// The variable tested.
    pub var: String,
    /// The operator.
    pub op: ExprOp,
    /// What it is compared with.
    pub rhs: Rhs,
}

impl Simple {
    /// The condition as an expression.
    pub fn expr(&self) -> Expr {
        let lhs = Expr::var(self.var.clone());
        match &self.rhs {
            Rhs::Nothing => Expr::op(ExprOp::Not, vec![lhs]),
            Rhs::Value(v) => Expr::op(self.op, vec![lhs, Expr::Value(v.clone())]),
            Rhs::Variable(w) => Expr::op(self.op, vec![lhs, Expr::var(w.clone())]),
        }
    }
}

/// The operators the builder offers as binary comparisons.
const BINARY: [ExprOp; 8] = [
    ExprOp::Equals,
    ExprOp::NotEqual,
    ExprOp::Less,
    ExprOp::LessOrEqual,
    ExprOp::Greater,
    ExprOp::GreaterOrEqual,
    ExprOp::And,
    ExprOp::Or,
];

/// `e` as a builder condition, if it is one: anything else is edited as an
/// expression.
pub fn simple(e: &Expr) -> Option<Simple> {
    let Expr::Op { op, args } = e else {
        return None;
    };
    match (op, args.as_slice()) {
        (ExprOp::Not, [Expr::Value(VariableValue::Alias(v))]) => Some(Simple {
            var: v.clone(),
            op: ExprOp::Not,
            rhs: Rhs::Nothing,
        }),
        (_, [Expr::Value(VariableValue::Alias(v)), rhs]) if BINARY.contains(op) => {
            let rhs = match rhs {
                Expr::Value(VariableValue::Alias(w)) => Rhs::Variable(w.clone()),
                Expr::Value(x) => Rhs::Value(x.clone()),
                _ => return None,
            };
            Some(Simple {
                var: v.clone(),
                op: *op,
                rhs,
            })
        }
        _ => None,
    }
}

/// The operators the builder offers for a variable of `kind`.
pub fn ops_for(kind: Option<VariableType>) -> &'static [ExprOp] {
    use ExprOp::*;
    match kind {
        Some(VariableType::Number) => {
            &[Equals, NotEqual, Less, LessOrEqual, Greater, GreaterOrEqual]
        }
        Some(VariableType::Boolean) => &[Equals, NotEqual, And, Or, Not],
        _ => &[Equals, NotEqual],
    }
}

/// `s` with operator `op`; what it compares with follows: `not` has nothing,
/// and the others a value when they had none.
pub fn with_op(s: &Simple, op: ExprOp, vars: &Variables) -> Simple {
    let rhs = match (op, &s.rhs) {
        (ExprOp::Not, _) => Rhs::Nothing,
        (_, Rhs::Nothing) => Rhs::Value(
            vars.get_by_id(&s.var)
                .map_or(VariableValue::Boolean(true), |v| start_value(vars, v)),
        ),
        (_, r) => r.clone(),
    };
    Simple {
        var: s.var.clone(),
        op,
        rhs,
    }
}

// ---------------------------------------------------------------------------
// The wires
// ---------------------------------------------------------------------------

/// One drawn connection: a layer, which interaction it is, and the frame it
/// acts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Noodle {
    /// The layer the connection starts at.
    pub source: NodeId,
    /// Which of the layer's interactions the connection is.
    pub index: usize,
    /// The layer the connection ends at.
    pub dest: NodeId,
    /// The curve's four control points, in window points.
    pub points: [GPoint<f32>; 4],
    /// The destination's bounds, in window points.
    pub dest_bounds: Bounds<Pixels>,
}

/// The prototype navigation edges (`source`, interaction index, `dest`) on
/// `page`, in tree order.
///
/// An interaction's first destination wins, wherever it is in the action tree
/// (a conditional's block is walked too), and an edge to another page is left
/// out: the wire can only point at a layer on the page it is drawn on.
pub fn noodle_edges(doc: &Document, page: NodeId) -> Vec<(NodeId, usize, NodeId)> {
    let mut edges = Vec::new();
    for id in doc.subtree(page) {
        let Some(node) = doc.node(id) else {
            continue;
        };
        for (index, interaction) in node.interactions.iter().enumerate() {
            let Some(dest) = walk(&interaction.actions).find_map(|action| action.dest()) else {
                continue;
            };
            if doc.page_of(dest) == Some(page) {
                edges.push((id, index, dest));
            }
        }
    }
    edges
}

/// A node's axis-aligned page bounds, in window points.
pub fn screen_bounds(
    doc: &Document,
    id: NodeId,
    view: &ViewState,
    viewport: Viewport,
) -> Option<Bounds<Pixels>> {
    let b = doc.world_bounds(id)?;
    let a = page_to_screen(view, viewport, b.x0, b.y0);
    let c = page_to_screen(view, viewport, b.x1, b.y1);
    Some(Bounds::new(
        point(px(a.x.min(c.x)), px(a.y.min(c.y))),
        size(px((a.x - c.x).abs()), px((a.y - c.y).abs())),
    ))
}

/// The drawn connections of `page`, in tree order.
pub fn noodles(doc: &Document, page: NodeId, view: &ViewState, viewport: Viewport) -> Vec<Noodle> {
    let mut out = Vec::new();
    for (source, index, dest) in noodle_edges(doc, page) {
        let Some(from) = screen_bounds(doc, source, view, viewport) else {
            continue;
        };
        let Some(to) = screen_bounds(doc, dest, view, viewport) else {
            continue;
        };
        out.push(Noodle {
            source,
            index,
            dest,
            points: curve_between(from, to),
            dest_bounds: to,
        });
    }
    out
}

/// The curve from `a` (a layer) to `b` (a frame): it leaves the side facing the
/// destination, with its control points halfway there and no closer than 40
/// points.
pub fn curve_between(a: Bounds<Pixels>, b: Bounds<Pixels>) -> [GPoint<f32>; 4] {
    let right = f32::from(b.center().x) >= f32::from(a.center().x);
    let (p0, p3) = if right {
        (a.right_center(), b.left_center())
    } else {
        (a.left_center(), b.right_center())
    };
    let p0 = point(f32::from(p0.x), f32::from(p0.y));
    let p3 = point(f32::from(p3.x), f32::from(p3.y));
    let s = if right { 1.0 } else { -1.0 };
    let dx = ((p3.x - p0.x).abs() * 0.5).max(40.0) * s;
    [p0, point(p0.x + dx, p0.y), point(p3.x - dx, p3.y), p3]
}

/// A point on the cubic `points` at `t`.
pub fn bezier(points: &[GPoint<f32>; 4], t: f32) -> GPoint<f32> {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    point(
        w[0] * points[0].x + w[1] * points[1].x + w[2] * points[2].x + w[3] * points[3].x,
        w[0] * points[0].y + w[1] * points[1].y + w[2] * points[2].y + w[3] * points[3].y,
    )
}

/// The distance from `q` to the cubic `points`, sampled in 32 segments.
pub fn bezier_distance(points: &[GPoint<f32>; 4], q: GPoint<f32>) -> f32 {
    let mut best = f32::INFINITY;
    let mut previous = points[0];
    for step in 1..=32 {
        let current = bezier(points, step as f32 / 32.0);
        best = best.min(segment_distance(previous, current, q));
        previous = current;
    }
    best
}

/// The distance from `q` to the segment `a`-`b`.
pub fn segment_distance(a: GPoint<f32>, b: GPoint<f32>, q: GPoint<f32>) -> f32 {
    let ab = point(b.x - a.x, b.y - a.y);
    let len2 = ab.x * ab.x + ab.y * ab.y;
    let t = if len2 > 0.0 {
        (((q.x - a.x) * ab.x + (q.y - a.y) * ab.y) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = a.x + ab.x * t - q.x;
    let dy = a.y + ab.y * t - q.y;
    (dx * dx + dy * dy).sqrt()
}

/// The distance between two points.
fn distance(a: GPoint<f32>, b: GPoint<f32>) -> f32 {
    let (dx, dy) = (a.x - b.x, a.y - b.y);
    (dx * dx + dy * dy).sqrt()
}

/// The connection a pointer at `at` is over, if any: the nearest within
/// [`HIT_PX`], so a click on a crossing picks the closest line.
pub fn connection_at(noodles: &[Noodle], at: GPoint<f32>) -> Option<(NodeId, usize)> {
    noodles
        .iter()
        .map(|n| (n, bezier_distance(&n.points, at)))
        .filter(|(_, d)| *d < HIT_PX)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(n, _)| (n.source, n.index))
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the prototype editor remembers between frames.
#[derive(Clone, Debug)]
pub struct ProtoEditorState {
    /// The wire being dragged out, if any.
    pub drag: Option<Drag>,
    /// The interaction whose editor is open, if any.
    pub open: Option<(NodeId, usize)>,
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The hitbox the pointer is captured on while a wire is dragged.
    pub hitbox: Option<Hitbox>,
}

impl Default for ProtoEditorState {
    fn default() -> Self {
        Self {
            drag: None,
            open: None,
            viewport: Viewport::empty(),
            hitbox: None,
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    /// The document.
    doc: Arc<Document>,
    /// The page on it.
    page: NodeId,
    /// The camera.
    view: ViewState,
    /// The selected layers.
    selection: Vec<NodeId>,
    /// Whether text or a vector is being edited.
    editing: bool,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        page: ds.page,
        view: ds.view.clone(),
        selection: ds.selection.clone(),
        editing: ds.text_edit.is_some() || ds.vector_edit.is_some(),
    })
}

/// The prototype editor's overlay: the wires, the handles and their gestures.
///
/// A plain element rather than an entity, for the reason the module documents:
/// it is redrawn with the canvas, and its state lives in a cell the canvas owns.
pub struct ProtoEditorLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The canvas's keyboard focus: a press here has to keep it, because the
    /// canvas never sees a press this layer consumes.
    focus: FocusHandle,
    /// The gesture in progress and the open interaction.
    state: Rc<RefCell<ProtoEditorState>>,
    /// Whether the Prototype tab is open. Off: nothing is drawn or handled.
    active: bool,
}

impl ProtoEditorLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(
        session: Rc<RefCell<Session>>,
        focus: FocusHandle,
        state: Rc<RefCell<ProtoEditorState>>,
    ) -> Self {
        Self {
            session,
            focus,
            state,
            active: true,
        }
    }

    /// Draw and handle only while `active` (the Prototype tab is open).
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// The layer's element: the wires, the handles, and the pointer handlers.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_focus = self.focus.clone();
        let down_state = Rc::clone(&self.state);
        let down_active = self.active;
        let move_state = Rc::clone(&self.state);
        let move_active = self.active;
        let up_session = Rc::clone(&self.session);
        let up_state = Rc::clone(&self.state);
        let up_active = self.active;
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        let paint_active = self.active;
        div()
            .id("proto-editor-layer")
            .debug_selector(|| "proto-editor-layer".to_string())
            .absolute()
            .size_full()
            .on_any_mouse_down(move |event, window, cx| {
                on_mouse_down(
                    &down_session,
                    &down_focus,
                    &down_state,
                    down_active,
                    event,
                    window,
                    cx,
                );
            })
            .on_mouse_move(move |event, window, cx| {
                on_mouse_move(&move_state, move_active, event, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                on_mouse_up(&up_session, &up_state, up_active, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: the pointer is captured on it
                        // while a wire is dragged, and the cursor is set on it.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let mut state = prepaint_state.borrow_mut();
                        state.viewport = Viewport::new(bounds);
                        state.hitbox = Some(hitbox);
                        bounds
                    },
                    move |bounds, _prepainted, window, app| {
                        paint(
                            &paint_session,
                            &paint_state,
                            paint_active,
                            window,
                            app,
                            bounds,
                        );
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Run a prototype command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, command: &ProtoCommand) -> Option<Value> {
    run_id(session, command.id, command.params.clone())
}

/// Run `id` with `params`.
fn run_id(session: &Rc<RefCell<Session>>, id: &str, params: Value) -> Option<Value> {
    let mut session = session.borrow_mut();
    match session.execute(id, &params) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("spool_engine_command_failed id={id} error={error}");
            None
        }
    }
}

/// Take the pointer, so a drag that leaves the layer still ends.
fn capture(state: &ProtoEditorState, window: &mut Window) {
    let Some(hitbox) = state.hitbox.as_ref() else {
        return;
    };
    window.capture_pointer(hitbox.id);
}

// --- the pointer -----------------------------------------------------------

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    focus: &FocusHandle,
    state: &Rc<RefCell<ProtoEditorState>>,
    active: bool,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if !active {
        return;
    }
    let Some(r) = read(session) else {
        return;
    };
    if state.borrow().drag.is_some() {
        return;
    }
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let viewport = state.borrow().viewport;
    if !viewport.contains(at) {
        return;
    }
    // A press on a handle of a selected layer starts a wire.
    if event.button == MouseButton::Left {
        let over = handles(&r.doc, &r.view, viewport, &r.selection)
            .into_iter()
            .find(|(_, c)| distance(*c, at) <= HANDLE_R + 3.0);
        if let Some((source, centre)) = over {
            let from = screen_to_page(&r.view, viewport, centre);
            state.borrow_mut().drag = Some(Drag {
                source,
                from,
                pos: at,
            });
            capture(&state.borrow(), window);
            focus.focus(window, cx);
            cx.stop_propagation();
            window.refresh();
            return;
        }
    }
    // A press on a wire selects its layer and opens the interaction; a
    // secondary press removes it.
    if let Some((source, index)) = connection_at(&noodles(&r.doc, r.page, &r.view, viewport), at) {
        match event.button {
            MouseButton::Left => {
                run_id(session, "select.set", json!({ "ids": [source] }));
                state.borrow_mut().open = Some((source, index));
                focus.focus(window, cx);
            }
            MouseButton::Right => {
                run(session, &ProtoCommand::remove_interaction(source, index));
                let mut state = state.borrow_mut();
                if state.open == Some((source, index)) {
                    state.open = None;
                }
            }
            _ => {}
        }
        cx.stop_propagation();
        window.refresh();
        return;
    }
    // A press on the empty canvas closes the open editor, and goes on to the
    // canvas (which may start a marquee or a selection drag there).
    if event.button == MouseButton::Left && state.borrow().open.is_some() {
        state.borrow_mut().open = None;
        window.refresh();
    }
}

fn on_mouse_move(
    state: &Rc<RefCell<ProtoEditorState>>,
    active: bool,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if !active {
        return;
    }
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let mut state = state.borrow_mut();
    let Some(drag) = state.drag.as_mut() else {
        return;
    };
    drag.pos = at;
    drop(state);
    // The canvas must not see this move: it would hover a layer under a wire
    // that is being dragged.
    cx.stop_propagation();
    window.refresh();
}

fn on_mouse_up(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<ProtoEditorState>>,
    active: bool,
    event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if !active {
        return;
    }
    let Some(drag) = state.borrow_mut().drag.take() else {
        return;
    };
    window.release_pointer();
    let Some(r) = read(session) else {
        return;
    };
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let viewport = state.borrow().viewport;
    let p = screen_to_page(&r.view, viewport, at);
    if let Some(target) = target_at(&r.doc, r.page, drag.source, p) {
        if let Some(response) = run(session, &ProtoCommand::add_interaction(drag.source, target)) {
            let index = response.get("index").and_then(Value::as_u64).unwrap_or(0) as usize;
            state.borrow_mut().open = Some((drag.source, index));
        }
    }
    cx.stop_propagation();
    window.refresh();
}

// --- the picture -----------------------------------------------------------

/// Draw the wires, the handles and the wire being dragged, and give the
/// pointer the cursor of whatever it is over.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<ProtoEditorState>>,
    active: bool,
    window: &mut Window,
    _app: &mut App,
    bounds: Bounds<Pixels>,
) {
    if !active {
        return;
    }
    let Some(r) = read(session) else {
        return;
    };
    let (drag, open, viewport) = {
        let state = state.borrow();
        (state.drag, state.open, state.viewport)
    };
    let pointer = window.mouse_position();
    let at = point(f32::from(pointer.x), f32::from(pointer.y));
    let inside = bounds.contains(&pointer);
    let wires = noodles(&r.doc, r.page, &r.view, viewport);
    let hover = if drag.is_none() && inside {
        connection_at(&wires, at)
    } else {
        None
    };
    let accent = accent();
    let white = white();
    // The cursor: a handle is a crosshair, a wire a pointing hand.
    if inside {
        if let Some(hitbox) = state.borrow().hitbox.as_ref() {
            let over_handle = drag.is_none()
                && handles(&r.doc, &r.view, viewport, &r.selection)
                    .iter()
                    .any(|(_, c)| distance(*c, at) <= HANDLE_R + 3.0);
            let style = if over_handle {
                CursorStyle::Crosshair
            } else if hover.is_some() {
                CursorStyle::PointingHand
            } else {
                CursorStyle::Arrow
            };
            window.set_cursor_style(style, hitbox);
        }
    }
    for noodle in &wires {
        let selected = r.selection.contains(&noodle.source);
        let is_open = open == Some((noodle.source, noodle.index));
        let near = hover == Some((noodle.source, noodle.index));
        let colour = if selected || is_open || near {
            accent
        } else {
            accent.alpha(0.55)
        };
        let width = if is_open || near {
            2.5
        } else if selected {
            2.0
        } else {
            1.5
        };
        // The destination is outlined, so the frame the wire acts on reads as
        // the target.
        if selected || is_open {
            stroke_rect(window, noodle.dest_bounds, 1.0, accent.alpha(0.7));
        }
        cubic(window, &noodle.points, width, colour);
        circle(window, noodle.points[0], 3.5, colour, Some(white));
        arrow(window, &noodle.points, colour);
    }
    match drag {
        Some(d) => {
            let from = page_to_screen(&r.view, viewport, d.from.x, d.from.y);
            if let Some(target) = target_at(
                &r.doc,
                r.page,
                d.source,
                screen_to_page(&r.view, viewport, d.pos),
            ) {
                if let Some(b) = screen_bounds(&r.doc, target.node(), &r.view, viewport) {
                    stroke_rect(window, b, 2.0, accent);
                }
            }
            let dx = ((d.pos.x - from.x).abs() * 0.5).max(30.0)
                * if d.pos.x >= from.x { 1.0 } else { -1.0 };
            let points = [
                from,
                point(from.x + dx, from.y),
                point(d.pos.x - dx, d.pos.y),
                d.pos,
            ];
            cubic(window, &points, 2.0, accent);
            arrow(window, &points, accent);
            plus_handle(window, from, true, accent, white);
        }
        None => {
            if r.editing {
                return;
            }
            for (_, centre) in handles(&r.doc, &r.view, viewport, &r.selection) {
                let hot = inside && distance(centre, at) <= HANDLE_R + 3.0;
                plus_handle(window, centre, hot, accent, white);
            }
        }
    }
}

// --- the primitives --------------------------------------------------------

/// The prototype accent: the selection colour, so a wire reads as an editor
/// object and never as artwork.
fn accent() -> Hsla {
    Hsla::from(rgb(crate::theme::tokens_now().accent))
}

/// White: handles and arrow rings are read on the accent and on any artwork.
fn white() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: 1.0,
    }
}

/// A window point as a GPUI point.
fn px_point(at: GPoint<f32>) -> GPoint<Pixels> {
    point(px(at.x), px(at.y))
}

/// A cubic curve through four window points, stroked.
fn cubic(window: &mut Window, points: &[GPoint<f32>; 4], width: f32, colour: Hsla) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(px_point(points[0]));
    builder.cubic_bezier_to(
        px_point(points[3]),
        px_point(points[1]),
        px_point(points[2]),
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// The arrow head at the end of a wire.
fn arrow(window: &mut Window, points: &[GPoint<f32>; 4], colour: Hsla) {
    let tip = points[3];
    let before = bezier(points, 0.9);
    let mut dir = point(tip.x - before.x, tip.y - before.y);
    let length = (dir.x * dir.x + dir.y * dir.y).sqrt();
    if !length.is_finite() || length <= 0.5 {
        dir = point(1.0, 0.0);
    } else {
        dir = point(dir.x / length, dir.y / length);
    }
    let normal = point(-dir.y, dir.x);
    let a = point(
        tip.x - dir.x * 8.0 + normal.x * 4.5,
        tip.y - dir.y * 8.0 + normal.y * 4.5,
    );
    let b = point(
        tip.x - dir.x * 8.0 - normal.x * 4.5,
        tip.y - dir.y * 8.0 - normal.y * 4.5,
    );
    let mut builder = PathBuilder::fill();
    builder.add_polygon(
        &[
            point(px(tip.x), px(tip.y)),
            point(px(a.x), px(a.y)),
            point(px(b.x), px(b.y)),
        ],
        true,
    );
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// A circle, filled, with a ring of another colour.
fn circle(window: &mut Window, at: GPoint<f32>, radius: f32, colour: Hsla, ring: Option<Hsla>) {
    let mut builder = PathBuilder::fill();
    circle_path(&mut builder, px(at.x), px(at.y), px(radius));
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
    if let Some(ring) = ring {
        let mut builder = PathBuilder::stroke(px(1.0));
        circle_path(&mut builder, px(at.x), px(at.y), px(radius));
        if let Ok(path) = builder.build() {
            window.paint_path(path, ring);
        }
    }
}

/// A full circle as two half-arcs, the only circle GPUI's path builder can
/// express.
fn circle_path(builder: &mut PathBuilder, x: Pixels, y: Pixels, r: Pixels) {
    builder.move_to(point(x + r, y));
    builder.arc_to(point(r, r), px(0.0), false, true, point(x - r, y));
    builder.arc_to(point(r, r), px(0.0), false, true, point(x + r, y));
    builder.close();
}

/// The "+" handle a selected layer shows.
fn plus_handle(window: &mut Window, centre: GPoint<f32>, hot: bool, accent: Hsla, white: Hsla) {
    let r = HANDLE_R + if hot { 1.0 } else { 0.0 };
    let mut builder = PathBuilder::fill();
    circle_path(&mut builder, px(centre.x), px(centre.y), px(r));
    if let Ok(path) = builder.build() {
        window.paint_path(path, accent);
    }
    let mut builder = PathBuilder::stroke(px(1.5));
    circle_path(&mut builder, px(centre.x), px(centre.y), px(r));
    if let Ok(path) = builder.build() {
        window.paint_path(path, white);
    }
    let mut builder = PathBuilder::stroke(px(1.5));
    builder.move_to(point(px(centre.x - 3.5), px(centre.y)));
    builder.line_to(point(px(centre.x + 3.5), px(centre.y)));
    builder.move_to(point(px(centre.x), px(centre.y - 3.5)));
    builder.line_to(point(px(centre.x), px(centre.y + 3.5)));
    if let Ok(path) = builder.build() {
        window.paint_path(path, white);
    }
}

/// A rectangle's outline.
fn stroke_rect(window: &mut Window, bounds: Bounds<Pixels>, width: f32, colour: Hsla) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    let a = bounds.origin;
    let b = bounds.bottom_right();
    builder.move_to(a);
    builder.line_to(point(b.x, a.y));
    builder.line_to(b);
    builder.line_to(point(a.x, b.y));
    builder.close();
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::{BTreeMap, BTreeSet};

    use figcraft_doc::proto::{ConditionalBlock, Easing, Interaction, Transition, Trigger};
    use figcraft_doc::{NodeKind, Variable};
    use gpui::{Context, Modifiers, Render, TestAppContext, VisualTestContext};

    // --- fixtures ---------------------------------------------------------

    /// A session over `doc`, with the camera at the page's origin on a
    /// 1200x900 canvas at 100%.
    fn session(doc: Document) -> Rc<RefCell<Session>> {
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            let ds = session.ds_mut().expect("a document");
            ds.view.vw = 1200.0;
            ds.view.vh = 900.0;
            ds.view.cx = 0.0;
            ds.view.cy = 0.0;
            ds.view.zoom = 1.0;
        }
        session
    }

    /// A session with one page and two frames: A at the origin, B to its right.
    fn session_with_frames() -> (Rc<RefCell<Session>>, NodeId, NodeId, NodeId) {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let a = doc
            .create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let b = doc
            .create(page, NodeKind::Frame, "B", 200.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        (session(doc), page, a, b)
    }

    /// A session with a component set of two variants, and a layer in the first.
    fn session_with_variants() -> (Rc<RefCell<Session>>, NodeId, NodeId, NodeId, NodeId) {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let set = doc
            .create(
                page,
                NodeKind::ComponentSet {
                    description: String::new(),
                },
                "Button",
                0.0,
                0.0,
                300.0,
                100.0,
            )
            .expect("a set");
        let default = doc
            .create(set, NodeKind::Frame, "Default", 0.0, 0.0, 100.0, 100.0)
            .expect("a variant");
        let hover = doc
            .create(set, NodeKind::Frame, "Hover", 100.0, 0.0, 100.0, 100.0)
            .expect("a variant");
        let inner = doc
            .create(default, NodeKind::Rectangle, "bg", 10.0, 10.0, 50.0, 50.0)
            .expect("a layer");
        (session(doc), set, default, hover, inner)
    }

    /// The camera and the viewport the tests draw into.
    fn camera(session: &Rc<RefCell<Session>>) -> (ViewState, Viewport) {
        let session = session.borrow();
        let view = session.ds().expect("a document").view.clone();
        (
            view,
            Viewport {
                origin: point(0.0, 0.0),
                size: (1200.0, 900.0),
            },
        )
    }

    /// The session's document.
    fn doc_of(session: &Rc<RefCell<Session>>) -> Arc<Document> {
        session.borrow().ds().expect("a document").doc.clone()
    }

    /// Select `ids`.
    fn select(session: &Rc<RefCell<Session>>, ids: &[NodeId]) {
        session
            .borrow_mut()
            .execute("select.set", &json!({ "ids": ids }))
            .expect("a selection");
    }

    /// An interaction holding `actions`, as the document stores it.
    fn interaction(actions: Vec<Action>) -> Interaction {
        Interaction {
            trigger: Trigger::default(),
            actions,
            transition: Transition::default(),
            duration_ms: 300,
            easing: Easing::default(),
            delay_ms: 0,
            bound: BTreeMap::new(),
        }
    }

    // --- the model ---------------------------------------------------------

    #[test]
    fn a_wire_to_a_frame_navigates_to_it() {
        let (session, page, a, b) = session_with_frames();
        let doc = doc_of(&session);
        assert_eq!(
            target_at(&doc, page, a, Point::new(250.0, 50.0)),
            Some(Target::Navigate(b)),
            "the frame under the pointer is the destination"
        );
        assert_eq!(
            target_at(&doc, page, a, Point::new(50.0, 50.0)),
            None,
            "a wire does not point back at the source's own frame"
        );
    }

    #[test]
    fn a_wire_to_a_sibling_variant_changes_to_it() {
        let (session, _set, default, hover, inner) = session_with_variants();
        let doc = doc_of(&session);
        let page = doc.pages[0];
        assert_eq!(
            variant_of(&doc, inner),
            Some(default),
            "the layer is in the first variant"
        );
        assert_eq!(
            target_at(&doc, page, inner, Point::new(150.0, 50.0)),
            Some(Target::ChangeTo(hover)),
            "another variant of the same set is a Change to"
        );
        assert_eq!(
            target_at(&doc, page, inner, Point::new(50.0, 50.0)),
            None,
            "the source's own variant is not a destination"
        );
        assert_eq!(
            target_at(&doc, page, inner, Point::new(250.0, 50.0)),
            None,
            "nor is the set's own background"
        );
    }

    #[test]
    fn a_layer_in_a_frame_navigates_out_of_it() {
        let (session, page, a, b) = session_with_frames();
        let doc = doc_of(&session);
        assert_eq!(frame_at(&doc, page, Point::new(250.0, 50.0)), Some(b));
        assert_eq!(
            target_at(&doc, page, a, Point::new(250.0, 50.0)),
            Some(Target::Navigate(b))
        );
    }

    #[test]
    fn handles_sit_clear_of_a_selected_layers_right_edge() {
        let (session, _page, a, b) = session_with_frames();
        let (view, viewport) = camera(&session);
        let doc = doc_of(&session);
        let found = handles(&doc, &view, viewport, &[a, b]);
        assert_eq!(found.len(), 2);
        // A is page (0..100, 0..100): its right edge is window x 700, its
        // middle y 500, and the handle is HANDLE_R + 4 to the right.
        assert_eq!(found[0], (a, point(700.0 + HANDLE_R + 4.0, 500.0)));
        assert_eq!(found[1], (b, point(900.0 + HANDLE_R + 4.0, 500.0)));
        // A page gets no handle: there is no wire out of the canvas itself.
        let page = doc.pages[0];
        assert!(handles(&doc, &view, viewport, &[page]).is_empty());
    }

    // --- the commands ------------------------------------------------------

    #[test]
    fn a_navigate_wire_is_a_click_navigate() {
        let command = ProtoCommand::add_interaction(NodeId(3), Target::Navigate(NodeId(7)));
        assert_eq!(command.id, "proto.interaction.add");
        assert_eq!(
            command.params,
            json!({ "ids": [3], "dest": 7 }),
            "a Navigate is the `dest` shorthand"
        );
    }

    #[test]
    fn a_change_to_wire_is_a_change_to_action() {
        let command = ProtoCommand::add_interaction(NodeId(3), Target::ChangeTo(NodeId(7)));
        assert_eq!(command.id, "proto.interaction.add");
        assert_eq!(
            command.params,
            json!({ "ids": [3], "action": { "type": "changeTo", "dest": 7 } }),
            "a Change to goes as an action"
        );
    }

    #[test]
    fn removing_an_interaction_names_the_layer_and_index() {
        let command = ProtoCommand::remove_interaction(NodeId(3), 2);
        assert_eq!(command.id, "proto.interaction.remove");
        assert_eq!(command.params, json!({ "id": 3, "index": 2 }));
    }

    #[test]
    fn an_action_command_addresses_its_slot() {
        let slot = Slot::new(NodeId(3), 1, vec![0, 2, 1]);
        let command = ProtoCommand::remove_action(&slot);
        assert_eq!(command.id, "proto.action.remove");
        assert_eq!(
            command.params,
            json!({ "ids": [3], "index": 1, "path": [0, 2, 1] }),
            "the slot is ids, index and path"
        );
        let command = ProtoCommand::move_action(&slot, 4);
        assert_eq!(command.id, "proto.action.move");
        assert_eq!(command.params["to"], 4);
        let command = ProtoCommand::set_action(
            &slot,
            Action::Navigate {
                dest: NodeId(9),
                preserve_scroll: false,
            },
        );
        assert_eq!(command.id, "proto.action.set");
        assert_eq!(
            command.params["action"],
            json!({ "type": "navigate", "dest": 9 })
        );
        let command = ProtoCommand::add_action(&slot, Action::Back);
        assert_eq!(command.id, "proto.action.add");
        assert_eq!(command.params["action"], json!({ "type": "back" }));
    }

    #[test]
    fn a_conditional_command_addresses_its_block() {
        let slot = Slot::new(NodeId(3), 0, vec![1]);
        let condition = Expr::op(
            ExprOp::Equals,
            vec![Expr::var("count"), Expr::Value(VariableValue::Number(3.0))],
        );
        let command = ProtoCommand::set_condition(&slot, 2, condition.clone());
        assert_eq!(command.id, "proto.conditional.setCondition");
        assert_eq!(command.params["block"], 2);
        assert_eq!(command.params["path"], json!([1]));
        assert_eq!(
            command.params["condition"],
            json!(condition),
            "the condition goes as expression JSON"
        );
        let command = ProtoCommand::add_block(&slot, true);
        assert_eq!(command.id, "proto.conditional.addBlock");
        assert_eq!(command.params["else"], true);
        let command = ProtoCommand::remove_block(&slot, 2);
        assert_eq!(command.id, "proto.conditional.removeBlock");
        assert_eq!(command.params["block"], 2);
    }

    // --- conditions --------------------------------------------------------

    #[test]
    fn a_binary_condition_is_simple() {
        let e = Expr::op(
            ExprOp::Less,
            vec![Expr::var("count"), Expr::Value(VariableValue::Number(3.0))],
        );
        assert_eq!(
            simple(&e),
            Some(Simple {
                var: "count".to_owned(),
                op: ExprOp::Less,
                rhs: Rhs::Value(VariableValue::Number(3.0)),
            })
        );
        let e = Expr::op(ExprOp::Equals, vec![Expr::var("a"), Expr::var("b")]);
        assert_eq!(
            simple(&e).map(|s| s.rhs),
            Some(Rhs::Variable("b".to_owned())),
            "a variable on the right stays a variable"
        );
        let e = Expr::op(ExprOp::Not, vec![Expr::var("done")]);
        assert_eq!(
            simple(&e).map(|s| s.rhs),
            Some(Rhs::Nothing),
            "not has nothing to compare with"
        );
        assert_eq!(
            simple(&Expr::op(
                ExprOp::Not,
                vec![Expr::Value(VariableValue::Boolean(true))]
            )),
            None,
            "not of a literal is not a builder condition"
        );
        assert_eq!(
            simple(&Expr::op(
                ExprOp::Add,
                vec![Expr::var("a"), Expr::Value(VariableValue::Number(1.0))],
            )),
            None,
            "an arithmetic operator is not a comparison"
        );
        assert_eq!(simple(&Expr::Value(VariableValue::Boolean(true))), None);
    }

    #[test]
    fn a_simple_condition_round_trips_through_its_expression() {
        for s in [
            Simple {
                var: "count".to_owned(),
                op: ExprOp::GreaterOrEqual,
                rhs: Rhs::Value(VariableValue::Number(3.0)),
            },
            Simple {
                var: "theme".to_owned(),
                op: ExprOp::Equals,
                rhs: Rhs::Variable("accent".to_owned()),
            },
            Simple {
                var: "done".to_owned(),
                op: ExprOp::Not,
                rhs: Rhs::Nothing,
            },
        ] {
            assert_eq!(simple(&s.expr()), Some(s.clone()), "{s:?}");
        }
    }

    #[test]
    fn the_operators_follow_the_variables_type() {
        assert!(
            ops_for(Some(VariableType::Number)).contains(&ExprOp::Less),
            "a number compares by order"
        );
        assert!(
            ops_for(Some(VariableType::Boolean)).contains(&ExprOp::And),
            "a boolean combines"
        );
        assert!(
            !ops_for(Some(VariableType::Boolean)).contains(&ExprOp::Less),
            "a boolean has no order"
        );
        assert_eq!(ops_for(None), &[ExprOp::Equals, ExprOp::NotEqual]);
        assert_eq!(
            ops_for(Some(VariableType::String)),
            &[ExprOp::Equals, ExprOp::NotEqual]
        );
    }

    /// A document's variables: one number variable, `count`.
    fn variables() -> Variables {
        Variables {
            collections: Vec::new(),
            variables: vec![Variable {
                id: "count".to_owned(),
                name: "Count".to_owned(),
                collection: "numbers".to_owned(),
                kind: VariableType::Number,
                values: BTreeMap::from([("default".to_owned(), VariableValue::Number(4.0))]),
                description: String::new(),
                scopes: None,
                hidden_from_publishing: false,
                extends: None,
                overrides: BTreeSet::new(),
                code_syntax: BTreeMap::new(),
            }],
        }
    }

    #[test]
    fn changing_the_operator_keeps_the_comparison_it_can() {
        let vars = variables();
        let s = Simple {
            var: "count".to_owned(),
            op: ExprOp::Equals,
            rhs: Rhs::Value(VariableValue::Number(4.0)),
        };
        assert_eq!(
            with_op(&s, ExprOp::Greater, &vars).rhs,
            Rhs::Value(VariableValue::Number(4.0)),
            "a value stays when the operator still compares"
        );
        assert_eq!(
            with_op(&s, ExprOp::Not, &vars).rhs,
            Rhs::Nothing,
            "not has nothing to compare with"
        );
    }

    #[test]
    fn changing_from_not_starts_from_the_variables_value() {
        let vars = variables();
        let s = Simple {
            var: "count".to_owned(),
            op: ExprOp::Not,
            rhs: Rhs::Nothing,
        };
        let next = with_op(&s, ExprOp::Equals, &vars);
        assert_eq!(next.var, "count");
        assert!(
            matches!(next.rhs, Rhs::Value(VariableValue::Number(_))),
            "a comparison starts from the variable's own value: {:?}",
            next.rhs
        );
    }

    // --- the wires ---------------------------------------------------------

    #[test]
    fn a_wire_is_drawn_for_each_interaction_on_the_page() {
        let (session, page, a, b) = session_with_frames();
        {
            let mut session = session.borrow_mut();
            session
                .execute("proto.interaction.add", &json!({ "ids": [a], "dest": b }))
                .expect("an interaction");
        }
        let doc = doc_of(&session);
        assert_eq!(noodle_edges(&doc, page), vec![(a, 0, b)]);
    }

    #[test]
    fn a_wire_to_another_page_is_not_drawn() {
        let (session, page, a, b) = session_with_frames();
        let elsewhere = {
            let mut session = session.borrow_mut();
            let doc = session.doc_mut().expect("a document");
            let other = doc.add_page("Elsewhere");
            let far = doc
                .create(other, NodeKind::Frame, "Far", 0.0, 0.0, 100.0, 100.0)
                .expect("a frame");
            session
                .execute("proto.interaction.add", &json!({ "ids": [a], "dest": far }))
                .expect("an interaction");
            far
        };
        let doc = doc_of(&session);
        assert!(
            noodle_edges(&doc, page).is_empty(),
            "there is nowhere on this page to point at"
        );
        assert_eq!(doc.page_of(elsewhere), Some(doc.pages[1]));
        assert_eq!(doc.page_of(b), Some(page));
    }

    #[test]
    fn a_conditional_action_still_gives_its_wire_a_destination() {
        let (session, page, a, b) = session_with_frames();
        {
            let mut session = session.borrow_mut();
            let doc = session.doc_mut().expect("a document");
            doc.get_mut(a)
                .expect("a layer")
                .interactions
                .push(interaction(vec![Action::Conditional {
                    blocks: vec![ConditionalBlock {
                        condition: None,
                        actions: vec![Action::Navigate {
                            dest: b,
                            preserve_scroll: false,
                        }],
                    }],
                }]));
        }
        let doc = doc_of(&session);
        assert_eq!(
            noodle_edges(&doc, page),
            vec![(a, 0, b)],
            "the destination inside a block is the wire's end"
        );
    }

    #[test]
    fn the_curve_leaves_the_facing_side() {
        let a = Bounds::new(point(px(0.0), px(0.0)), size(px(50.0), px(20.0)));
        let b = Bounds::new(point(px(200.0), px(100.0)), size(px(100.0), px(200.0)));
        let c = curve_between(a, b);
        assert_eq!(c[0], point(50.0, 10.0), "it leaves a's right edge");
        assert_eq!(c[3], point(200.0, 200.0), "it lands on b's left edge");
        let back = curve_between(b, a);
        assert_eq!(
            back[0],
            point(200.0, 200.0),
            "and from b it leaves its left"
        );
        assert_eq!(back[3], point(50.0, 10.0));
        assert!(
            bezier_distance(&c, bezier(&c, 0.5)) < 0.5,
            "a point on the curve is at no distance from it"
        );
        assert!(bezier_distance(&c, point(0.0, 300.0)) > 50.0);
    }

    #[test]
    fn the_distance_to_a_wire_is_measured_along_it() {
        let a = point(0.0, 0.0);
        let b = point(100.0, 0.0);
        assert_eq!(segment_distance(a, b, point(50.0, 4.0)), 4.0);
        assert_eq!(
            segment_distance(a, b, point(-10.0, 0.0)),
            10.0,
            "past the end it is the distance to the end"
        );
        assert_eq!(
            segment_distance(a, a, point(3.0, 4.0)),
            5.0,
            "a degenerate segment is a point"
        );
    }

    #[test]
    fn the_nearest_wire_wins_a_click() {
        let straight = Noodle {
            source: NodeId(1),
            index: 0,
            dest: NodeId(2),
            points: [
                point(0.0, 0.0),
                point(10.0, 0.0),
                point(90.0, 0.0),
                point(100.0, 0.0),
            ],
            dest_bounds: Bounds::new(point(px(100.0), px(0.0)), size(px(10.0), px(10.0))),
        };
        let lower = Noodle {
            source: NodeId(3),
            index: 1,
            points: [
                point(0.0, 10.0),
                point(10.0, 10.0),
                point(90.0, 10.0),
                point(100.0, 10.0),
            ],
            ..straight
        };
        let wires = [straight, lower];
        assert_eq!(
            connection_at(&wires, point(50.0, 1.0)),
            Some((NodeId(1), 0)),
            "one point from the first wire"
        );
        assert_eq!(
            connection_at(&wires, point(50.0, 8.0)),
            Some((NodeId(3), 1)),
            "two points from the second: it wins"
        );
        assert_eq!(
            connection_at(&wires, point(50.0, 50.0)),
            None,
            "far from both"
        );
    }

    // --- the layer, in a real window ---------------------------------------

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// The prototype layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<ProtoEditorState>>,
        focus: FocusHandle,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            // A size of its own, so the layer's bounds are the ones the test
            // says they are and the camera can be set to match.
            div().w(px(WINDOW.0)).h(px(WINDOW.1)).child(
                ProtoEditorLayer::new(self.session.clone(), self.focus.clone(), self.state.clone())
                    .element(),
            )
        }
    }

    /// The layer, drawn in a window of its own.
    fn open_layer(
        cx: &mut TestAppContext,
        session: Rc<RefCell<Session>>,
    ) -> (Rc<RefCell<ProtoEditorState>>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(ProtoEditorState::default()));
        let (view, window) = crate::engine::ui::test_window(cx, {
            let session = session.clone();
            let state = state.clone();
            move |_, cx| LayerView {
                session,
                state,
                focus: cx.focus_handle(),
            }
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        (state, window)
    }

    /// The handle centre of `id`, from the layer's own maths.
    fn handle_of(
        session: &Rc<RefCell<Session>>,
        state: &Rc<RefCell<ProtoEditorState>>,
        id: NodeId,
    ) -> GPoint<f32> {
        let doc = doc_of(session);
        let (view, _) = camera(session);
        let viewport = state.borrow().viewport;
        handles(&doc, &view, viewport, &[id])
            .into_iter()
            .find(|(i, _)| *i == id)
            .map(|(_, c)| c)
            .expect("a handle")
    }

    /// The middle of the first wire on `page`, in window points.
    fn wire_midpoint(
        session: &Rc<RefCell<Session>>,
        state: &Rc<RefCell<ProtoEditorState>>,
        page: NodeId,
    ) -> GPoint<f32> {
        let doc = doc_of(session);
        let (view, _) = camera(session);
        let viewport = state.borrow().viewport;
        let wires = noodles(&doc, page, &view, viewport);
        assert_eq!(wires.len(), 1, "one wire to click");
        bezier(&wires[0].points, 0.5)
    }

    /// The interactions of `id`.
    fn interactions_of(session: &Rc<RefCell<Session>>, id: NodeId) -> Vec<Interaction> {
        let doc = doc_of(session);
        doc.node(id)
            .map(|n| n.interactions.clone())
            .unwrap_or_default()
    }

    #[gpui::test]
    fn the_layer_fills_the_window(cx: &mut TestAppContext) {
        let (session, _page, _a, _b) = session_with_frames();
        let (state, window) = open_layer(cx, session);
        let bounds = window
            .debug_bounds("proto-editor-layer")
            .expect("the prototype layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            WINDOW,
            "the layer fills the window it is drawn in"
        );
        assert_eq!(
            state.borrow().viewport,
            Viewport::new(bounds),
            "and it knows where the canvas is, so it can draw on it"
        );
    }

    #[gpui::test]
    fn a_wire_dragged_from_a_handle_makes_a_navigate_interaction(cx: &mut TestAppContext) {
        let (session, _page, a, b) = session_with_frames();
        select(&session, &[a]);
        let (state, window) = open_layer(cx, session.clone());
        let handle = handle_of(&session, &state, a);
        window.simulate_mouse_down(
            point(px(handle.x), px(handle.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        // B is at page x 200..300, y 0..100: (850, 500) is its middle.
        window.simulate_mouse_move(
            point(px(850.0), px(500.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(850.0), px(500.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        let interactions = interactions_of(&session, a);
        assert_eq!(interactions.len(), 1, "the drag made a link");
        assert!(
            matches!(
                interactions[0].actions.as_slice(),
                [Action::Navigate { dest, .. }] if *dest == b
            ),
            "a Navigate to the frame under the pointer: {:?}",
            interactions[0].actions
        );
        assert_eq!(state.borrow().open, Some((a, 0)), "and its editor opens");
    }

    #[gpui::test]
    fn a_wire_dragged_to_a_sibling_variant_changes_to_it(cx: &mut TestAppContext) {
        let (session, _set, _default, hover, inner) = session_with_variants();
        select(&session, &[inner]);
        let (state, window) = open_layer(cx, session.clone());
        let handle = handle_of(&session, &state, inner);
        window.simulate_mouse_down(
            point(px(handle.x), px(handle.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        // The hover variant is at page (100..200, 0..100): (750, 500) is in it.
        window.simulate_mouse_move(
            point(px(750.0), px(500.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(750.0), px(500.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        let interactions = interactions_of(&session, inner);
        assert_eq!(interactions.len(), 1);
        assert!(
            matches!(
                interactions[0].actions.as_slice(),
                [Action::ChangeTo { dest }] if *dest == hover
            ),
            "a Change to the sibling variant: {:?}",
            interactions[0].actions
        );
    }

    #[gpui::test]
    fn a_wire_dragged_to_nowhere_makes_nothing(cx: &mut TestAppContext) {
        let (session, _page, a, _b) = session_with_frames();
        select(&session, &[a]);
        let (state, window) = open_layer(cx, session.clone());
        let handle = handle_of(&session, &state, a);
        window.simulate_mouse_down(
            point(px(handle.x), px(handle.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_move(
            point(px(50.0), px(50.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(50.0), px(50.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        assert!(
            interactions_of(&session, a).is_empty(),
            "a wire let go over nothing makes no interaction"
        );
        assert_eq!(state.borrow().open, None);
    }

    #[gpui::test]
    fn a_click_on_a_wire_selects_and_opens_it(cx: &mut TestAppContext) {
        let (session, page, a, b) = session_with_frames();
        session
            .borrow_mut()
            .execute("proto.interaction.add", &json!({ "ids": [a], "dest": b }))
            .expect("an interaction");
        let (state, window) = open_layer(cx, session.clone());
        let at = wire_midpoint(&session, &state, page);
        window.simulate_mouse_down(
            point(px(at.x), px(at.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(at.x), px(at.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        {
            let session = session.borrow();
            let ds = session.ds().expect("a document");
            assert_eq!(ds.selection, vec![a], "the wire's layer is selected");
        }
        assert_eq!(
            state.borrow().open,
            Some((a, 0)),
            "and its interaction is open"
        );
    }

    #[gpui::test]
    fn a_secondary_click_on_a_wire_removes_it(cx: &mut TestAppContext) {
        let (session, page, a, b) = session_with_frames();
        session
            .borrow_mut()
            .execute("proto.interaction.add", &json!({ "ids": [a], "dest": b }))
            .expect("an interaction");
        let (state, window) = open_layer(cx, session.clone());
        let at = wire_midpoint(&session, &state, page);
        window.simulate_mouse_down(
            point(px(at.x), px(at.y)),
            MouseButton::Right,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(at.x), px(at.y)),
            MouseButton::Right,
            Modifiers::none(),
        );
        assert!(
            interactions_of(&session, a).is_empty(),
            "the secondary click removed the interaction"
        );
        assert_eq!(state.borrow().open, None);
    }

    #[gpui::test]
    fn a_click_on_empty_canvas_closes_the_open_editor(cx: &mut TestAppContext) {
        let (session, page, a, b) = session_with_frames();
        session
            .borrow_mut()
            .execute("proto.interaction.add", &json!({ "ids": [a], "dest": b }))
            .expect("an interaction");
        let (state, window) = open_layer(cx, session.clone());
        let at = wire_midpoint(&session, &state, page);
        window.simulate_mouse_down(
            point(px(at.x), px(at.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(at.x), px(at.y)),
            MouseButton::Left,
            Modifiers::none(),
        );
        assert_eq!(state.borrow().open, Some((a, 0)));
        // Far from every layer and wire.
        window.simulate_mouse_down(
            point(px(50.0), px(50.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        window.simulate_mouse_up(
            point(px(50.0), px(50.0)),
            MouseButton::Left,
            Modifiers::none(),
        );
        assert_eq!(state.borrow().open, None, "the editor closed");
    }
}
