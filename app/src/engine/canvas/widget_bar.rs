//! The small bar floating over a selected plugin widget that has a property menu: its actions and
//! toggles as buttons, its colour choices as swatches. Each calls `widget.menu`; the labels are the
//! plugin's own.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/widget_bar.rs`, which is the specification:
//! the same items, the same widths, the same placement above (or below) the selection, the same
//! command each item sends.
//!
//! # The model
//!
//! [`target`] decides whether the bar shows at all: one widget selected, no text or vector edit,
//! no gesture in progress, an editable file, and a menu to show. [`widths`] measures the items,
//! [`size`] the bar, and [`place`] puts it above the selection with a 14px offset, else below it,
//! clamped to the canvas with an 8px margin.
//!
//! # The commands
//!
//! Every click goes through the engine's `widget.menu` command:
//!
//! | item | value |
//! |---|---|
//! | action | `null` |
//! | toggle | the new state (`!checked`) |
//! | colour | the clicked hex, when it is not the current one |
//!
//! # Drawing
//!
//! [`WidgetBarLayer`] is an absolute layer inside the canvas: a panel with a border and a shadow,
//! the items laid out left to right with a divider between each two.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::widgets::{menu_of, MenuItem, MenuKind};
use figcraft_engine::Session;
use gpui::prelude::FluentBuilder;
use gpui::{
    div, point, px, rgb, rgba, AnyElement, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, Point as GPoint, SharedString, StatefulInteractiveElement, Styled, TextRun,
    Window,
};
use serde_json::{json, Value};

use crate::theme;

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// The bar's height.
pub const HEIGHT: f32 = 40.0;

/// A text button's height.
const CELL: f32 = 28.0;

/// A colour swatch's size.
const SWATCH: f32 = 20.0;

/// The gap after each item, and between two swatches.
const GAP: f32 = 4.0;

/// A text button's padding on each side.
const PAD: f32 = 8.0;

/// What a divider between two items takes.
const DIVIDER: f32 = 8.0;

/// How far the bar sits from the selection, above or below it.
const OFFSET: f32 = 14.0;

/// The margin kept from the canvas's edges.
const MARGIN: f32 = 8.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The session conditions the bar needs, besides the selection.
///
/// A struct rather than parameters so a caller names each one at the call site.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// A gesture is in progress.
    pub busy: bool,
    /// The open file cannot be edited.
    pub read_only: bool,
    /// Text or a vector is being edited.
    pub editing: bool,
}

impl Gate {
    /// Whether the bar may show: nothing busy, editable, nothing being edited.
    pub fn open(self) -> bool {
        !self.busy && !self.read_only && !self.editing
    }
}

/// The widget the bar is for, and its menu.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// The selected widget.
    pub widget: NodeId,
    /// Its property menu; never empty.
    pub menu: Vec<MenuItem>,
}

/// The bar's target: exactly one widget selected, the gate open, and a menu to show.
pub fn target(doc: &Document, selection: &[NodeId], gate: Gate) -> Option<Target> {
    if !gate.open() {
        return None;
    }
    let [widget] = selection else {
        return None;
    };
    let menu = menu_of(doc, *widget);
    if menu.is_empty() {
        return None;
    }
    Some(Target {
        widget: *widget,
        menu,
    })
}

/// What one item takes across the bar, its trailing gap included.
///
/// A colour item is its swatches; a text item is its label, measured by `measure`, and its
/// padding.
pub fn width(item: &MenuItem, mut measure: impl FnMut(&str) -> f32) -> f32 {
    match item.kind {
        MenuKind::Color => item.options.len() as f32 * (SWATCH + GAP),
        _ => measure(&item.label) + PAD * 2.0 + GAP,
    }
}

/// Every item's width, in order.
pub fn widths(menu: &[MenuItem], mut measure: impl FnMut(&str) -> f32) -> Vec<f32> {
    menu.iter().map(|m| width(m, &mut measure)).collect()
}

