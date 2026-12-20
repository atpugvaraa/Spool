//! The stroke panel: the stroke rows, weight, alignment and settings.
//!
//! Ported from figcraft's `ui-egui/src/panels/right/stroke.rs`.
//!
//! # What this module owns
//!
//! 1. **The model.** [`StrokeModel`] reads the engine's [`Document`] and folds
//!    the selection's stroke settings into the values the panel shows. A
//!    selection either agrees on a value, disagrees about it ("Mixed"), or has
//!    nothing to read ("Unset").
//! 2. **The commands.** [`StrokeAction`] turns a change into the engine's own
//!    command spelling: `node.set` with the engine's stroke property names
//!    (`strokeWeight`, `strokeAlign`, `strokeJoin`, `dashes`, …), read out of
//!    the engine's command specs rather than guessed.
//! 3. **The panel state.** [`StrokePanelState`] holds which menu is open and
//!    what is being typed. It is presentation only and never reaches the
//!    document.
//! 4. **The drawing.** [`section`] draws the rows and asks the host to run the
//!    changes.
//!
//! # The engine is the authority
//!
//! Nothing here mutates the document. Every change is a command id and its
//! parameters, built once and executed by the surface that owns the engine.

use figcraft_doc::{Document, NodeId, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, StrokeProps};
use gpui::{div, prelude::*, px, rgb, Context, SharedString};
use serde_json::{Map, Value as JsonValue};
use std::cell::RefCell;
use std::rc::Rc;

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The stroke settings of a selection, folded across its layers.
///
/// Each setting folds on its own, so layers that differ in one setting still
/// show the others: a row compares only its own value, as figcraft's rows do.
#[derive(Clone, Debug, PartialEq)]
pub struct StrokeModel {
    /// The layers a change applies to.
    pub ids: Vec<NodeId>,
    /// The stroke weight.
    pub weight: Fold<f64>,
    /// Where the stroke sits relative to the shape edge.
    pub align: Fold<StrokeAlign>,
    /// Per-side weights `[top, right, bottom, left]`; `One(None)` is a uniform
    /// stroke, `One(Some(_))` individual sides.
    pub sides: Fold<Option<[f64; 4]>>,
    /// The cap of an open path's start.
    pub cap_start: Fold<StrokeCap>,
    /// The cap of an open path's end.
    pub cap_end: Fold<StrokeCap>,
    /// The join of the stroke's corners.
    pub join: Fold<StrokeJoin>,
    /// The miter limit as the angle below which joins bevel, in degrees.
    pub miter_angle: Fold<f64>,
    /// The dash pattern (`dash, gap, …`); empty is solid.
    pub dashes: Fold<Vec<f64>>,
    /// The cap of every dash; `None` takes the end point caps.
    pub dash_cap: Fold<Option<StrokeCap>>,
    /// Whether every selected layer takes per-side weights (rectangles and
    /// frames only).
    pub sides_available: bool,
    /// Whether every selected layer is an open path, where end points mean
    /// something.
    pub open_paths: bool,
}

impl StrokeModel {
    /// The stroke settings of a selection.
    ///
    /// A layer the document does not hold is skipped rather than read as a
    /// default, so a stale id cannot turn a one-layer selection into a
    /// disagreement.
    pub fn read(doc: &Document, ids: &[NodeId]) -> Self {
        let nodes: Vec<_> = ids.iter().filter_map(|id| doc.node(*id)).collect();
        let weight: Fold<f64> = nodes.iter().map(|n| Some(n.stroke.weight)).collect();
        let align: Fold<StrokeAlign> = nodes.iter().map(|n| Some(n.stroke.align)).collect();
        let sides: Fold<Option<[f64; 4]>> = nodes.iter().map(|n| Some(n.stroke.sides)).collect();
        let cap_start: Fold<StrokeCap> = nodes.iter().map(|n| Some(n.stroke.cap_start)).collect();
        let cap_end: Fold<StrokeCap> = nodes.iter().map(|n| Some(n.stroke.cap_end)).collect();
        let join: Fold<StrokeJoin> = nodes.iter().map(|n| Some(n.stroke.join)).collect();
        let miter_angle: Fold<f64> = nodes
            .iter()
            .map(|n| Some((n.stroke.miter_angle() * 100.0).round() / 100.0))
            .collect();
        let dashes: Fold<Vec<f64>> = nodes
            .iter()
            .map(|n| Some(n.stroke.dashes.clone()))
            .collect();
        let dash_cap: Fold<Option<StrokeCap>> =
            nodes.iter().map(|n| Some(n.stroke.dash_cap)).collect();
        Self {
            ids: ids.to_vec(),
            weight,
            align,
            sides,
            cap_start,
            cap_end,
            join,
            miter_angle,
            dashes,
            dash_cap,
            sides_available: !nodes.is_empty()
                && nodes
                    .iter()
                    .all(|n| matches!(n.kind, NodeKind::Rectangle | NodeKind::Frame)),
            open_paths: !nodes.is_empty()
                && nodes
                    .iter()
                    .all(|n| matches!(n.kind, NodeKind::Line | NodeKind::Vector { .. })),
        }
    }

    /// The weight every layer agrees on, if they agree.
    pub fn weight_value(&self) -> Option<f64> {
        match &self.weight {
            Fold::One(weight) => Some(*weight),
            Fold::Mixed | Fold::Unset => None,
        }
    }

    /// The weight a change starts from when the selection is mixed.
    pub fn weight_or_default(&self) -> f64 {
        self.weight_value().unwrap_or(1.0)
    }

    /// The per-side weights shown, when every layer agrees on individual
    /// sides.
    pub fn sides_shown(&self) -> Option<[f64; 4]> {
        match &self.sides {
            Fold::One(Some(sides)) => Some(*sides),
            Fold::One(None) | Fold::Mixed | Fold::Unset => None,
        }
    }

    /// The dash pattern shown, when every layer agrees on a dashed stroke.
    pub fn dash_pattern(&self) -> Option<Vec<f64>> {
        match &self.dashes {
            Fold::One(dashes) if !dashes.is_empty() => Some(dashes.clone()),
            Fold::One(_) | Fold::Mixed | Fold::Unset => None,
        }
    }

    /// The first dash and gap of the pattern (a lone value is both).
    pub fn first_pair(&self) -> [f64; 2] {
        match self.dash_pattern() {
            Some(dashes) => first_pair(&dashes),
            None => [self.weight_or_default() * 4.0; 2],
        }
    }

    /// Whether every layer agrees the join is a miter, so the miter angle row
    /// means something.
    pub fn join_is_miter(&self) -> bool {
        matches!(&self.join, Fold::One(join) if *join == StrokeJoin::Miter)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// One side of a stroke with individual weights, in the engine's
/// `[top, right, bottom, left]` order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StrokeSide {
    /// The top edge.
    Top,
    /// The right edge.
    Right,
    /// The bottom edge.
    Bottom,
    /// The left edge.
    Left,
}

impl StrokeSide {
    /// Every side, in the engine's order.
    pub const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    /// The side's index in the engine's `[t, r, b, l]` array.
    pub fn index(self) -> usize {
        match self {
            Self::Top => 0,
            Self::Right => 1,
            Self::Bottom => 2,
            Self::Left => 3,
        }
    }

