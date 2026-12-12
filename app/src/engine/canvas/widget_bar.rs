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

use figcraft_doc::{Document, NodeId};
use figcraft_engine::widgets::{MenuItem, MenuKind, menu_of};
use gpui::{Point as GPoint, point};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// The bar's height.
pub const HEIGHT: f32 = 40.0;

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
pub fn width(item: &MenuItem, measure: &dyn Fn(&str) -> f32) -> f32 {
    match item.kind {
        MenuKind::Color => item.options.len() as f32 * (SWATCH + GAP),
        _ => measure(&item.label) + PAD * 2.0 + GAP,
    }
}

/// Every item's width, in order.
pub fn widths(menu: &[MenuItem], measure: &dyn Fn(&str) -> f32) -> Vec<f32> {
    menu.iter().map(|m| width(m, measure)).collect()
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