/// The bar's size: the padding, the items, a divider between each two, and 4 points of slack.
pub fn size(widths: &[f32]) -> (f32, f32) {
    let dividers = DIVIDER * widths.len().saturating_sub(1) as f32;
    (
        PAD + widths.iter().sum::<f32>() + dividers + PAD - GAP + 4.0,
        HEIGHT,
    )
}

/// A rectangle in window pixels.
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

    /// Its width.
    pub fn width(self) -> f32 {
        self.max.x - self.min.x
    }

    /// Its height.
    pub fn height(self) -> f32 {
        self.max.y - self.min.y
    }

    /// Whether the two overlap at all.
    pub fn intersects(self, other: Self) -> bool {
        self.min.x <= other.max.x
            && other.min.x <= self.max.x
            && self.min.y <= other.max.y
            && other.min.y <= self.max.y
    }
}

/// Where the bar goes: centred over the selection, above it with a 14px offset when it fits,
/// else below it, clamped to the canvas with an 8px margin.
pub fn place(sel: Area, size: (f32, f32), canvas: Area) -> GPoint<f32> {
    // The clamp's high end can fall below its low end on a canvas smaller than the bar; keep the
    // low end then.
    let x_lo = canvas.min.x + MARGIN;
    let x_hi = (canvas.max.x - MARGIN - size.0).max(x_lo);
    let x = (sel.min.x + (sel.width() - size.0) / 2.0).clamp(x_lo, x_hi);
    let y_lo = canvas.min.y + MARGIN;
    let y_hi = (canvas.max.y - MARGIN - size.1).max(y_lo);
    let above = sel.min.y - OFFSET - size.1;
    let y = if above >= y_lo {
        above
    } else {
        sel.max.y + OFFSET
    };
    point(x, y.clamp(y_lo, y_hi))
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

/// The value a click on item `item` sends: `null` for an action, the new state for a toggle, and
/// nothing for a colour (each swatch sends its own; see [`colour`]).
pub fn command(item: &MenuItem) -> Option<Value> {
    match item.kind {
        MenuKind::Action => Some(Value::Null),
        MenuKind::Toggle => Some(json!(!item.checked)),
        MenuKind::Color => None,
    }
}

/// The value clicking swatch `hex` sends, unless it is already the current colour.
pub fn colour(item: &MenuItem, hex: &str) -> Option<Value> {
    (item.value.as_deref() != Some(hex)).then(|| json!(hex))
}

/// `widget.menu`'s params.
pub fn params(widget: NodeId, item: &str, value: Value) -> Value {
    json!({ "id": widget, "item": item, "value": value })
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The width of an 11 point semibold label, measured in the window's text system.
fn measure(window: &mut Window, text: &str) -> f32 {
    let mut font = window.text_style().font();
    font.weight = FontWeight::SEMIBOLD;
    let run = TextRun {
        len: text.len(),
        font,
        color: Hsla::from(rgb(theme::tokens_now().text)),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(11.0),
        &[run],
        None,
    );
    f32::from(line.width())
}

/// What the bar draws, read from the session in one go.
struct Read {
    /// The selected widget and its menu.
    target: Target,
    /// The selection's rectangle, in canvas coordinates.
    selection: Area,
    /// The canvas.
    canvas: Area,
}

/// The session's state, read once. `None` when the bar does not show.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    let gate = Gate {
        busy: session.tool.busy(),
        read_only: session.active_read_only().is_some(),
        editing: ds.text_edit.is_some() || ds.vector_edit.is_some(),
    };
    let target = target(&ds.doc, &ds.selection, gate)?;
    let bounds = ds.doc.world_bounds(target.widget)?;
    let at = |x: f64, y: f64| {
        let (x, y) = ds.view.page_to_screen(x, y);
        point(x as f32, y as f32)
    };
    Some(Read {
        selection: Area::new(at(bounds.x0, bounds.y0), at(bounds.x1, bounds.y1)),
        canvas: Area::new(point(0.0, 0.0), point(ds.view.vw as f32, ds.view.vh as f32)),
        target,
    })
}