    /// The side's name in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Right => "Right",
            Self::Bottom => "Bottom",
            Self::Left => "Left",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }

    /// The engine's property that sets this side's weight.
    pub fn prop(self) -> &'static str {
        match self {
            Self::Top => "strokeTopWeight",
            Self::Right => "strokeRightWeight",
            Self::Bottom => "strokeBottomWeight",
            Self::Left => "strokeLeftWeight",
        }
    }
}

/// Which cap a cap menu edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CapKey {
    /// Both ends of the stroke.
    Stroke,
    /// The start of an open path.
    Start,
    /// The end of an open path.
    End,
    /// Every dash.
    Dash,
}

impl CapKey {
    /// The engine's property for this cap.
    pub fn prop(self) -> &'static str {
        match self {
            Self::Stroke => "strokeCap",
            Self::Start => "startCap",
            Self::End => "endCap",
            Self::Dash => "dashCap",
        }
    }

    /// The cap's name in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Stroke => "Cap",
            Self::Start => "Start point",
            Self::End => "End point",
            Self::Dash => "Dash cap",
        }
    }

    /// The caps this menu offers.
    pub fn caps(self) -> &'static [StrokeCap] {
        match self {
            Self::Dash => &StrokeCap::DASH,
            Self::Stroke | Self::Start | Self::End => &StrokeCap::ALL,
        }
    }

    /// Whether the menu offers "Auto" (the engine's `null`): a dash takes the
    /// end point caps.
    pub fn takes_auto(self) -> bool {
        self == Self::Dash
    }
}

/// A change the panel asks the engine for.
#[derive(Clone, Debug, PartialEq)]
pub enum StrokeAction {
    /// Set the stroke weight.
    SetWeight {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The weight to set.
        weight: f64,
    },
    /// Set where the stroke sits relative to the shape edge.
    SetAlign {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The alignment to set.
        align: StrokeAlign,
    },
    /// Set the join of the stroke's corners.
    SetJoin {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The join to set.
        join: StrokeJoin,
    },
    /// Set the miter angle, in degrees.
    SetMiterAngle {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The angle below which joins bevel.
        angle: f64,
    },
    /// Set one cap.
    SetCap {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// Which cap the menu edits.
        key: CapKey,
        /// The cap to set; `None` is the engine's `null` (only a dash cap takes
        /// it: the dashes then take the end point caps).
        cap: Option<StrokeCap>,
    },
    /// Set the dash pattern; an empty list is a solid stroke.
    SetDashes {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The pattern to set.
        dashes: Vec<f64>,
    },
    /// Turn individual side weights on or off.
    SetSides {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The four side weights, or `None` for one uniform stroke.
        sides: Option<[f64; 4]>,
    },
    /// Set one side's weight, which turns individual sides on.
    SetSideWeight {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The side to set.
        side: StrokeSide,
        /// The weight to set.
        weight: f64,
    },
}

impl StrokeAction {
    /// The engine command this action is, spelled the way the engine spells
    /// it.
    ///
    /// The command is `node.set`: its `props` object carries the engine's own
    /// property names, read out of the engine's command specs rather than
    /// guessed.
    pub fn command(&self) -> (String, JsonValue) {
        let (ids, key, value) = match self {
            Self::SetWeight { ids, weight } => {
                (ids, "strokeWeight", JsonValue::from(weight.max(0.0)))
            }
            Self::SetAlign { ids, align } => (
                ids,
                "strokeAlign",
                JsonValue::String(align_name(*align).to_owned()),
            ),
            Self::SetJoin { ids, join } => (
                ids,
                "strokeJoin",
                JsonValue::String(join_name(*join).to_owned()),
            ),
            Self::SetMiterAngle { ids, angle } => (ids, "miterAngle", JsonValue::from(*angle)),
            Self::SetCap { ids, key, cap } => (
                ids,
                key.prop(),
                match cap {
                    Some(cap) => JsonValue::String(cap_name(*cap).to_owned()),
                    None => JsonValue::Null,
                },
            ),
            Self::SetDashes { ids, dashes } => (
                ids,
                "dashes",
                JsonValue::Array(dashes.iter().map(|d| JsonValue::from(d.max(0.0))).collect()),
            ),
            Self::SetSides { ids, sides } => (
                ids,
                "strokeSides",
                match sides {
                    Some(sides) => JsonValue::Array(
                        sides.iter().map(|w| JsonValue::from(w.max(0.0))).collect(),
                    ),
                    None => JsonValue::Null,
                },
            ),
            Self::SetSideWeight { ids, side, weight } => {
                (ids, side.prop(), JsonValue::from(weight.max(0.0)))
            }
        };
        let mut props = Map::new();
        props.insert(key.to_owned(), value);
        let mut params = Map::new();
        params.insert("ids".to_owned(), ids_json(ids));
        params.insert("props".to_owned(), JsonValue::Object(props));
        ("node.set".to_owned(), JsonValue::Object(params))
    }
}

/// The engine's spelling of a selection.
fn ids_json(ids: &[NodeId]) -> JsonValue {
    JsonValue::Array(ids.iter().map(|id| JsonValue::from(id.0)).collect())
}

/// A stroke alignment's name in the interface.
pub fn align_label(align: StrokeAlign) -> &'static str {
    match align {
        StrokeAlign::Inside => "Inside",
        StrokeAlign::Center => "Center",
        StrokeAlign::Outside => "Outside",
    }
}

/// A stroke alignment's engine name.
pub fn align_name(align: StrokeAlign) -> &'static str {
    match align {
        StrokeAlign::Inside => "inside",
        StrokeAlign::Center => "center",
        StrokeAlign::Outside => "outside",
    }
}

/// Every stroke alignment, in menu order.
pub const ALIGNS: [StrokeAlign; 3] = [
    StrokeAlign::Inside,
    StrokeAlign::Center,
    StrokeAlign::Outside,
];

/// A stroke join's name in the interface.
pub fn join_label(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "Miter",
        StrokeJoin::Bevel => "Bevel",
        StrokeJoin::Round => "Round",
    }
}

/// A stroke join's engine name.
pub fn join_name(join: StrokeJoin) -> &'static str {
    match join {
        StrokeJoin::Miter => "miter",
        StrokeJoin::Bevel => "bevel",
        StrokeJoin::Round => "round",
    }
}

/// A stroke cap's engine name (the engine reads camelCase).
pub fn cap_name(cap: StrokeCap) -> &'static str {
    match cap {
        StrokeCap::None => "none",
        StrokeCap::Round => "round",
        StrokeCap::Square => "square",
        StrokeCap::LineArrow => "lineArrow",
        StrokeCap::TriangleArrow => "triangleArrow",
        StrokeCap::ReversedTriangle => "reversedTriangle",
        StrokeCap::CircleFilled => "circleFilled",
        StrokeCap::DiamondFilled => "diamondFilled",
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Dashes
// ═══════════════════════════════════════════════════════════════════════════

/// What the stroke style menu shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashStyle {
    /// No dashes.
    Solid,
    /// A dash and a gap.
    Dash,
    /// A longer list of dashes and gaps.
    Custom,
}

