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

use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::board::{
    edit_text, is_board, mind_child_sides, mind_fold, mind_folded_nodes, mind_sibling,
    owner_of_text, MindFold,
};
use figcraft_engine::{Session, ToolId};
use figcraft_geom::Rect;
use gpui::{point, px, size, Bounds, Pixels, Point};
use serde_json::json;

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
            point(px(f32::from(c.x) - f32::from(s.width) * 0.5), px(f32::from(c.y) - f32::from(s.height) * 0.5)),
            s,
        )
    }
}

/// Add a child or sibling to `node` and start typing in it: what a click on a "+" does.
/// Returns whether the command ran.
pub fn add(session: &mut Session, node: NodeId, adds: Adds) -> bool {
    if session.execute("board.mindMapAdd", &adds.params(node)).is_err() {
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