/// The widget bar layer: the bar floating over the selected widget.
pub struct WidgetBarLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
}

impl WidgetBarLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self { session }
    }

    /// The layer's element: the bar, when there is one to show.
    pub fn element(self, window: &mut Window) -> impl IntoElement {
        match read(&self.session) {
            Some(read) if read.selection.intersects(read.canvas) => self.bar(window, read),
            _ => div(),
        }
    }

    /// The bar: a shadow, the panel, and its items.
    fn bar(&self, window: &mut Window, read: Read) -> Div {
        let item_widths = widths(&read.target.menu, |label| measure(window, label));
        let bar_size = size(&item_widths);
        let at = place(read.selection, bar_size, read.canvas);
        let session = Rc::clone(&self.session);
        let widget = read.target.widget;
        let mut items: Vec<AnyElement> = Vec::new();
        for (i, (item, w)) in read.target.menu.iter().zip(&item_widths).enumerate() {
            if i > 0 {
                items.push(divider());
            }
            items.push(match item.kind {
                MenuKind::Color => swatches(widget, item, *w, &session),
                _ => button(widget, item, *w, &session),
            });
        }
        div()
            .absolute()
            .left(px(at.x))
            .top(px(at.y))
            .w(px(bar_size.0))
            .h(px(bar_size.1))
            .child(
                div()
                    .absolute()
                    .left(px(-2.0))
                    .top(px(1.0))
                    .w(px(bar_size.0 + 4.0))
                    .h(px(bar_size.1 + 2.0))
                    .rounded(px(8.0))
                    .bg(rgba(0x00000012)),
            )
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .px(px(PAD))
                    .bg(rgb(theme::tokens_now().field))
                    .border_1()
                    .border_color(rgb(theme::tokens_now().border))
                    .rounded(px(6.0))
                    .children(items),
            )
    }
}

/// The line between two items.
fn divider() -> AnyElement {
    div()
        .w(px(DIVIDER))
        .h(px(16.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(1.0))
                .h(px(16.0))
                .bg(rgb(theme::tokens_now().border)),
        )
        .into_any_element()
}

/// A text item: an action or a toggle, drawn as a button.
fn button(
    widget: NodeId,
    item: &MenuItem,
    width: f32,
    session: &Rc<RefCell<Session>>,
) -> AnyElement {
    let on = item.kind == MenuKind::Toggle && item.checked;
    let value = command(item);
    let session = Rc::clone(session);
    let name = item.item.clone();
    let label = item.label.clone();
    div()
        .id(SharedString::from(format!("widget-cell-{name}")))
        .h(px(CELL))
        .w(px(width - GAP))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .when(on, |button| button.bg(rgb(theme::tokens_now().accent)))
        .when(!on, |button| {
            button.hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        })
        .on_click(move |_event, _window, _cx| {
            if let Some(value) = value.clone() {
                run(&session, widget, &name, value);
            }
        })
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if on {
                    theme::tokens_now().bg
                } else {
                    theme::tokens_now().text
                }))
                .child(SharedString::from(label)),
        )
        .into_any_element()
}

/// A colour item: one swatch per option, the current one ringed.
fn swatches(
    widget: NodeId,
    item: &MenuItem,
    width: f32,
    session: &Rc<RefCell<Session>>,
) -> AnyElement {
    let mut row = div()
        .h(px(CELL))
        .w(px(width))
        .flex_none()
        .flex()
        .items_center();
    for hex in &item.options {
        let on = item.value.as_deref() == Some(hex.as_str());
        let value = colour(item, hex);
        let session = Rc::clone(session);
        let name = item.item.clone();
        let hex = hex.clone();
        let swatch = div().w(px(SWATCH)).h(px(SWATCH)).rounded(px(5.0));
        let swatch = match hex_colour(&hex) {
            Some(ink) => swatch.bg(ink),
            None => swatch,
        };
        row = row.child(
            div()
                .id(SharedString::from(format!("widget-swatch-{name}-{hex}")))
                .w(px(SWATCH + GAP))
                .h(px(CELL))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor_pointer()
                .when(on, |ring| {
                    ring.border_1().border_color(rgb(theme::tokens_now().text))
                })
                .when(!on, |ring| {
                    ring.hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                })
                .on_click(move |_event, _window, _cx| {
                    if let Some(value) = value.clone() {
                        run(&session, widget, &name, value);
                    }
                })
                .child(swatch),
        );
    }
    row.into_any_element()
}