impl DashStyle {
    /// Every style, in menu order.
    pub const ALL: [Self; 3] = [Self::Solid, Self::Dash, Self::Custom];

    /// The style's name in the interface.
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Dash => "Dash",
            Self::Custom => "Custom",
        }
    }

    /// The style a selection's pattern is, or `None` when the layers disagree
    /// about their dashes.
    ///
    /// `custom_chosen` is whether Custom was what the selection last chose: a
    /// pair then stays Custom while it is edited.
    pub fn read(dashes: Option<&[f64]>, custom_chosen: bool) -> Option<Self> {
        let dashes = dashes?;
        Some(if dashes.is_empty() {
            Self::Solid
        } else if dashes.len() > 2 || custom_chosen {
            Self::Custom
        } else {
            Self::Dash
        })
    }

    /// The pattern this style sets, or `None` for Custom, which keeps the
    /// selection's own list.
    pub fn pattern(self, weight: f64) -> Option<Vec<f64>> {
        match self {
            Self::Solid => Some(Vec::new()),
            Self::Dash => Some(vec![weight.max(1.0) * 4.0; 2]),
            Self::Custom => None,
        }
    }
}

/// Dash pattern `dashes` with its first dash (`i` 0) or first gap (`i` 1) set
/// to `v`, or both while they are `linked`.
///
/// A lone value is both (the engine draws odd lengths repeated), so `[5]` is
/// written out as `[5, 5]` first and only the edited entry changes.
pub fn set_dash(dashes: &[f64], i: usize, v: f64, linked: bool) -> Vec<f64> {
    let mut d = if dashes.is_empty() {
        vec![4.0]
    } else {
        dashes.to_vec()
    };
    if d.len() % 2 == 1 {
        d = d.repeat(2);
    }
    for (j, x) in d.iter_mut().enumerate().take(2) {
        if linked || j == i {
            *x = v.max(0.0);
        }
    }
    d
}

/// The first dash and gap of a pattern (a lone value is both).
pub fn first_pair(dashes: &[f64]) -> [f64; 2] {
    let dash = dashes.first().copied().unwrap_or(4.0);
    [dash, dashes.get(1).copied().unwrap_or(dash)]
}

/// Whether the Dash and Gap fields edit together: as the link was last
/// `chosen`, or, until then, while the two are equal (a new dashed stroke's
/// are), so a pattern whose dash and gap differ keeps its proportions when one
/// of them is typed.
pub fn dash_gap_linked(chosen: Option<bool>, pair: [f64; 2]) -> bool {
    chosen.unwrap_or(pair[0] == pair[1])
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// The menu a row has open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeMenu {
    /// The alignment menu.
    Align,
    /// The join menu.
    Join,
    /// The start point cap menu.
    StartCap,
    /// The end point cap menu.
    EndCap,
    /// The dash cap menu.
    DashCap,
    /// The stroke style menu.
    DashStyle,
}

/// A number field being typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrokeField {
    /// The stroke weight.
    Weight,
    /// The miter angle.
    MiterAngle,
    /// One side's weight.
    Side(StrokeSide),
    /// The first dash.
    Dash,
    /// The first gap.
    Gap,
}

/// A number field's buffer.
///
/// A buffer, not a second copy of the document: the value becomes real only
/// when Enter hands it to the engine as one semantic operation. The text
/// arrives selected, so the first keystroke replaces it rather than appending
/// to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StrokeDraft {
    /// The field being typed into.
    pub field: StrokeField,
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the next keystroke replaces it.
    pub select_all: bool,
}

/// The panel's own state. Presentation only: never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StrokePanelState {
    /// The menu that is open, if one is.
    pub open: Option<StrokeMenu>,
    /// The number field being typed into, if one is.
    pub draft: Option<StrokeDraft>,
    /// Whether Dash and Gap edit together; `None` until the link is chosen.
    pub dash_link: Option<bool>,
    /// Whether the style was last set to Custom for this selection.
    pub custom_dashes: bool,
    /// Whether the settings block is open.
    pub settings_open: bool,
}

impl StrokePanelState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Open one menu, or close it if it is already open.
    ///
    /// One menu at a time: two open menus would be two places to change the
    /// same setting, and only one of them would be the one the user is looking
    /// at.
    pub fn toggle(&mut self, menu: StrokeMenu) {
        if self.open == Some(menu) {
            self.close();
        } else {
            self.open = Some(menu);
            self.draft = None;
        }
    }

    /// Close the open menu and give up whatever was being typed.
    pub fn close(&mut self) {
        self.open = None;
        self.draft = None;
    }

    /// Begin typing one field's value.
    pub fn begin(&mut self, field: StrokeField, value: f64) {
        self.draft = Some(StrokeDraft {
            field,
            text: format_number(value),
            select_all: true,
        });
    }

    /// Whether the panel is part-way through something.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some()
    }

    /// Give up whatever was being typed.
    ///
    /// Returns whether anything was given up, so the Escape ladder knows the
    /// key was consumed.
    pub fn cancel(&mut self) -> bool {
        self.draft.take().is_some()
    }

    /// Whether the Dash and Gap fields edit together for `pair`.
    pub fn dash_gap_linked(&self, pair: [f64; 2]) -> bool {
        dash_gap_linked(self.dash_link, pair)
    }

    /// Flip the Dash and Gap link.
    pub fn toggle_dash_link(&mut self, pair: [f64; 2]) {
        self.dash_link = Some(!self.dash_gap_linked(pair));
    }

    /// Handle one keystroke in a number field.
    ///
    /// The buffer and the selection are [`TextDraft`]'s grammar; Enter and
    /// Escape keep the field's own meaning: Enter commits the number, Escape
    /// abandons without touching the document.
    pub fn handle_key(&mut self, key: &str, model: &StrokeModel) -> Option<StrokeAction> {
        let pair = model.first_pair();
        let linked = self.dash_gap_linked(pair);
        let dashes = model.dash_pattern().unwrap_or_default();
        let draft = self.draft.as_mut()?;
        match TextDraft::edit(&mut draft.text, &mut draft.select_all, key) {
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                let value = number(&draft.text)?;
                let ids = model.ids.clone();
                match draft.field {
                    StrokeField::Weight => Some(StrokeAction::SetWeight {
                        ids,
                        weight: value.max(0.0),
                    }),
                    StrokeField::MiterAngle => Some(StrokeAction::SetMiterAngle {
                        ids,
                        angle: value.clamp(0.0, 180.0),
                    }),
                    StrokeField::Side(side) => Some(StrokeAction::SetSideWeight {
                        ids,
                        side,
                        weight: value.max(0.0),
                    }),
                    StrokeField::Dash => Some(StrokeAction::SetDashes {
                        ids,
                        dashes: set_dash(&dashes, 0, value, linked),
                    }),
                    StrokeField::Gap => Some(StrokeAction::SetDashes {
                        ids,
                        dashes: set_dash(&dashes, 1, value, linked),
                    }),
                }
            }
            KeyOutcome::Cancel => {
                self.draft = None;
                None
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }
}

