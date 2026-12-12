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
//! and [`Simple`] is a condition the builder can edit. The geometry of the
//! wires themselves is with the overlay.

use figcraft_doc::proto::{Action, Expr, ExprOp};
use figcraft_doc::{Document, NodeId, VariableType, VariableValue, Variables};
use figcraft_engine::cmd::proto_actions::start_value;
use figcraft_engine::ViewState;
use figcraft_geom::Point;
use gpui::{point, Point as GPoint};
use serde_json::{json, Value};

use super::canvas::{page_to_screen, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Radius of the "+" handle a selected layer shows, in logical pixels.
pub const HANDLE_R: f32 = 7.0;

/// How close the pointer must be to a wire to hit it, in logical pixels.
pub const HIT_PX: f32 = 5.0;

/// Indent of each level of actions inside a conditional block, in points.
pub const INDENT: f32 = 12.0;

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
                let siblings = doc.node(set).map(|n| n.children.clone()).unwrap_or_default();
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
            Some((
                *i,
                point(centre.x + HANDLE_R + 4.0, centre.y),
            ))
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
        Some(VariableType::Number) => &[
            Equals,
            NotEqual,
            Less,
            LessOrEqual,
            Greater,
            GreaterOrEqual,
        ],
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
