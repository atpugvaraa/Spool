//! The "+" under a selected variant of a component set: it adds a copy of the variant beside it
//! (`component.addVariant {beside}`), named after its first value with " copy", selects it and
//! opens that value for typing in the Design panel's Current variant section.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/variant_add.rs`, which is the
//! specification: the same 16 point rounded square in the component colour with a white plus,
//! the same 31 points below the selection, the same command with `beside: true`, and the same
//! `(variant, focused)` value-edit state afterwards.
//!
//! # The model
//!
//! [`target`] decides whether the button shows at all: exactly one layer selected, and it is a
//! component variant (a component that belongs to a variant set). [`place`] puts the button
//! under the selection's middle and hides it when it would fall outside the canvas. The gate
//! around both is the session's: no gesture in progress, no text edit, an editable file.
//!
//! # The commands
//!
//! The click goes through the engine:
//!
//! | command | params |
//! |---|---|
//! | `component.addVariant` | `id` of the variant, `beside: true` |
//!
//! The command selects the copy; this layer then opens its value in the panel by setting
//! [`VariantAddState::variant_value_edit`].
//!
//! # Mounting
//!
//! [`VariantAddLayer`] is an absolute overlay inside the canvas, like the widget bar: the canvas
//! owns one [`VariantAddState`] and mounts
//! `variant_add::VariantAddLayer::new(self.session.clone(), self.variant_add_state.clone()).element()`.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::components::variant_set;
use figcraft_engine::Session;
use gpui::{
    div, point, px, rgb, AnyElement, CursorStyle, Div, InteractiveElement, IntoElement,
    ParentElement, Point as GPoint, Stateful, StatefulInteractiveElement, Styled,
};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The button's side, in logical pixels.
const SIZE: f32 = 16.0;

/// The button's corner radius.
const RADIUS: f32 = 4.0;

/// How far below the selection the button's top is: under the "W × H" label (9 below the
/// selection, 18 high), with 4 between them.
const BELOW: f32 = 31.0;

/// The plus's line width and half its arm length.
const LINE: f32 = 2.0;
const ARM: f32 = 4.0;

/// The component colour, and a shade darker under the pointer.
const COMPONENT_HEX: u32 = 0x9747ff;
const HOVER_HEX: u32 = 0x853ee0;

/// The plus's ink.
const INK_HEX: u32 = 0xffffff;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// A rectangle in window pixels, from two corners.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    /// Its top-left.
    pub min: GPoint<f32>,
    /// Its bottom-right.
    pub max: GPoint<f32>,
}