/// A number as a field shows it: at most two decimals, without trailing zeroes.
pub fn format_number(value: f64) -> String {
    format!("{}", (value * 100.0).round() / 100.0)
}

/// A number a field can hold.
///
/// `None` when the text is not a number, so a field that cannot be read
/// commits nothing rather than committing a default.
fn number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// The value every layer agrees on, if they agree.
fn one<T: Copy>(fold: &Fold<T>) -> Option<T> {
    match fold {
        Fold::One(value) => Some(*value),
        Fold::Mixed | Fold::Unset => None,
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// The surface that runs the stroke panel's changes.
///
/// The Inspector is the one that implements it: the panel asks, and the
/// surface that owns the engine runs the command.
pub trait StrokeHost: Sized + 'static {
    /// Run one stroke change through the engine.
    fn run_stroke_action(&mut self, action: StrokeAction, cx: &mut Context<Self>);
}

/// The stroke panel: the weight, alignment and side rows, then the settings
/// block when it is open.
pub fn section<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let open = state.borrow().open;
    let settings = state.borrow().settings_open;
    let mut column = div().flex().flex_col().gap_1().id("stroke-panel");
    column = column.child(header(state.clone(), cx));
    column = column.child(weight_row(model, state.clone(), cx));
    column = column.child(align_row(model, state.clone(), open, cx));
    if model.sides_available {
        column = column.child(sides_rows(model, state.clone(), cx));
    }
    if settings {
        column = column.child(settings_section(model, state, cx));
    }
    column
}

/// The section's title and the button that opens the settings.
fn header<T: StrokeHost>(
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Stroke"),
        )
        .child(
            small_button("stroke-settings-toggle".to_owned(), "⋯").on_click(cx.listener(
                move |_host, _, _, cx| {
                    let mut state = state.borrow_mut();
                    // Read the live value, not the one captured at paint: two
                    // clicks before a repaint must toggle twice.
                    state.settings_open = !state.settings_open;
                    drop(state);
                    cx.notify();
                },
            )),
        )
}

/// The weight row: a click starts typing a new weight.
fn weight_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let text = draft_text(&state, StrokeField::Weight)
        .unwrap_or_else(|| one(&model.weight).map_or("Mixed".to_owned(), format_number));
    let start = model.weight_or_default();
    setting_row(
        "Weight",
        field("stroke-weight".to_owned(), text).on_click(cx.listener(move |_host, _, _, cx| {
            state.borrow_mut().begin(StrokeField::Weight, start);
            cx.notify();
        })),
    )
}

/// The alignment row and its menu.
fn align_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    open: Option<StrokeMenu>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let label = one(&model.align).map_or("Mixed", align_label);
    let is_open = open == Some(StrokeMenu::Align);
    let toggling = state.clone();
    let mut column = div().flex().flex_col().gap_1();
    column = column.child(setting_row(
        "Align",
        dropdown("stroke-align".to_owned(), label, is_open).on_click(cx.listener(
            move |_host, _, _, cx| {
                toggling.borrow_mut().toggle(StrokeMenu::Align);
                cx.notify();
            },
        )),
    ));
    if is_open {
        for align in ALIGNS {
            let selected = one(&model.align) == Some(align);
            let ids = model.ids.clone();
            let closing = state.clone();
            column = column.child(
                menu_item(
                    format!("stroke-align-{}", align_name(align)),
                    align_label(align),
                    selected,
                )
                .on_click(cx.listener(move |host, _, _, cx| {
                    host.run_stroke_action(
                        StrokeAction::SetAlign {
                            ids: ids.clone(),
                            align,
                        },
                        cx,
                    );
                    closing.borrow_mut().close();
                    cx.notify();
                })),
            );
        }
    }
    column
}

/// The individual-strokes toggle and, when it is on, one row per side weight.
fn sides_rows<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let shown = model.sides_shown();
    let on = shown.is_some();
    let weight = model.weight_or_default();
    let ids = model.ids.clone();
    let mut column = div().flex().flex_col().gap_1();
    column = column.child(setting_row(
        "Individual strokes",
        toggle("stroke-sides".to_owned(), on).on_click(cx.listener(move |host, _, _, cx| {
            host.run_stroke_action(
                StrokeAction::SetSides {
                    ids: ids.clone(),
                    sides: if on { None } else { Some([weight; 4]) },
                },
                cx,
            );
            cx.notify();
        })),
    ));
    if let Some(sides) = shown {
        for side in StrokeSide::ALL {
            let value = sides[side.index()];
            let text =
                draft_text(&state, StrokeField::Side(side)).unwrap_or_else(|| format_number(value));
            let beginning = state.clone();
            column = column.child(setting_row(
                side.label(),
                field(format!("stroke-side-{}", side.slug()), text).on_click(cx.listener(
                    move |_host, _, _, cx| {
                        beginning.borrow_mut().begin(StrokeField::Side(side), value);
                        cx.notify();
                    },
                )),
            ));
        }
    }
    column
}

/// The settings block: the stroke style, the join with its miter angle, and
/// the end points of open paths.
fn settings_section<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut column = div().flex().flex_col().gap_1().id("stroke-settings");
    column = column.child(dash_row(model, state.clone(), cx));
    if model.dash_pattern().is_some() {
        column = column.child(cap_row(model, state.clone(), CapKey::Dash, cx));
    }
    column = column.child(join_row(model, state.clone(), cx));
    if model.join_is_miter() {
        column = column.child(miter_row(model, state.clone(), cx));
    }
    if model.open_paths {
        column = column.child(cap_row(model, state.clone(), CapKey::Start, cx));
        column = column.child(cap_row(model, state, CapKey::End, cx));
    }
    column
}