/// A CSS hex colour: `#rgb`, `#rrggbb` or `#rrggbbaa`.
fn hex_colour(hex: &str) -> Option<Hsla> {
    let hex = hex.strip_prefix('#').unwrap_or(hex);
    let expanded: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        _ => hex.to_owned(),
    };
    let bytes = expanded.as_bytes();
    if !bytes.is_ascii() || (bytes.len() != 6 && bytes.len() != 8) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&expanded[i..i + 2], 16).ok();
    let (r, g, b) = (byte(0)?, byte(2)?, byte(4)?);
    let a = if bytes.len() == 8 { byte(6)? } else { 255 };
    Some(Hsla::from(rgba(
        u32::from(r) << 24 | u32::from(g) << 16 | u32::from(b) << 8 | u32::from(a),
    )))
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, widget: NodeId, item: &str, value: Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute("widget.menu", &params(widget, item, value)) {
        eprintln!("spool_engine_command_failed id=widget.menu error={error}");
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A rectangle from two corners.
    fn area(x0: f32, y0: f32, x1: f32, y1: f32) -> Area {
        Area::new(point(x0, y0), point(x1, y1))
    }

    /// An action item.
    fn action(label: &str) -> MenuItem {
        MenuItem {
            item: label.to_lowercase(),
            label: label.to_owned(),
            ..Default::default()
        }
    }

    /// A toggle item.
    fn toggle(label: &str, checked: bool) -> MenuItem {
        MenuItem {
            item: label.to_lowercase(),
            label: label.to_owned(),
            kind: MenuKind::Toggle,
            checked,
            ..Default::default()
        }
    }

    /// A colour item with `hexes` as its options and `current` as its value.
    fn colours(hexes: &[&str], current: Option<&str>) -> MenuItem {
        MenuItem {
            item: "colour".to_owned(),
            label: "Colour".to_owned(),
            kind: MenuKind::Color,
            options: hexes.iter().map(|h| (*h).to_owned()).collect(),
            value: current.map(str::to_owned),
            ..Default::default()
        }
    }

    // --- widths ------------------------------------------------------------

    #[test]
    fn a_text_item_is_its_label_plus_padding_and_a_colour_item_its_swatches() {
        let measure = |label: &str| label.len() as f32 * 6.0;
        assert_eq!(
            width(&action("Reset"), &measure),
            5.0 * 6.0 + PAD * 2.0 + GAP,
            "a text item is measured, padded on both sides, and gapped"
        );
        assert_eq!(
            width(&colours(&["#000", "#fff"], None), &measure),
            2.0 * (SWATCH + GAP),
            "a colour item is one swatch and gap per option"
        );
    }

    #[test]
    fn the_bar_is_its_padding_the_items_and_a_divider_between_each_two() {
        let widths = [10.0, 20.0, 30.0];
        let (w, h) = size(&widths);
        assert_eq!(h, HEIGHT);
        assert_eq!(
            w,
            PAD + 60.0 + 2.0 * DIVIDER + PAD - GAP + 4.0,
            "the padding, the items, two dividers and the slack"
        );
        let (single, _) = size(&[10.0]);
        assert_eq!(
            single,
            PAD + 10.0 + PAD - GAP + 4.0,
            "no divider for one item"
        );
    }

    // --- placement ---------------------------------------------------------

    #[test]
    fn the_bar_sits_above_the_selection_when_it_fits() {
        let canvas = area(0.0, 0.0, 1200.0, 900.0);
        let sel = area(500.0, 400.0, 600.0, 500.0);
        let at = place(sel, (100.0, HEIGHT), canvas);
        assert_eq!(at.y, 400.0 - OFFSET - HEIGHT, "above, with the offset");
        assert_eq!(at.x, 500.0, "centred over the selection");
    }

    #[test]
    fn the_bar_sits_below_the_selection_when_above_is_out_of_reach() {
        let canvas = area(0.0, 0.0, 1200.0, 900.0);
        let sel = area(500.0, 4.0, 600.0, 120.0);
        let at = place(sel, (100.0, HEIGHT), canvas);
        assert_eq!(at.y, 120.0 + OFFSET, "below, with the offset");
    }

    #[test]
    fn the_bar_keeps_an_eight_point_margin() {
        let canvas = area(0.0, 0.0, 300.0, 200.0);
        // No room above, and below runs past the canvas's bottom.
        let sel = area(0.0, 0.0, 40.0, 190.0);
        let at = place(sel, (100.0, HEIGHT), canvas);
        assert_eq!(at.x, MARGIN, "clamped to the left margin");
        assert_eq!(
            at.y,
            200.0 - MARGIN - HEIGHT,
            "clamped to the bottom margin"
        );
        // A selection at the right edge.
        let sel = area(280.0, 400.0, 300.0, 500.0);
        let at = place(sel, (100.0, HEIGHT), canvas);
        assert_eq!(at.x, 300.0 - MARGIN - 100.0, "clamped to the right margin");
    }

    #[test]
    fn a_selection_off_the_canvas_does_not_intersect_it() {
        let canvas = area(0.0, 0.0, 300.0, 200.0);
        assert!(area(10.0, 10.0, 20.0, 20.0).intersects(canvas));
        assert!(!area(310.0, 10.0, 400.0, 20.0).intersects(canvas));
        assert!(!area(10.0, 210.0, 20.0, 300.0).intersects(canvas));
    }

    // --- commands ----------------------------------------------------------

    #[test]
    fn each_entry_kind_sends_its_own_value() {
        assert_eq!(
            command(&action("Reset")),
            Some(Value::Null),
            "an action sends null"
        );
        assert_eq!(
            command(&toggle("Bold", false)),
            Some(json!(true)),
            "a toggle sends its new state"
        );
        assert_eq!(command(&toggle("Bold", true)), Some(json!(false)));
        assert_eq!(
            command(&colours(&["#fff"], Some("#fff"))),
            None,
            "a colour is chosen per swatch"
        );
    }

    #[test]
    fn a_colour_sends_its_hex_unless_it_is_the_current_one() {
        let item = colours(&["#fff", "#000"], Some("#fff"));
        assert_eq!(colour(&item, "#000"), Some(json!("#000")));
        assert_eq!(
            colour(&item, "#fff"),
            None,
            "the current colour is not sent again"
        );
    }

    #[test]
    fn the_params_name_the_widget_the_item_and_the_value() {
        let widget = NodeId(3);
        let p = params(widget, "reset", Value::Null);
        assert_eq!(p["id"], json!(widget));
        assert_eq!(p["item"], json!("reset"));
        assert_eq!(p["value"], Value::Null);
    }

    // --- colours -----------------------------------------------------------

    #[test]
    fn hex_colours_are_read_in_every_css_form() {
        assert_eq!(hex_colour("#fff"), hex_colour("#ffffff"));
        assert_eq!(
            hex_colour("#ff0000"),
            Some(Hsla::from(rgba(0xff0000ff))),
            "six digits are opaque"
        );
        assert_eq!(
            hex_colour("#00ff0080"),
            Some(Hsla::from(rgba(0x00ff0080))),
            "eight digits keep their alpha"
        );
        assert_eq!(hex_colour("nope"), None);
        assert_eq!(hex_colour("#12345"), None);
    }
}