impl Area {
    /// A rectangle from two corners, in either order.
    pub fn new(a: GPoint<f32>, b: GPoint<f32>) -> Self {
        Self {
            min: point(a.x.min(b.x), a.y.min(b.y)),
            max: point(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    /// Its middle.
    pub fn center(self) -> GPoint<f32> {
        point(
            (self.min.x + self.max.x) / 2.0,
            (self.min.y + self.max.y) / 2.0,
        )
    }

    /// Whether `p` is inside it, edges included.
    pub fn contains(self, p: GPoint<f32>) -> bool {
        p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y
    }
}

/// The variant the button is for: the only selected layer, when it is a component variant.
pub fn target(doc: &Document, selection: &[NodeId]) -> Option<NodeId> {
    let [variant] = selection else {
        return None;
    };
    let variant = *variant;
    let component = doc
        .node(variant)
        .is_some_and(|n| matches!(n.kind, NodeKind::Component { .. }));
    (component && variant_set(doc, variant).is_some()).then_some(variant)
}

/// Where the button's top-left goes, or `None` when its middle would be off the canvas (the
/// button would float over the rest of the window).
pub fn place(selection: Area, canvas: Area) -> Option<GPoint<f32>> {
    let at = point(selection.center().x, selection.max.y + BELOW + SIZE / 2.0);
    if !canvas.contains(at) {
        return None;
    }
    Some(point(at.x - SIZE / 2.0, at.y - SIZE / 2.0))
}

/// `component.addVariant`'s params for variant `variant`: a copy beside it.
pub fn params(variant: NodeId) -> Value {
    json!({ "id": variant, "beside": true })
}

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// What the layer remembers between frames: the variant value opened for typing, and whether
/// its field has the focus.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VariantAddState {
    /// The variant whose value the Design panel shows as an open field, and whether it is
    /// focused.
    pub variant_value_edit: Option<(NodeId, bool)>,
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

/// Run `component.addVariant` beside `variant`; the copy's id.
fn add(session: &Rc<RefCell<Session>>, variant: NodeId) -> Option<NodeId> {
    let mut session = session.borrow_mut();
    match session.execute("component.addVariant", &params(variant)) {
        Ok(result) => result["id"].as_u64().map(NodeId),
        Err(error) => {
            eprintln!("spool_engine_command_failed id=component.addVariant error={error}");
            None
        }
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the layer reads from the session in one go.
struct Read {
    /// The selected variant.
    variant: NodeId,
    /// Its rectangle on screen.
    selection: Area,
    /// The canvas.
    canvas: Area,
}

/// The session's state, read once. `None` when the button does not show.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    if session.tool.busy() || session.active_read_only().is_some() {
        return None;
    }
    let ds = session.ds().ok()?;
    if ds.text_edit.is_some() {
        return None;
    }
    let variant = target(&ds.doc, &ds.selection)?;
    let bounds = ds.doc.world_bounds(variant)?;
    let at = |x: f64, y: f64| {
        let (x, y) = ds.view.page_to_screen(x, y);
        point(x as f32, y as f32)
    };
    Some(Read {
        variant,
        selection: Area::new(at(bounds.x0, bounds.y0), at(bounds.x1, bounds.y1)),
        canvas: Area::new(point(0.0, 0.0), point(ds.view.vw as f32, ds.view.vh as f32)),
    })
}

/// The variant-add layer: the "+" floating under the selected variant.
pub struct VariantAddLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The value edit the button opens.
    state: Rc<RefCell<VariantAddState>>,
}

impl VariantAddLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, state: Rc<RefCell<VariantAddState>>) -> Self {
        Self { session, state }
    }

    /// The layer's element: the button, when there is one to show.
    pub fn element(self) -> AnyElement {
        self.clear_stale_edit();
        match read(&self.session).and_then(|read| {
            let at = place(read.selection, read.canvas)?;
            Some((read.variant, at))
        }) {
            Some((variant, at)) => self.button(variant, at).into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// The value field of a variant added here is for that variant while it is selected.
    fn clear_stale_edit(&self) {
        let Some((variant, _)) = self.state.borrow().variant_value_edit else {
            return;
        };
        if !self.selection_is(variant) {
            self.state.borrow_mut().variant_value_edit = None;
        }
    }

    /// Whether `variant` is the only selected layer.
    fn selection_is(&self, variant: NodeId) -> bool {
        let session = self.session.borrow();
        session
            .ds()
            .ok()
            .is_some_and(|ds| ds.selection.len() == 1 && ds.selection[0] == variant)
    }

    /// The button: a rounded square in the component colour, a white plus in it.
    fn button(&self, variant: NodeId, at: GPoint<f32>) -> Stateful<Div> {
        let session = Rc::clone(&self.session);
        let state = Rc::clone(&self.state);
        let ink = || rgb(INK_HEX);
        div()
            .id("variant-add")
            .debug_selector(|| "variant-add".to_string())
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(SIZE))
            .h(px(SIZE))
            .rounded(px(RADIUS))
            .bg(rgb(COMPONENT_HEX))
            .hover(|style| style.bg(rgb(HOVER_HEX)))
            .cursor(CursorStyle::PointingHand)
            .on_click(move |_, _, cx| {
                if let Some(copy) = add(&session, variant) {
                    state.borrow_mut().variant_value_edit = Some((copy, false));
                }
                cx.stop_propagation();
            })
            .child(
                div()
                    .absolute()
                    .left(px((SIZE - ARM * 2.0) / 2.0))
                    .top(px((SIZE - LINE) / 2.0))
                    .w(px(ARM * 2.0))
                    .h(px(LINE))
                    .bg(ink()),
            )
            .child(
                div()
                    .absolute()
                    .left(px((SIZE - LINE) / 2.0))
                    .top(px((SIZE - ARM * 2.0) / 2.0))
                    .w(px(LINE))
                    .h(px(ARM * 2.0))
                    .bg(ink()),
            )
    }
}