/// The stroke style row, its menu, and the dash and gap fields of a dashed
/// stroke.
fn dash_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let pattern = model.dash_pattern();
    let style = DashStyle::read(pattern.as_deref(), state.borrow().custom_dashes);
    let label = style.map_or("Mixed", DashStyle::label);
    let is_open = state.borrow().open == Some(StrokeMenu::DashStyle);
    let weight = model.weight_or_default();
    let ids = model.ids.clone();
    let mut column = div().flex().flex_col().gap_1();
    let toggling = state.clone();
    column = column.child(setting_row(
        "Stroke style",
        dropdown("stroke-dash-style".to_owned(), label, is_open).on_click(cx.listener(
            move |_host, _, _, cx| {
                toggling.borrow_mut().toggle(StrokeMenu::DashStyle);
                cx.notify();
            },
        )),
    ));
    if is_open {
        for dash_style in DashStyle::ALL {
            let selected = style == Some(dash_style);
            let ids = ids.clone();
            let closing = state.clone();
            column = column.child(
                menu_item(
                    format!("stroke-dash-style-{}", dash_style.label().to_lowercase()),
                    dash_style.label(),
                    selected,
                )
                .on_click(cx.listener(move |host, _, _, cx| {
                    if let Some(pattern) = dash_style.pattern(weight) {
                        host.run_stroke_action(
                            StrokeAction::SetDashes {
                                ids: ids.clone(),
                                dashes: pattern,
                            },
                            cx,
                        );
                    }
                    let mut state = closing.borrow_mut();
                    state.custom_dashes = dash_style == DashStyle::Custom;
                    state.close();
                    drop(state);
                    cx.notify();
                })),
            );
        }
    }
    let Some(dashes) = pattern else {
        return column;
    };
    let pair = first_pair(&dashes);
    let linked = state.borrow().dash_gap_linked(pair);
    for (i, (field_kind, label)) in [(StrokeField::Dash, "Dash"), (StrokeField::Gap, "Gap")]
        .into_iter()
        .enumerate()
    {
        let value = pair[i];
        let text = draft_text(&state, field_kind).unwrap_or_else(|| format_number(value));
        let beginning = state.clone();
        column = column.child(setting_row(
            label,
            field(format!("stroke-{}", label.to_lowercase()), text).on_click(cx.listener(
                move |_host, _, _, cx| {
                    beginning.borrow_mut().begin(field_kind, value);
                    cx.notify();
                },
            )),
        ));
    }
    let linking = state;
    column = column.child(setting_row(
        "Link dash and gap",
        toggle("stroke-dash-link".to_owned(), linked).on_click(cx.listener(
            move |_host, _, _, cx| {
                linking.borrow_mut().toggle_dash_link(pair);
                cx.notify();
            },
        )),
    ));
    column
}

/// The join row and its menu.
fn join_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let label = one(&model.join).map_or("Mixed", join_label);
    let is_open = state.borrow().open == Some(StrokeMenu::Join);
    let toggling = state.clone();
    let mut column = div().flex().flex_col().gap_1();
    column = column.child(setting_row(
        "Join",
        dropdown("stroke-join".to_owned(), label, is_open).on_click(cx.listener(
            move |_host, _, _, cx| {
                toggling.borrow_mut().toggle(StrokeMenu::Join);
                cx.notify();
            },
        )),
    ));
    if is_open {
        for join in StrokeJoin::ALL {
            let selected = one(&model.join) == Some(join);
            let ids = model.ids.clone();
            let closing = state.clone();
            column = column.child(
                menu_item(
                    format!("stroke-join-{}", join_name(join)),
                    join_label(join),
                    selected,
                )
                .on_click(cx.listener(move |host, _, _, cx| {
                    host.run_stroke_action(
                        StrokeAction::SetJoin {
                            ids: ids.clone(),
                            join,
                        },
                        cx,
                    );
                    closing.borrow_mut().close();
                    cx.notify();
                })),
            );
        }
    }
    column
}

/// The miter angle row: a click starts typing a new angle.
fn miter_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let text = draft_text(&state, StrokeField::MiterAngle)
        .unwrap_or_else(|| one(&model.miter_angle).map_or("Mixed".to_owned(), format_number));
    let start = one(&model.miter_angle).unwrap_or_else(|| StrokeProps::default().miter_angle());
    setting_row(
        "Miter angle",
        field("stroke-miter".to_owned(), text).on_click(cx.listener(move |_host, _, _, cx| {
            state.borrow_mut().begin(StrokeField::MiterAngle, start);
            cx.notify();
        })),
    )
}

/// A cap row and its menu: every cap, plus "Auto" for a dash cap.
fn cap_row<T: StrokeHost>(
    model: &StrokeModel,
    state: Rc<RefCell<StrokePanelState>>,
    key: CapKey,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let (label, menu, shown) = match key {
        CapKey::Start => (
            one(&model.cap_start).map_or("Mixed", cap_label),
            StrokeMenu::StartCap,
            one(&model.cap_start),
        ),
        CapKey::End => (
            one(&model.cap_end).map_or("Mixed", cap_label),
            StrokeMenu::EndCap,
            one(&model.cap_end),
        ),
        CapKey::Dash => (
            match &model.dash_cap {
                Fold::One(Some(cap)) => cap.label(),
                Fold::One(None) => "Auto",
                Fold::Mixed | Fold::Unset => "Mixed",
            },
            StrokeMenu::DashCap,
            match &model.dash_cap {
                Fold::One(cap) => *cap,
                Fold::Mixed | Fold::Unset => None,
            },
        ),
        CapKey::Stroke => (
            one(&model.cap_start).map_or("Mixed", cap_label),
            StrokeMenu::StartCap,
            one(&model.cap_start),
        ),
    };
    let slug = match key {
        CapKey::Start => "start-cap",
        CapKey::End => "end-cap",
        CapKey::Dash => "dash-cap",
        CapKey::Stroke => "cap",
    };
    let is_open = state.borrow().open == Some(menu);
    let mut column = div().flex().flex_col().gap_1();
    let toggling = state.clone();
    column = column.child(setting_row(
        key.label(),
        dropdown(format!("stroke-{slug}"), label, is_open).on_click(cx.listener(
            move |_host, _, _, cx| {
                toggling.borrow_mut().toggle(menu);
                cx.notify();
            },
        )),
    ));
    if !is_open {
        return column;
    }
    let ids = model.ids.clone();
    if key.takes_auto() {
        let auto = matches!(&model.dash_cap, Fold::One(None));
        let ids = ids.clone();
        let closing = state.clone();
        column = column.child(
            menu_item("stroke-dash-cap-auto".to_owned(), "Auto", auto).on_click(cx.listener(
                move |host, _, _, cx| {
                    host.run_stroke_action(
                        StrokeAction::SetCap {
                            ids: ids.clone(),
                            key,
                            cap: None,
                        },
                        cx,
                    );
                    closing.borrow_mut().close();
                    cx.notify();
                },
            )),
        );
    }
    for cap in key.caps() {
        let cap = *cap;
        let selected = shown == Some(cap);
        let ids = ids.clone();
        let closing = state.clone();
        column = column.child(
            menu_item(
                format!("stroke-{slug}-{}", cap_name(cap)),
                cap_label(cap),
                selected,
            )
            .on_click(cx.listener(move |host, _, _, cx| {
                host.run_stroke_action(
                    StrokeAction::SetCap {
                        ids: ids.clone(),
                        key,
                        cap: Some(cap),
                    },
                    cx,
                );
                closing.borrow_mut().close();
                cx.notify();
            })),
        );
    }
    column
}

/// The number field being typed into, as its text.
fn draft_text(state: &Rc<RefCell<StrokePanelState>>, field: StrokeField) -> Option<String> {
    state
        .borrow()
        .draft
        .as_ref()
        .filter(|draft| draft.field == field)
        .map(|draft| draft.text.clone())
}

