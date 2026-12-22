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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{Context, Modifiers, MouseButton, Render, TestAppContext, VisualTestContext};

    /// Three 24 × 24 icon variants (`name=globe`, `card`, `box`) in a set, the last one selected,
    /// in a 1200 × 900 view whose origin is the page's origin at the window's centre.
    fn session_with_variants() -> (Rc<RefCell<Session>>, Vec<NodeId>) {
        let doc = Document::new("Project");
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        let mut variants = Vec::new();
        {
            let mut session = session.borrow_mut();
            for (i, name) in ["globe", "card", "box"].iter().enumerate() {
                let frame = session
                    .execute(
                        "frame.create",
                        &json!({
                            "x": 100.0 + i as f64 * 44.0,
                            "y": 100.0,
                            "width": 24.0,
                            "height": 24.0,
                        }),
                    )
                    .expect("a frame")["id"]
                    .as_u64()
                    .expect("an id");
                session
                    .execute(
                        "node.set",
                        &json!({ "ids": [frame], "props": { "name": format!("name={name}") } }),
                    )
                    .expect("a name");
                let component = session
                    .execute("component.create", &json!({ "ids": [frame] }))
                    .expect("a component")["id"]
                    .as_u64()
                    .expect("an id");
                variants.push(NodeId(component));
            }
            session
                .execute("component.combineVariants", &json!({ "ids": &variants }))
                .expect("a set");
            session
                .execute("select.set", &json!({ "ids": [variants[2]] }))
                .expect("a selection");
            let ds = session.ds_mut().expect("a document");
            ds.view.vw = 1200.0;
            ds.view.vh = 900.0;
            ds.view.zoom = 1.0;
            ds.view.cx = 0.0;
            ds.view.cy = 0.0;
        }
        (session, variants)
    }

    // --- the model ---------------------------------------------------------

    #[test]
    fn only_a_single_selected_variant_has_the_button() {
        let (session, variants) = session_with_variants();
        let session = session.borrow();
        let ds = session.ds().expect("a document");
        assert_eq!(
            target(&ds.doc, &ds.selection),
            Some(variants[2]),
            "the selected variant is the target"
        );
        assert_eq!(
            target(&ds.doc, &[variants[0], variants[2]]),
            None,
            "two selected layers have no single variant"
        );
        let page = ds.page;
        assert_eq!(target(&ds.doc, &[page]), None, "a page is not a variant");
    }

    #[test]
    fn the_button_is_centred_under_the_selection_and_hidden_off_canvas() {
        let selection = Area::new(point(0.0, 0.0), point(100.0, 50.0));
        let canvas = Area::new(point(0.0, 0.0), point(1200.0, 900.0));
        let at = place(selection, canvas).expect("the button fits");
        assert_eq!(
            at,
            point(42.0, 81.0),
            "16 wide under the middle, 31 below the selection"
        );
        let canvas = Area::new(point(0.0, 0.0), point(1200.0, 80.0));
        assert_eq!(
            place(selection, canvas),
            None,
            "scrolled out of view, the button would float over the rest of the window"
        );
    }

    #[test]
    fn adding_beside_a_variant_names_it_in_the_params() {
        let params = params(NodeId(7));
        assert_eq!(params["id"], json!(7));
        assert_eq!(params["beside"], json!(true));
    }

    // --- the layer, in a real window ---------------------------------------

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// The layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<VariantAddState>>,
    }

    impl Render for LayerView {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            _cx: &mut Context<Self>,
        ) -> impl IntoElement {
            div()
                .w(px(WINDOW.0))
                .h(px(WINDOW.1))
                .child(VariantAddLayer::new(self.session.clone(), self.state.clone()).element())
        }
    }

    /// The layer, drawn in a window of its own.
    fn open_layer(
        cx: &mut TestAppContext,
        session: Rc<RefCell<Session>>,
    ) -> (Rc<RefCell<VariantAddState>>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(VariantAddState::default()));
        let (view, window) = crate::engine::ui::test_window(cx, {
            let session = session.clone();
            let state = state.clone();
            move |_, _| LayerView { session, state }
        });
        window.draw(
            point(px(0.0), px(0.0)),
            gpui::size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        (state, window)
    }

    #[gpui::test]
    fn the_plus_under_a_variant_adds_a_copy_beside_it_to_type_a_name_for(cx: &mut TestAppContext) {
        let (session, variants) = session_with_variants();
        let (state, window) = open_layer(cx, session.clone());
        let bounds = window
            .debug_bounds("variant-add")
            .expect("the button is laid out under the variant");
        // The last variant is at page (188, 100)-(212, 124): the page's origin sits at the
        // window's centre (600, 450), so on the window it is (788, 550)-(812, 574).
        assert_eq!(
            bounds.origin,
            point(px(792.0), px(605.0)),
            "the button is centred under the selection, 31 below it"
        );
        let at = point(px(800.0), px(613.0));
        window.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        window.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        window.run_until_parked();
        let (copy, name) = {
            let session = session.borrow();
            let ds = session.ds().expect("a document");
            assert_eq!(ds.selection.len(), 1, "the copy is the only selection");
            let copy = ds.selection[0];
            assert_ne!(copy, variants[2], "the copy is selected, not the original");
            let name = ds
                .doc
                .node(copy)
                .map(|n| n.name.clone())
                .unwrap_or_default();
            (copy, name)
        };
        assert_eq!(
            name, "name=box copy",
            "named after its first value with \" copy\""
        );
        assert_eq!(
            state.borrow().variant_value_edit,
            Some((copy, false)),
            "its value is open for typing"
        );
    }
}
