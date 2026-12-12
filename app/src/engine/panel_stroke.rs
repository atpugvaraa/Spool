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

use figcraft_doc::{Document, NodeId, NodeKind, StrokeAlign, StrokeCap, StrokeJoin};
use serde_json::{Map, Value as JsonValue};

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;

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
        let dashes: Fold<Vec<f64>> = nodes.iter().map(|n| Some(n.stroke.dashes.clone())).collect();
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