/// A stroke cap's name in the interface.
fn cap_label(cap: StrokeCap) -> &'static str {
    cap.label()
}

/// A setting row: its label on the left, its control on the right.
fn setting_row(label: &str, control: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(28.0))
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label.to_owned()),
        )
        .child(control)
}

/// A small square button with a text glyph.
fn small_button(selector: String, glyph: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_center()
        .w(px(18.0))
        .h(px(18.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(glyph)
}

/// A number field: a click starts typing into it.
fn field(selector: String, text: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .w(px(64.0))
        .px(px(5.0))
        .py(px(3.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_text()
        .child(text)
}

/// A dropdown button showing what is chosen.
fn dropdown(selector: String, label: &str, open: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_between()
        .w(px(120.0))
        .px(px(6.0))
        .py(px(3.0))
        .rounded_sm()
        .bg(if open {
            rgb(theme::tokens_now().hover)
        } else {
            rgb(theme::tokens_now().bg)
        })
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .child(label.to_owned())
        .child("⌄")
}

/// A toggle button: filled while it is on.
fn toggle(selector: String, on: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_center()
        .w(px(44.0))
        .py(px(3.0))
        .rounded_sm()
        .bg(if on {
            rgb(theme::tokens_now().selected_row)
        } else {
            rgb(theme::tokens_now().bg)
        })
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(if on {
            rgb(theme::tokens_now().accent)
        } else {
            rgb(theme::tokens_now().text_tertiary)
        })
        .cursor_pointer()
        .child(if on { "On" } else { "Off" })
}

/// One row of an open menu.
fn menu_item(selector: String, label: &str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .h(px(22.0))
        .px(px(6.0))
        .rounded_sm()
        .text_xs()
        .text_color(if active {
            rgb(theme::tokens_now().accent)
        } else {
            rgb(theme::tokens_now().text_secondary)
        })
        .bg(if active {
            rgb(theme::tokens_now().selected_row)
        } else {
            rgb(theme::tokens_now().bg)
        })
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, Entity, Render, TestAppContext, VisualTestContext, Window};
    use serde_json::json;

    /// A document with one rectangle with every stroke setting set.
    fn document_with_stroke() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                NodeKind::Rectangle,
                "Rectangle",
                0.0,
                0.0,
                100.0,
                100.0,
            )
            .expect("a rectangle");
        doc.get_mut(id).expect("the layer").stroke = StrokeProps {
            weight: 2.0,
            align: StrokeAlign::Center,
            sides: Some([1.0, 2.0, 3.0, 4.0]),
            cap_start: StrokeCap::Round,
            cap_end: StrokeCap::Square,
            join: StrokeJoin::Bevel,
            miter_limit: StrokeProps::miter_limit_for(30.0),
            dashes: vec![6.0, 3.0],
            dash_cap: Some(StrokeCap::Round),
            ..StrokeProps::default()
        };
        (doc, id)
    }

    // ── The model ──────────────────────────────────────────────────────────

    #[test]
    fn the_model_reads_one_layer() {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        assert_eq!(model.ids, vec![id]);
        assert_eq!(model.weight_value(), Some(2.0));
        assert_eq!(one(&model.align), Some(StrokeAlign::Center));
        assert_eq!(one(&model.cap_start), Some(StrokeCap::Round));
        assert_eq!(one(&model.cap_end), Some(StrokeCap::Square));
        assert_eq!(one(&model.join), Some(StrokeJoin::Bevel));
        assert_eq!(model.dash_pattern(), Some(vec![6.0, 3.0]));
        assert_eq!(model.first_pair(), [6.0, 3.0]);
        assert_eq!(model.sides_shown(), Some([1.0, 2.0, 3.0, 4.0]));
        assert!(model.sides_available, "a rectangle takes per-side weights");
        assert!(!model.open_paths, "a rectangle is not an open path");
        let angle = one(&model.miter_angle).expect("an angle");
        assert!((angle - 30.0).abs() < 0.01, "{angle}");
    }

    #[test]
    fn a_selection_that_agrees_folds_to_one() {
        let (mut doc, id) = document_with_stroke();
        let page = doc.page_of(id).expect("the page");
        let stroke = doc.node(id).expect("the layer").stroke.clone();
        let other = doc
            .create(page, NodeKind::Rectangle, "Other", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(other).expect("the layer").stroke = stroke;
        let model = StrokeModel::read(&doc, &[id, other]);
        assert!(matches!(model.weight, Fold::One(_)));
        assert_eq!(model.weight_value(), Some(2.0));
    }

    #[test]
    fn a_selection_that_disagrees_reads_as_mixed() {
        let (mut doc, id) = document_with_stroke();
        let page = doc.page_of(id).expect("the page");
        let stroke = doc.node(id).expect("the layer").stroke.clone();
        let other = doc
            .create(page, NodeKind::Rectangle, "Other", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(other).expect("the layer").stroke = StrokeProps {
            weight: 5.0,
            ..stroke
        };
        let model = StrokeModel::read(&doc, &[id, other]);
        assert!(matches!(model.weight, Fold::Mixed));
        assert_eq!(model.weight_value(), None);
        assert_eq!(model.weight_or_default(), 1.0);
        assert_eq!(
            one(&model.align),
            Some(StrokeAlign::Center),
            "each setting folds on its own"
        );
    }

    #[test]
    fn no_layer_reads_as_unset() {
        let doc = Document::new("test");
        let model = StrokeModel::read(&doc, &[NodeId(9)]);
        assert!(matches!(model.weight, Fold::Unset));
        assert!(!model.sides_available);
        assert!(!model.open_paths);
    }

    #[test]
    fn a_stale_id_is_skipped_rather_than_read_as_default() {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id, NodeId(999)]);
        assert_eq!(
            model.weight_value(),
            Some(2.0),
            "a missing layer is not a disagreement"
        );
    }

    #[test]
    fn per_side_settings_need_a_rectangle_or_frame() {
        let (mut doc, id) = document_with_stroke();
        let page = doc.page_of(id).expect("the page");
        let ellipse = doc
            .create(
                page,
                NodeKind::Ellipse {
                    start: 0.0,
                    sweep: std::f64::consts::TAU,
                    inner: 0.0,
                },
                "Ellipse",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("an ellipse");
        assert!(
            !StrokeModel::read(&doc, &[ellipse]).sides_available,
            "only rectangles and frames take per-side weights"
        );
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 10.0, 10.0)
            .expect("a frame");
        assert!(StrokeModel::read(&doc, &[frame]).sides_available);
    }

    #[test]
    fn open_paths_gate_the_end_points() {
        let (mut doc, id) = document_with_stroke();
        let page = doc.page_of(id).expect("the page");
        assert!(
            !StrokeModel::read(&doc, &[id]).open_paths,
            "a rectangle has no end points"
        );
        let line = doc
            .create(page, NodeKind::Line, "Line", 0.0, 0.0, 10.0, 0.0)
            .expect("a line");
        assert!(
            StrokeModel::read(&doc, &[line]).open_paths,
            "a line has end points"
        );
    }

    // ── The commands ───────────────────────────────────────────────────────

    #[test]
    fn a_weight_change_names_the_engines_prop() {
        let (command, params) = StrokeAction::SetWeight {
            ids: vec![NodeId(3)],
            weight: 4.0,
        }
        .command();
        assert_eq!(command, "node.set");
        assert_eq!(params["ids"], json!([3]));
        assert_eq!(params["props"]["strokeWeight"], json!(4.0));
    }

    #[test]
    fn align_join_and_caps_use_the_engines_names() {
        let (_, params) = StrokeAction::SetAlign {
            ids: vec![NodeId(1)],
            align: StrokeAlign::Outside,
        }
        .command();
        assert_eq!(params["props"]["strokeAlign"], json!("outside"));

        let (_, params) = StrokeAction::SetJoin {
            ids: vec![NodeId(1)],
            join: StrokeJoin::Round,
        }
        .command();
        assert_eq!(params["props"]["strokeJoin"], json!("round"));

        let (_, params) = StrokeAction::SetCap {
            ids: vec![NodeId(1)],
            key: CapKey::Start,
            cap: Some(StrokeCap::ReversedTriangle),
        }
        .command();
        assert_eq!(params["props"]["startCap"], json!("reversedTriangle"));

        let (_, params) = StrokeAction::SetCap {
            ids: vec![NodeId(1)],
            key: CapKey::Dash,
            cap: None,
        }
        .command();
        assert_eq!(
            params["props"]["dashCap"],
            JsonValue::Null,
            "a dash cap can be auto"
        );
    }

    #[test]
    fn side_weights_are_four_numbers_or_null() {
        let (_, params) = StrokeAction::SetSides {
            ids: vec![NodeId(1)],
            sides: Some([1.0, 2.0, 3.0, 4.0]),
        }
        .command();
        assert_eq!(params["props"]["strokeSides"], json!([1.0, 2.0, 3.0, 4.0]));

        let (_, params) = StrokeAction::SetSides {
            ids: vec![NodeId(1)],
            sides: None,
        }
        .command();
        assert_eq!(params["props"]["strokeSides"], JsonValue::Null);

        let (_, params) = StrokeAction::SetSideWeight {
            ids: vec![NodeId(1)],
            side: StrokeSide::Left,
            weight: 3.0,
        }
        .command();
        assert_eq!(params["props"]["strokeLeftWeight"], json!(3.0));
    }

    #[test]
    fn miter_angle_and_dashes_are_numbers() {
        let (_, params) = StrokeAction::SetMiterAngle {
            ids: vec![NodeId(1)],
            angle: 30.0,
        }
        .command();
        assert_eq!(params["props"]["miterAngle"], json!(30.0));

        let (_, params) = StrokeAction::SetDashes {
            ids: vec![NodeId(1)],
            dashes: vec![6.0, 3.0],
        }
        .command();
        assert_eq!(params["props"]["dashes"], json!([6.0, 3.0]));
    }

    // ── The engine accepts them ───────────────────────────────────────────

    #[test]
    fn the_engine_sets_the_stroke_props() {
        let (doc, id) = document_with_stroke();
        let mut session = figcraft_engine::Session::with_document(doc);
        for action in [
            StrokeAction::SetWeight {
                ids: vec![id],
                weight: 5.0,
            },
            StrokeAction::SetAlign {
                ids: vec![id],
                align: StrokeAlign::Outside,
            },
            StrokeAction::SetJoin {
                ids: vec![id],
                join: StrokeJoin::Round,
            },
            StrokeAction::SetMiterAngle {
                ids: vec![id],
                angle: 30.0,
            },
            StrokeAction::SetCap {
                ids: vec![id],
                key: CapKey::Start,
                cap: Some(StrokeCap::Square),
            },
            StrokeAction::SetDashes {
                ids: vec![id],
                dashes: vec![10.0, 5.0],
            },
        ] {
            let (command, params) = action.command();
            session
                .execute(&command, &params)
                .expect("the engine accepts the stroke change");
        }
        let node = session
            .doc()
            .expect("a document")
            .node(id)
            .expect("the layer");
        assert_eq!(node.stroke.weight, 5.0);
        assert_eq!(node.stroke.align, StrokeAlign::Outside);
        assert_eq!(node.stroke.join, StrokeJoin::Round);
        assert!((node.stroke.miter_angle() - 30.0).abs() < 0.01);
        assert_eq!(node.stroke.cap_start, StrokeCap::Square);
        assert_eq!(node.stroke.dashes, vec![10.0, 5.0]);
    }

    #[test]
    fn the_engine_turns_individual_sides_on_and_off() {
        let (doc, id) = document_with_stroke();
        let mut session = figcraft_engine::Session::with_document(doc);

        let (command, params) = StrokeAction::SetSides {
            ids: vec![id],
            sides: Some([1.0, 2.0, 3.0, 4.0]),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine sets the sides");
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .stroke
                .sides,
            Some([1.0, 2.0, 3.0, 4.0])
        );

        let (command, params) = StrokeAction::SetSideWeight {
            ids: vec![id],
            side: StrokeSide::Top,
            weight: 9.0,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine sets one side");
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .stroke
                .sides,
            Some([9.0, 2.0, 3.0, 4.0])
        );

        let (command, params) = StrokeAction::SetSides {
            ids: vec![id],
            sides: None,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine turns the sides off");
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .stroke
                .sides,
            None
        );
    }

    // ── Dashes ────────────────────────────────────────────────────────────

    #[test]
    fn linked_dash_and_gap_take_the_same_value() {
        assert_eq!(set_dash(&[4.0, 4.0], 0, 10.0, true), vec![10.0, 10.0]);
        assert_eq!(set_dash(&[4.0, 2.0], 1, 7.0, true), vec![7.0, 7.0]);
        // A lone value is written out as a pair first; a negative value is 0.
        assert_eq!(set_dash(&[5.0], 1, -3.0, true), vec![0.0, 0.0]);
        assert_eq!(set_dash(&[], 0, 6.0, true), vec![6.0, 6.0]);
    }

    #[test]
    fn unlinked_dash_and_gap_change_one_at_a_time() {
        assert_eq!(set_dash(&[4.0, 4.0], 0, 10.0, false), vec![10.0, 4.0]);
        assert_eq!(set_dash(&[4.0, 4.0], 1, 2.0, false), vec![4.0, 2.0]);
        assert_eq!(set_dash(&[5.0], 1, 1.0, false), vec![5.0, 1.0]);
    }

    #[test]
    fn dash_and_gap_link_when_equal_until_the_selection_sets_it() {
        assert!(
            dash_gap_linked(None, [4.0, 4.0]),
            "equal: linked by default"
        );
        assert!(!dash_gap_linked(None, [10.0, 5.0]), "different: unlinked");
        assert!(
            !dash_gap_linked(Some(false), [4.0, 4.0]),
            "unlinked by the button"
        );
        assert!(
            dash_gap_linked(Some(true), [10.0, 5.0]),
            "linked by the button"
        );
    }

    #[test]
    fn a_lone_dash_is_its_own_gap() {
        assert_eq!(first_pair(&[5.0]), [5.0, 5.0]);
        assert_eq!(first_pair(&[6.0, 3.0]), [6.0, 3.0]);
        assert_eq!(first_pair(&[]), [4.0, 4.0]);
    }

    #[test]
    fn the_dash_style_reads_the_pattern() {
        assert_eq!(DashStyle::read(None, false), None, "mixed");
        assert_eq!(DashStyle::read(Some(&[]), false), Some(DashStyle::Solid));
        assert_eq!(
            DashStyle::read(Some(&[4.0, 4.0]), false),
            Some(DashStyle::Dash)
        );
        assert_eq!(
            DashStyle::read(Some(&[4.0, 4.0]), true),
            Some(DashStyle::Custom),
            "chosen"
        );
        assert_eq!(
            DashStyle::read(Some(&[6.0, 2.0, 6.0, 2.0]), false),
            Some(DashStyle::Custom),
            "a longer list"
        );
    }

    #[test]
    fn a_dash_style_sets_its_pattern() {
        assert_eq!(DashStyle::Solid.pattern(2.0), Some(Vec::new()));
        assert_eq!(DashStyle::Dash.pattern(2.0), Some(vec![8.0, 8.0]));
        assert_eq!(
            DashStyle::Custom.pattern(2.0),
            None,
            "custom keeps the selection's list"
        );
    }

    // ── The state ─────────────────────────────────────────────────────────

    #[test]
    fn a_menu_toggles_open_and_closed() {
        let mut state = StrokePanelState::new();
        state.toggle(StrokeMenu::Align);
        assert_eq!(state.open, Some(StrokeMenu::Align));
        state.toggle(StrokeMenu::Join);
        assert_eq!(state.open, Some(StrokeMenu::Join), "one menu at a time");
        state.toggle(StrokeMenu::Join);
        assert_eq!(state.open, None);
    }

    #[test]
    fn opening_a_menu_gives_up_the_draft() {
        let mut state = StrokePanelState::new();
        state.begin(StrokeField::Weight, 2.0);
        assert!(state.is_busy());
        state.toggle(StrokeMenu::Align);
        assert!(!state.is_busy());
    }

    #[test]
    fn a_typed_weight_is_one_change() {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        let mut state = StrokePanelState::new();
        state.begin(StrokeField::Weight, 2.0);
        assert_eq!(
            state.draft.as_ref().map(|draft| draft.text.as_str()),
            Some("2"),
            "the field starts on the layer's own value, selected"
        );
        // The first key replaces the selection.
        let _ = state.handle_key("7", &model);
        let _ = state.handle_key("5", &model);
        assert_eq!(
            state.draft.as_ref().map(|draft| draft.text.as_str()),
            Some("75")
        );
        let action = state
            .handle_key("enter", &model)
            .expect("Enter commits the number");
        match action {
            StrokeAction::SetWeight { ids, weight } => {
                assert_eq!(ids, vec![id]);
                assert_eq!(weight, 75.0);
            }
            other => panic!("unexpected action: {other:?}"),
        }
        assert!(state.draft.is_none(), "the draft is done");
    }

    #[test]
    fn escape_abandons_the_weight_without_a_change() {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        let mut state = StrokePanelState::new();
        state.begin(StrokeField::Weight, 2.0);
        assert_eq!(state.handle_key("escape", &model), None);
        assert!(state.draft.is_none());
        assert!(!state.is_busy());
    }

    #[test]
    fn a_field_that_is_not_a_number_commits_nothing() {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        let mut state = StrokePanelState::new();
        state.begin(StrokeField::Weight, 2.0);
        let _ = state.handle_key("-", &model);
        let _ = state.handle_key("x", &model);
        assert_eq!(state.handle_key("enter", &model), None);
    }

    #[test]
    fn the_link_toggles_from_the_pair() {
        let mut state = StrokePanelState::new();
        assert!(state.dash_gap_linked([4.0, 4.0]), "equal: linked");
        assert!(!state.dash_gap_linked([4.0, 2.0]), "different: unlinked");
        state.toggle_dash_link([4.0, 2.0]);
        assert!(state.dash_gap_linked([4.0, 2.0]), "chosen: linked");
        state.toggle_dash_link([4.0, 2.0]);
        assert!(!state.dash_gap_linked([4.0, 4.0]), "chosen: unlinked");
    }

    // ── The panel, in a real window ───────────────────────────────────────

    /// A host that records what the panel asked for.
    struct TestHost {
        model: StrokeModel,
        state: Rc<RefCell<StrokePanelState>>,
        commands: Vec<(String, JsonValue)>,
    }

    impl StrokeHost for TestHost {
        fn run_stroke_action(&mut self, action: StrokeAction, cx: &mut Context<Self>) {
            self.commands.push(action.command());
            cx.notify();
        }
    }

    impl Render for TestHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            section(&self.model, self.state.clone(), cx)
        }
    }

    /// Draw the panel into a real window and hand back the window.
    fn draw_panel(
        cx: &mut TestAppContext,
        model: StrokeModel,
        state: StrokePanelState,
    ) -> (Entity<TestHost>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(state));
        let (host, window) = crate::engine::ui::test_window(cx, move |_, _| TestHost {
            model,
            state,
            commands: Vec::new(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(280.0), px(600.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        (host, window)
    }

    #[gpui::test]
    fn the_stroke_panel_lays_out_its_rows(cx: &mut TestAppContext) {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        let (_host, window) = draw_panel(cx, model, StrokePanelState::new());
        for selector in [
            "stroke-settings-toggle",
            "stroke-weight",
            "stroke-align",
            "stroke-sides",
            "stroke-side-top",
        ] {
            assert!(
                window.debug_bounds(selector).is_some(),
                "{selector} is laid out"
            );
        }
        assert!(
            window.debug_bounds("stroke-dash-style").is_none(),
            "the settings start closed"
        );
    }

    #[gpui::test]
    fn the_settings_block_and_menus_draw_when_open(cx: &mut TestAppContext) {
        let (doc, id) = document_with_stroke();
        let model = StrokeModel::read(&doc, &[id]);
        let state = StrokePanelState {
            open: Some(StrokeMenu::Align),
            settings_open: true,
            ..StrokePanelState::new()
        };
        let (_host, window) = draw_panel(cx, model, state);
        for selector in [
            "stroke-align-inside",
            "stroke-dash-style",
            "stroke-dash-cap",
            "stroke-join",
        ] {
            assert!(
                window.debug_bounds(selector).is_some(),
                "{selector} is laid out"
            );
        }
        assert!(
            window.debug_bounds("stroke-start-cap").is_none(),
            "a rectangle has no end points"
        );
        assert!(
            window.debug_bounds("stroke-miter").is_none(),
            "a bevel join has no miter angle"
        );
    }
}
