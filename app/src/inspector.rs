//! The Inspector: the surface that shows what is selected and asks for changes
//! to it.
//!
//! # What this module owns
//!
//! A *surface*, not a store. Three things live here:
//!
//! 1. The vocabulary every row is built from — [`Fold`], [`Availability`],
//!    [`NumberSpec`], [`Property`], [`Paint`], [`Focus`].
//! 2. The interaction grammars — [`NumberEdit`] for typing and [`Scrub`] for
//!    dragging — as pure functions of what happened, so they can be pinned down
//!    in tests without a window.
//! 3. The widgets that draw them, and the composition that decides which rows
//!    belong to which selection.
//!
//! # What this module must never own
//!
//! Document state, and any way to change it. Every control here ends in
//! [`Inspector::commit_number`] or [`Inspector::commit_paint`], which hand a
//! request to the engine — the one place that owns geometry, appearance and
//! the history boundary. That boundary is why adding rotation, constraints,
//! alignment or auto-layout is a new [`Property`] and a new row rather than an
//! edit to the engine or to a gesture handler:
//!
//! - one typed value is one semantic operation, because it is one engine
//!   command;
//! - one drag is one semantic operation, because [`Scrub`] holds an unrecorded
//!   gesture and the engine records it when the drag ends — this module never
//!   sees the individual moves, so it cannot record one per frame;
//! - a drag that ends where it started records nothing, and Escape abandons a
//!   gesture rather than committing it, because both are already decisions the
//!   engine makes.
//!
//! # The document this panel reads
//!
//! The values come from the figcraft engine, through
//! [`crate::engine::inspector_model`]: the panel reads the engine's
//! [`Document`](figcraft_doc::Document) and writes through the engine's
//! command surface (`node.set`, `object.rename`, …). Nothing here reads the
//! retired runtime's document, and nothing here writes to it.
//!
//! # The three states of a property
//!
//! A property of a *selection* is never just a value. It is one of three
//! things — set, unset, or mixed — and all three are first class.
//! [`Fold::across`] folds a selection's readings into exactly one of them, so
//! `Mixed` can never be produced by a row that forgot to check, and can never
//! be a number the user did not choose and could not act on.
//!
//! The three states are not equally editable, and the difference is the point:
//! paint can be set across a mixed selection because "make these all this
//! colour" is one operation, while geometry cannot be, because a box has one
//! position and a mixed selection has no agreed one to show. That asymmetry
//! lives in [`Inspector::availability`], not in each row.

use gpui::{
    div, prelude::*, px, rgb, AnyElement, App, Context, Div, Entity, FontWeight, IntoElement,
    Modifiers, MouseButton, Render, SharedString, Stateful, Window,
};
use serde_json::Value as JsonValue;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use crate::engine::canvas::EngineCanvas;
use crate::engine::dialog_variables::{
    variables_dialog, VariablesDialogHandle, VariablesDialogHost, VariablesDialogState,
};
use crate::engine::inspector_model as model;
use crate::engine::panel_a11y::{
    self as panel_a11y, A11yAction, A11yHost, A11yModel, A11yPanelState,
};
use crate::engine::panel_arrange::{
    self as panel_arrange, ArrangeAction, ArrangeHost, ArrangeModel, ArrangePanelState,
};
use crate::engine::panel_assets::{
    self as panel_assets, AssetsAction, AssetsHost, AssetsModel, AssetsPanelState,
};
use crate::engine::panel_colorpicker::{
    self as panel_colorpicker, ColorAction, ColorHost, ColorPickerState,
};
use crate::engine::panel_comments::{
    self as panel_comments, CommentsAction, CommentsHost, CommentsModel, CommentsPanelState,
};
use crate::engine::panel_components::{
    self as panel_components, ComponentAction, ComponentsHost, ComponentsModel,
    ComponentsPanelState,
};
use crate::engine::panel_design_map::{DesignMapAction, DesignMapHost};
use crate::engine::panel_devmode::{
    self as panel_devmode, CategoryFilter, DevAction, DevHost, DevModeModel, DevPanelState,
};
use crate::engine::panel_effects::EffectsPanel;
use crate::engine::panel_export::{
    self as panel_export, ExportAction, ExportHost, ExportModel, ExportPanelState,
};
use crate::engine::panel_frame_presets::{
    self as panel_frame_presets, FramePresetAction, FramePresetsHost, FramePresetsModel,
    FramePresetsState,
};
use crate::engine::panel_markdown::{
    self as panel_markdown, MarkdownAction, MarkdownDocument, MarkdownHost, MarkdownPanelState,
};
use crate::engine::panel_menu::{
    menu_popup, Menu, MenuCommand, MenuHost, MenuState, Rect as MenuRect, Size,
};
use crate::engine::panel_mind_outline::MindOutlinePanel;
use crate::engine::panel_paints::{
    self as panel_paints, PaintAction, PaintListModel, PaintSlot, PaintsHost, PaintsState,
};
use crate::engine::panel_prototyping::{
    self as panel_prototyping, ProtoAction, ProtoHost, ProtoModel, ProtoPanelState,
};
use crate::engine::panel_scale::{self as panel_scale, ScaleHost, ScaleModel, ScalePanelState};
use crate::engine::panel_selection_colors::{
    self as panel_selection_colors, InteractionLock, SelectionColorsAction, SelectionColorsHost,
    SelectionColorsModel, SelectionColorsState, SelectionColorsStateHandle,
};
use crate::engine::panel_stroke::{
    self as panel_stroke, StrokeAction, StrokeHost, StrokeModel, StrokePanelState,
};
use crate::engine::panel_styles::{
    self as panel_styles, StylesAction, StylesHost, StylesModel, StylesPanelState,
};
use crate::engine::panel_typography::{
    self as panel_typography, TypographyAction, TypographyHost, TypographyModel,
    TypographyPanelState,
};
use crate::engine::panel_variables::{
    self as panel_variables, VariablesAction, VariablesHost, VariablesModel, VariablesPanelState,
};
use crate::engine::panel_vector;
use crate::engine::panel_versions::{
    self as panel_versions, VersionCommand, VersionsHost, VersionsModel, VersionsPanelState,
};
use crate::engine::widget_field_math;
use crate::engine::widget_popover;
use crate::engine::widget_property_rows::{Copied, Highlight, PropertyKind};
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

/// The word for a property the selected objects disagree about.
///
/// `selection.md` is explicit that this is a state and not a number: a sidebar
/// "shows a value when uniform and a 'mixed' state otherwise". Reusing one word
/// everywhere is what makes that true across every section rather than only in
/// the one that remembers.
const MIXED: &str = "Mixed";

/// The word for a property nobody has set.
const UNSET: &str = "None";

/// The word for a layout property nobody has set.
///
/// The engine's word for it, not the panel's. A paint nobody filled is "None"
/// here, but the layout section reads the engine's own model, and a gap that
/// is not there is "Not set" — the same word the engine's own panel uses for a
/// value it does not have.
const NOT_SET: &str = "Not set";

/// The word for a gap the flow makes up rather than the user typing.
///
/// The engine's own word: a layout whose items are spread by the free space
/// has no gap of its own, and says so rather than showing a number that is
/// not in use.
const AUTO: &str = "Auto";

/// The mark for a number that exists but has no value to print.
const NO_VALUE: &str = "—";

/// Why a geometry field on a mixed selection is read-only.
///
/// A number here would have to be an average, and an average is a position the
/// user never chose. The field says so instead of showing one.
const MIXED_GEOMETRY: &str = "Mixed selection has no agreed position";

/// Why a stroke width is unavailable when there is no stroke.
const NO_STROKE: &str = "No stroke to be wide";

// ═══════════════════════════════════════════════════════════════════════════
// Sections
// ═══════════════════════════════════════════════════════════════════════════

/// How many collapsible sections the Inspector can have.
///
/// Fixed rather than growable, so a section's slot can be baked into the click
/// closure that toggles it.
pub const SECTION_COUNT: usize = 14;

/// A collapsible section, addressed by a slot.
///
/// The *name* of a section travels with the call and the slot is what a click
/// writes, so a section can never collapse the wrong one by being renamed or
/// moved. The slot is private: only the constants below can name one, so adding
/// a section without giving it a slot is a compile error rather than an index
/// panic inside a render, where nothing can catch it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SectionSlot(usize);

impl SectionSlot {
    pub const POSITION: Self = Self(0);
    pub const LAYOUT: Self = Self(1);
    pub const APPEARANCE: Self = Self(2);
    pub const TYPOGRAPHY: Self = Self(3);
    pub const EFFECTS: Self = Self(4);
    pub const EXPORT: Self = Self(5);
    pub const STYLES: Self = Self(6);
    pub const VARIABLES: Self = Self(7);
    pub const ASSETS: Self = Self(8);
    pub const A11Y: Self = Self(9);
    pub const SCALE: Self = Self(10);
    pub const SELECTION_COLORS: Self = Self(12);
    pub const VERSIONS: Self = Self(13);
    /// The Arrange section: alignment, order, distribution and booleans.
    pub const ARRANGE: Self = Self(11);

    fn index(self) -> usize {
        debug_assert!(
            self.0 < SECTION_COUNT,
            "section slot {} is past the {} sections",
            self.0,
            SECTION_COUNT
        );
        self.0
    }
}

/// Which sections are collapsed.
///
/// One flag per slot, in section order. Collapsed is presentation only: it is
/// never in the document, and collapsing a section cannot change what any row
/// says.
#[derive(Clone, Copy, Debug)]
pub struct Sections {
    collapsed: [bool; SECTION_COUNT],
}

impl Default for Sections {
    fn default() -> Self {
        Self::new()
    }
}

impl Sections {
    pub const fn new() -> Self {
        Self {
            collapsed: [false; SECTION_COUNT],
        }
    }

    pub fn is_collapsed(&self, slot: SectionSlot) -> bool {
        self.collapsed[slot.index()]
    }

    pub fn toggle(&mut self, slot: SectionSlot) {
        self.collapsed[slot.index()] = !self.collapsed[slot.index()];
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Availability
// ═══════════════════════════════════════════════════════════════════════════

/// Whether a control can be used on the selection in front of it, and why not.
///
/// The reason is not decoration. Affinity's own rule is that an action which
/// does not apply is *disabled* rather than silently absent, and Figma's is that
/// a property with no meaning for this layer says so — vertical text alignment
/// only works on fixed-size text layers. A row that cannot answer these three
/// questions has no way to tell the truth about itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    /// The control works here.
    Supported,
    /// The control is real and has a value, but does not apply to this
    /// selection right now. The value stays readable.
    Disabled(&'static str),
}

impl Availability {
    pub fn is_editable(self) -> bool {
        matches!(self, Self::Supported)
    }

    /// Why this control cannot be used, in the words the panel shows.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Supported => None,
            Self::Disabled(reason) => Some(reason),
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Numbers
// ═══════════════════════════════════════════════════════════════════════════

/// How many decimal places a number is written with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    /// Whole units.
    Whole,
    /// Whole units, or one decimal place when the value is not whole.
    Tenth,
}

impl Precision {
    fn decimals(self) -> usize {
        match self {
            Self::Whole => 0,
            Self::Tenth => 1,
        }
    }
}

/// Everything about a number that is not its value.
///
/// Held in one place so that "pixels", "a proportion" and "a length with a
/// floor" cannot each invent their own rounding, their own suffix, or their own
/// idea of what a drag step is. The unit the user reads is `scale` away from
/// the unit the document stores, which is the only reason opacity needs a spec at
/// all rather than a special case.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NumberSpec {
    /// How far one pixel of drag moves the value, in display units.
    pub step: f32,
    /// The finest step a drag may stop on, in display units.
    ///
    /// A drag that could settle between two values that read the same would make
    /// the field flicker, so a scrub lands on the quantum rather than wherever
    /// the pointer happened to be.
    pub step_quantum: f32,
    pub precision: Precision,
    /// Appended to the formatted number: `%`, or nothing.
    pub suffix: &'static str,
    /// Display units per stored unit. 100 for a proportion stored as 0 to 1.
    pub scale: f32,
    /// The display-unit floor this property cannot go below, if it has one.
    pub min: Option<f32>,
    pub max: Option<f32>,
}

impl NumberSpec {
    /// A length in pixels, with a floor.
    ///
    /// A floor of `None` is a position, which may sit off the left edge. A floor
    /// of one pixel is a size, because a zero-sized box cannot be hit again, so
    /// shrinking one to nothing would make it unrecoverable rather than small.
    const fn length(min: Option<f32>) -> Self {
        Self {
            step: 1.0,
            step_quantum: 1.0,
            precision: Precision::Tenth,
            suffix: "",
            scale: 1.0,
            min,
            max: None,
        }
    }

    /// A proportion from 0 to 100, stored as 0 to 1.
    const fn percent() -> Self {
        Self {
            step: 1.0,
            step_quantum: 1.0,
            precision: Precision::Whole,
            suffix: "%",
            scale: 100.0,
            min: Some(0.0),
            max: Some(100.0),
        }
    }

    /// A count of things: whole numbers, and at least one.
    ///
    /// A count is not a length, so it does not take a decimal place: half a
    /// column is not a column.
    const fn count() -> Self {
        Self {
            step: 1.0,
            step_quantum: 1.0,
            precision: Precision::Whole,
            suffix: "",
            scale: 1.0,
            min: Some(1.0),
            max: None,
        }
    }

    /// The value as the user reads it.
    pub fn display(self, stored: f32) -> f32 {
        stored * self.scale
    }

    /// What the user typed, back into the unit the document stores.
    pub fn stored(self, typed: f32) -> f32 {
        typed / self.scale
    }

    /// How much one pixel of drag moves the value, in stored units.
    fn drag_step(self) -> f32 {
        self.step / self.scale
    }

    /// Keep a display value inside this property's own range.
    pub fn clamp_display(self, display: f32) -> f32 {
        let display = match self.min {
            Some(min) => display.max(min),
            None => display,
        };
        match self.max {
            Some(max) => display.min(max),
            None => display,
        }
    }

    /// Round a display value onto the quantum a drag may stop on.
    pub fn snap(self, display: f32) -> f32 {
        if self.step_quantum <= 0.0 {
            return display;
        }
        (display / self.step_quantum).round() * self.step_quantum
    }
}

/// The bare number, in the units the user reads, with no unit attached.
///
/// This is what a field being typed holds. The unit is decoration the field adds
/// when it is not being edited: a buffer that carried `%` would not parse, so
/// the arrows would stop working the moment a value was typed.
fn bare_number(display: f32, spec: NumberSpec) -> String {
    let decimals = spec.precision.decimals();
    let text = format!("{display:.decimals$}");
    // `12.0` is not a different number from `12`, and a panel that spells it two
    // ways makes the eye do the comparison instead of the model.
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

/// The one way a number is written.
///
/// Geometry, radius, stroke width, opacity and font size all render through
/// here, so the panel cannot end up with two rounding rules for two kinds of
/// value — which is what it had, and why `0` meant different things in
/// different rows.
pub fn format_number(value: f32, spec: NumberSpec) -> String {
    let display = spec.clamp_display(spec.display(value));
    if spec.suffix.is_empty() {
        bare_number(display, spec)
    } else {
        format!("{}{}", bare_number(display, spec), spec.suffix)
    }
}

/// The words a number field uses for the states its value can be in.
///
/// The panel's own numbers say "—" for a value nobody set and "Mixed" for a
/// disagreement. A layout number has the engine's words instead: a gap the
/// flow makes up is "Auto", and a padding nobody has set is "Not set".
///
/// One place for the words, so the layout section and the rest of the panel
/// cannot drift into two vocabularies for the same three states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NumberWords {
    /// The word for a value nobody has set.
    unset: &'static str,
    /// The word for a disagreement.
    mixed: &'static str,
    /// A word that stands in for the value entirely.
    ///
    /// `Some("Auto")` for a gap the layout makes up: the gap is not a number
    /// the user typed, so a number there would be a number nobody chose.
    automatic: Option<&'static str>,
}

impl NumberWords {
    /// The panel's own words.
    const fn panel() -> Self {
        Self {
            unset: NO_VALUE,
            mixed: MIXED,
            automatic: None,
        }
    }

    /// The engine's words, for the layout section.
    const fn layout() -> Self {
        Self {
            unset: NOT_SET,
            mixed: MIXED,
            automatic: None,
        }
    }

    /// The word this field shows for a value.
    fn shown(self, value: Fold<f32>, spec: NumberSpec) -> String {
        match value {
            Fold::One(number) => match self.automatic {
                Some(word) => word.to_owned(),
                None => format_number(number, spec),
            },
            Fold::Unset => self.unset.to_owned(),
            Fold::Mixed => self.mixed.to_owned(),
        }
    }
}

/// A number being typed into a field.
///
/// A buffer, not a second copy of the property: the value becomes real only when
/// Enter hands it to the engine as one semantic operation, exactly as a layer
/// rename does. The buffer and its selection are [`TextDraft`]'s grammar, the
/// one convention every product in the corpus uses: the value the user sees
/// arrives selected, so the first keystroke replaces it rather than appending
/// to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NumberEdit {
    pub focus: Focus,
    draft: TextDraft,
}

/// What a keystroke did to an open number field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditEffect {
    /// The buffer changed; the field is still open.
    Continue,
    /// The field closed and this text should be committed, if it parses.
    Commit(String),
    /// The field closed and nothing should reach the document.
    Abandon,
}

impl NumberEdit {
    /// The text as typed.
    pub fn text(&self) -> &str {
        self.draft.text()
    }

    /// Open a field for typing, with its current text selected.
    pub fn editing(focus: Focus, current: String) -> Self {
        Self {
            focus,
            draft: TextDraft::selected(current),
        }
    }

    pub fn buffer(&self) -> &str {
        self.draft.text()
    }

    /// Apply one keystroke to the open field.
    ///
    /// The whole grammar in one pure function, because it is a grammar: Enter
    /// commits, Escape abandons without touching the document, the first
    /// printable key replaces the selected text, and a modifier combination is
    /// an editor shortcut rather than a character. The field draws no caret, so
    /// the keys that would move one are swallowed rather than applied.
    pub fn apply_key(&mut self, key: &str) -> EditEffect {
        match self.draft.handle_field_key(key) {
            KeyOutcome::Commit => EditEffect::Commit(self.draft.take()),
            KeyOutcome::Cancel => {
                self.draft.cancel();
                EditEffect::Abandon
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => EditEffect::Continue,
        }
    }

    /// Move the typed value by whole steps while the field is open.
    ///
    /// Only when the buffer is a number. An arrow pressed in the middle of
    /// typing `-` or `1.` must not silently drop the digits the user entered,
    /// so a buffer that does not parse simply keeps the key.
    pub fn nudge(&mut self, delta: f32) -> bool {
        let Ok(current) = self.draft.text().trim().parse::<f32>() else {
            return false;
        };
        // `"NaN"` and `"inf"` parse but are not values the field can hold: the
        // commit path rejects them, and a nudge must agree rather than write one.
        if !current.is_finite() {
            return false;
        }
        // The buffer already holds what the user reads, so the step is added in
        // those units and no scale conversion happens here.
        let spec = self.focus.property.spec();
        self.draft
            .set_text(bare_number(spec.clamp_display(current + delta), spec));
        true
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Scrubbing
// ═══════════════════════════════════════════════════════════════════════════

/// A continuous edit in progress.
///
/// The value is a pure function of the value the gesture started at and how far
/// the pointer has moved. Nothing accumulates frame to frame, which is what
/// `transformation.md` asks for and what makes the gesture safe to re-derive on
/// any frame: a dropped pointer event cannot leave the field disagreeing with
/// the document, because the field is not remembering where it was.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrub {
    property: Property,
    object: model::EngineObjectId,
    /// The box the layer had when the drag started. It remembers where the box
    /// was, which is the only way a drag can be re-derived from its first pixel.
    before: model::Geometry,
    start_x: f32,
    start_value: f32,
}

impl Scrub {
    /// Open a scrub against a gesture the engine has already started.
    ///
    /// The baseline is read from the gesture rather than from the widget, and
    /// the widget is not asked at all: by the time the pointer goes down it may
    /// already have moved into the field, so anything read here would be late.
    pub fn begin(
        property: Property,
        object: model::EngineObjectId,
        before: model::Geometry,
        start_x: f32,
    ) -> Self {
        Self {
            property,
            object,
            before,
            start_x,
            start_value: property.read_geometry(before),
        }
    }

    /// Where the field should read, given where the pointer is.
    pub fn value_at(&self, screen_x: f32, spec: NumberSpec) -> f32 {
        let dragged = self.start_value + (screen_x - self.start_x) * spec.drag_step();
        spec.snap(spec.clamp_display(spec.display(dragged)))
    }

    /// The box this scrub is describing, given where the pointer is.
    pub fn geometry_at(&self, screen_x: f32) -> model::Geometry {
        self.property
            .write(self.before, self.value_at(screen_x, self.property.spec()))
    }

    pub fn property(&self) -> Property {
        self.property
    }

    pub fn object(&self) -> model::EngineObjectId {
        self.object
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Properties
// ═══════════════════════════════════════════════════════════════════════════

/// One property the Inspector can show, named by what it means.
///
/// Not by where it is drawn and not by which section holds it. Adding rotation,
/// a corner-radius pair, a constraint or an alignment is a new variant here plus
/// a row that uses it: the read, the write, the spec and the element id all come
/// from this one declaration, and none of them reach into the engine.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Property {
    X,
    Y,
    Width,
    Height,
    BorderRadius,
    Opacity,
    StrokeWidth,
    FontSize,
    /// The gap between the items of an auto layout.
    Gap,
    /// The gap between the wrapped rows or columns of an auto layout.
    CrossGap,
    /// The padding on the left and the right of an auto layout.
    PaddingHorizontal,
    /// The padding at the top and the bottom of an auto layout.
    PaddingVertical,
    /// The padding at the top of an auto layout.
    #[allow(
        dead_code,
        reason = "the inspector surfaces padding as H/V today; the per-side edit already exists in the model"
    )]
    PaddingTop,
    /// The padding on the right of an auto layout.
    #[allow(
        dead_code,
        reason = "the inspector surfaces padding as H/V today; the per-side edit already exists in the model"
    )]
    PaddingRight,
    /// The padding at the bottom of an auto layout.
    #[allow(
        dead_code,
        reason = "the inspector surfaces padding as H/V today; the per-side edit already exists in the model"
    )]
    PaddingBottom,
    /// The padding on the left of an auto layout.
    #[allow(
        dead_code,
        reason = "the inspector surfaces padding as H/V today; the per-side edit already exists in the model"
    )]
    PaddingLeft,
    /// The number of columns in a grid auto layout.
    GridColumns,
    /// The number of rows in a grid auto layout.
    GridRows,
    /// The smallest width the parent layout gives the layer.
    MinWidth,
    /// The largest width.
    MaxWidth,
    /// The smallest height.
    MinHeight,
    /// The largest height.
    MaxHeight,
    /// How many grid columns the layer spans.
    GridColumnSpan,
    /// How many grid rows it spans.
    GridRowSpan,
    /// One grid track: its axis and index, and the sizing its field edits.
    Track {
        axis: model::TrackAxis,
        index: usize,
        sizing: model::TrackSizing,
    },
    /// The grid column the layer is anchored to.
    GridColumn,
    /// The grid row.
    GridRow,
    /// The horizontal spacing between the selection's tracks.
    SpacingH,
    /// The vertical spacing between them.
    SpacingV,
}

impl Property {
    /// The property of one spacing axis.
    pub fn spacing(axis: SpacingAxis) -> Self {
        match axis {
            SpacingAxis::Horizontal => Self::SpacingH,
            SpacingAxis::Vertical => Self::SpacingV,
        }
    }

    /// The spacing axis this property edits, if it is one.
    pub fn spacing_axis(self) -> Option<SpacingAxis> {
        match self {
            Self::SpacingH => Some(SpacingAxis::Horizontal),
            Self::SpacingV => Some(SpacingAxis::Vertical),
            _ => None,
        }
    }
}

/// Which axis of the selection's spacing a field edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpacingAxis {
    Horizontal,
    Vertical,
}

impl SpacingAxis {
    /// The name the engine's `arrange.spacing` takes it by.
    fn key(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }

    /// The letter the field shows.
    fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "H",
            Self::Vertical => "V",
        }
    }
}

impl Property {
    /// The short label that fits inside a boxed field.
    ///
    /// Rows that have room for a word pass their own label instead; this is the
    /// abbreviated form for the two-up geometry boxes, where `Width` would not
    /// fit beside a value.
    pub fn label(self) -> &'static str {
        match self {
            Self::SpacingH => "H",
            Self::SpacingV => "V",
            Self::X => "X",
            Self::Y => "Y",
            Self::Width => "W",
            Self::Height => "H",
            Self::BorderRadius => "Radius",
            Self::Opacity => "Opacity",
            Self::StrokeWidth => "Width",
            Self::FontSize => "Size",
            Self::Gap => "Gap",
            Self::CrossGap => "Gap",
            // The panel is 264 points wide, and a padding field has to fit
            // beside its neighbour with the value in it: "Padding H" and "Not
            // set" together are wider than the row, and a clipped value is a
            // value the user cannot read.
            Self::PaddingHorizontal => "Pad H",
            Self::PaddingVertical => "Pad V",
            Self::PaddingTop => "Pad T",
            Self::PaddingRight => "Pad R",
            Self::PaddingBottom => "Pad B",
            Self::PaddingLeft => "Pad L",
            Self::GridColumns => "Columns",
            Self::GridRows => "Rows",
            Self::MinWidth => "Min W",
            Self::MaxWidth => "Max W",
            Self::MinHeight => "Min H",
            Self::MaxHeight => "Max H",
            Self::GridColumnSpan => "Col span",
            Self::GridRowSpan => "Row span",
            Self::Track { .. } => "Track",
            Self::GridColumn => "Column",
            Self::GridRow => "Row",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::SpacingH => "spacing-h",
            Self::SpacingV => "spacing-v",
            Self::X => "x",
            Self::Y => "y",
            Self::Width => "width",
            Self::Height => "height",
            Self::MinWidth => "min-width",
            Self::MaxWidth => "max-width",
            Self::MinHeight => "min-height",
            Self::MaxHeight => "max-height",
            Self::GridColumnSpan => "grid-column-span",
            Self::GridRowSpan => "grid-row-span",
            Self::Track { .. } => "track",
            Self::GridColumn => "grid-column",
            Self::GridRow => "grid-row",
            Self::BorderRadius => "radius",
            Self::Opacity => "opacity",
            Self::StrokeWidth => "stroke-width",
            Self::FontSize => "font-size",
            Self::Gap => "gap",
            Self::CrossGap => "cross-gap",
            Self::PaddingHorizontal => "padding-h",
            Self::PaddingVertical => "padding-v",
            Self::PaddingTop => "padding-t",
            Self::PaddingRight => "padding-r",
            Self::PaddingBottom => "padding-b",
            Self::PaddingLeft => "padding-l",
            Self::GridColumns => "grid-columns",
            Self::GridRows => "grid-rows",
        }
    }

    /// The element id for this property's control.
    ///
    /// Keyed by name and by object, never by position in a section, so adding a
    /// property between two others cannot leave one field's element state behind
    /// on another's control.
    pub fn control_id(self, object: Option<model::EngineObjectId>) -> SharedString {
        SharedString::from(format!(
            "inspector-{}",
            match object {
                // A track is one of many on its axis, so the axis and index are
                // part of its name.
                Some(object) => match self {
                    Self::Track { axis, index, .. } => {
                        format!("{}-track-{}-{index}", object.0, axis.key())
                    }
                    _ => format!("{}-{}", object.0, self.slug()),
                },
                None => format!("selection-{}", self.slug()),
            }
        ))
    }

    /// Whether this property lives in the object's box rather than in its paint.
    pub fn is_geometry(self) -> bool {
        self.box_property().is_some()
    }

    /// The box property this is, when it is one.
    ///
    /// `None` for a property of the paint: those are written with a style edit
    /// rather than with a key of the box.
    pub fn box_property(self) -> Option<model::BoxProperty> {
        match self {
            Self::SpacingH | Self::SpacingV => None,
            Self::X => Some(model::BoxProperty::X),
            Self::Y => Some(model::BoxProperty::Y),
            Self::Width => Some(model::BoxProperty::Width),
            Self::Height => Some(model::BoxProperty::Height),
            Self::BorderRadius
            | Self::Opacity
            | Self::StrokeWidth
            | Self::FontSize
            | Self::Gap
            | Self::CrossGap
            | Self::PaddingHorizontal
            | Self::PaddingVertical
            | Self::PaddingTop
            | Self::PaddingRight
            | Self::PaddingBottom
            | Self::PaddingLeft
            | Self::GridColumns
            | Self::GridRows
            | Self::MinWidth
            | Self::MaxWidth
            | Self::MinHeight
            | Self::MaxHeight
            | Self::GridColumnSpan
            | Self::GridRowSpan
            | Self::Track { .. }
            | Self::GridColumn
            | Self::GridRow => None,
        }
    }

    /// Whether this property has a horizontal axis the arrow keys can move it
    /// along.
    pub fn is_horizontal(self) -> bool {
        matches!(self, Self::X | Self::Width)
    }

    /// Whether this property can be driven continuously.
    ///
    /// Only geometry can today, because only geometry has an operation that
    /// records a change when the user lets go rather than on every frame. A
    /// field without one gets typing and presets instead of a scrub that would
    /// record an operation per pointer movement — the widget is the same either
    /// way; only the affordance differs.
    pub fn is_continuous(self) -> bool {
        self.is_geometry()
    }

    /// How this property is written down for one object.
    ///
    /// `None` is a real answer, not missing data: it is how "nobody authored a
    /// font size" stays distinguishable from "the font size is zero".
    pub fn read(self, object: &model::DesignObject) -> Option<f32> {
        match self {
            Self::SpacingH | Self::SpacingV => None,
            Self::X => Some(object.position.x),
            Self::Y => Some(object.position.y),
            Self::Width => Some(object.size.width),
            Self::Height => Some(object.size.height),
            // `None` when the corners disagree: one radius field cannot show a
            // radius the user never chose.
            Self::BorderRadius => object.border_radius,
            Self::Opacity => Some(object.opacity),
            // A width with no stroke is not a width of zero. Keeping the two
            // apart is what lets the panel disable the field with a reason
            // instead of inviting the user to author a stroke that is not there.
            Self::StrokeWidth => object.stroke.map(|stroke| stroke.width),
            Self::FontSize => object.font_size,
            // The layout's numbers belong to the frame's auto layout. A frame
            // without one has no gap at all, which is not a gap of zero: the
            // engine's model says the layout is not there, and so does this.
            Self::Gap => object.auto_layout.map(|layout| layout.gap),
            Self::CrossGap => object.auto_layout.map(|layout| layout.cross_gap),
            // The two sides that have to agree for one number to stand for
            // them. Sides that disagree are a disagreement, not an absence.
            Self::PaddingHorizontal => object
                .auto_layout
                .and_then(|layout| agreeing(layout.padding[3], layout.padding[1])),
            Self::PaddingVertical => object
                .auto_layout
                .and_then(|layout| agreeing(layout.padding[0], layout.padding[2])),
            Self::PaddingTop => object.auto_layout.map(|layout| layout.padding[0]),
            Self::PaddingRight => object.auto_layout.map(|layout| layout.padding[1]),
            Self::PaddingBottom => object.auto_layout.map(|layout| layout.padding[2]),
            Self::PaddingLeft => object.auto_layout.map(|layout| layout.padding[3]),
            Self::GridColumns => object.auto_layout.map(|layout| layout.grid_columns as f32),
            Self::GridRows => object.auto_layout.map(|layout| layout.grid_rows as f32),
            Self::MinWidth => object.min_w,
            Self::MaxWidth => object.max_w,
            Self::MinHeight => object.min_h,
            Self::MaxHeight => object.max_h,
            Self::GridColumnSpan => Some(object.column_span),
            Self::GridRowSpan => Some(object.row_span),
            Self::Track { axis, index, .. } => match axis {
                model::TrackAxis::Columns => object.column_tracks.get(index),
                model::TrackAxis::Rows => object.row_tracks.get(index),
            }
            .map(|track| track.value as f32),
            Self::GridColumn => object.grid_column.map(|column| column as f32 + 1.0),
            Self::GridRow => object.grid_row.map(|row| row as f32 + 1.0),
        }
    }

    /// How this property is spelled for one geometry.
    ///
    /// Every variant is named, including the ones that have no place in a box.
    /// A wildcard here used to answer `0.0` for anything it did not recognise,
    /// so a property added later would read zero rather than fail to compile —
    /// and a field showing `0` for a property it has never heard of looks like a
    /// real value. Naming them makes the compiler the thing that notices.
    fn read_geometry(self, geometry: model::Geometry) -> f32 {
        match self {
            Self::SpacingH | Self::SpacingV => 0.0,
            Self::X => geometry.position.x,
            Self::Y => geometry.position.y,
            Self::Width => geometry.size.width,
            Self::Height => geometry.size.height,
            // Paint, typography and layout properties are not box numbers. The
            // panel only asks for geometry where `is_continuous` is true, which
            // is exactly the geometry set, so this arm is unreachable from the
            // panel today — and saying so explicitly is what keeps a new
            // property from inheriting a silent zero.
            Self::BorderRadius
            | Self::Opacity
            | Self::StrokeWidth
            | Self::FontSize
            | Self::Gap
            | Self::CrossGap
            | Self::PaddingHorizontal
            | Self::PaddingVertical
            | Self::PaddingTop
            | Self::PaddingRight
            | Self::PaddingBottom
            | Self::PaddingLeft
            | Self::GridColumns
            | Self::GridRows
            | Self::MinWidth
            | Self::MaxWidth
            | Self::MinHeight
            | Self::MaxHeight
            | Self::GridColumnSpan
            | Self::GridRowSpan
            | Self::Track { .. }
            | Self::GridColumn
            | Self::GridRow => 0.0,
        }
    }

    /// The same geometry with this property replaced.
    ///
    /// A size cannot go below one pixel however the value arrived: a zero-sized
    /// box cannot be clicked again, so shrinking one to nothing would make it
    /// unrecoverable rather than small. The spec stops the user being offered
    /// the value; this is the document's own guarantee that it cannot happen.
    pub fn write(self, geometry: model::Geometry, value: f32) -> model::Geometry {
        let mut next = geometry;
        match self {
            Self::X => next.position.x = value,
            Self::Y => next.position.y = value,
            Self::Width => next.size.width = floor_size(value),
            Self::Height => next.size.height = floor_size(value),
            // As in `read_geometry`: named rather than wildcard, so writing a
            // number into a property with no box to write it into has to be a
            // deliberate act instead of a silently ignored one.
            Self::BorderRadius
            | Self::Opacity
            | Self::StrokeWidth
            | Self::FontSize
            | Self::Gap
            | Self::CrossGap
            | Self::PaddingHorizontal
            | Self::PaddingVertical
            | Self::PaddingTop
            | Self::PaddingRight
            | Self::PaddingBottom
            | Self::PaddingLeft
            | Self::GridColumns
            | Self::GridRows
            | Self::MinWidth
            | Self::MaxWidth
            | Self::MinHeight
            | Self::MaxHeight
            | Self::GridColumnSpan
            | Self::GridRowSpan
            | Self::Track { .. }
            | Self::GridColumn
            | Self::GridRow
            | Self::SpacingH
            | Self::SpacingV => {}
        }
        next
    }

    /// The style edit this property commits as, if it is paint rather than
    /// geometry.
    pub fn style_edit(self, value: f32) -> Option<model::StyleEdit> {
        Some(match self {
            Self::SpacingH | Self::SpacingV => return None,
            Self::BorderRadius => model::StyleEdit::BorderRadius(value),
            Self::Opacity => model::StyleEdit::Opacity(value),
            Self::StrokeWidth => model::StyleEdit::StrokeWidth(value),
            Self::FontSize => model::StyleEdit::FontSize(value),
            // A geometry property commits a box command instead, so it has
            // no style edit. `None` is the real answer rather than a fallthrough:
            // naming the four is what makes a ninth variant a compile error here
            // instead of a property that quietly never commits.
            Self::X | Self::Y | Self::Width | Self::Height => return None,
            // A layout property commits a layout edit instead, for the same
            // reason.
            Self::Gap
            | Self::CrossGap
            | Self::PaddingHorizontal
            | Self::PaddingVertical
            | Self::PaddingTop
            | Self::PaddingRight
            | Self::PaddingBottom
            | Self::PaddingLeft
            | Self::GridColumns
            | Self::GridRows
            | Self::MinWidth
            | Self::MaxWidth
            | Self::MinHeight
            | Self::MaxHeight
            | Self::GridColumnSpan
            | Self::GridRowSpan
            | Self::Track { .. }
            | Self::GridColumn
            | Self::GridRow => return None,
        })
    }

    /// The layout edit this property commits as, if it is part of an auto
    /// layout rather than of the box or of the paint.
    pub fn layout_edit(self, value: f32) -> Option<model::LayoutEdit> {
        Some(match self {
            Self::SpacingH | Self::SpacingV => return None,
            Self::Gap => model::LayoutEdit::Gap(value),
            Self::CrossGap => model::LayoutEdit::CrossGap(value),
            Self::PaddingHorizontal => model::LayoutEdit::PaddingHorizontal(value),
            Self::PaddingVertical => model::LayoutEdit::PaddingVertical(value),
            Self::PaddingTop => model::LayoutEdit::PaddingTop(value),
            Self::PaddingRight => model::LayoutEdit::PaddingRight(value),
            Self::PaddingBottom => model::LayoutEdit::PaddingBottom(value),
            Self::PaddingLeft => model::LayoutEdit::PaddingLeft(value),
            Self::GridColumns => model::LayoutEdit::GridColumns(value),
            Self::GridRows => model::LayoutEdit::GridRows(value),
            Self::MinWidth => model::LayoutEdit::MinWidth(Some(value)),
            Self::MaxWidth => model::LayoutEdit::MaxWidth(Some(value)),
            Self::MinHeight => model::LayoutEdit::MinHeight(Some(value)),
            Self::MaxHeight => model::LayoutEdit::MaxHeight(Some(value)),
            Self::GridColumnSpan => model::LayoutEdit::GridColumnSpan(value),
            Self::GridRowSpan => model::LayoutEdit::GridRowSpan(value),
            Self::Track {
                axis,
                index,
                sizing,
            } => model::LayoutEdit::Track {
                axis,
                index,
                sizing: sizing.0,
                value: Some(value),
            },
            Self::GridColumn => {
                model::LayoutEdit::GridColumn(Some((value.max(1.0) - 1.0).round() as u32))
            }
            Self::GridRow => {
                model::LayoutEdit::GridRow(Some((value.max(1.0) - 1.0).round() as u32))
            }
            // Everything else commits a box command or a style edit, so it has
            // no layout edit. `None` is the real answer rather than a
            // fallthrough: naming the rest is what makes a seventh layout
            // variant a compile error here instead of a property that quietly
            // never commits.
            Self::X
            | Self::Y
            | Self::Width
            | Self::Height
            | Self::BorderRadius
            | Self::Opacity
            | Self::StrokeWidth
            | Self::FontSize => return None,
        })
    }

    pub fn spec(self) -> NumberSpec {
        match self {
            Self::SpacingH | Self::SpacingV => NumberSpec::length(Some(0.0)),
            // A position has no floor: a box may sit off the left edge.
            Self::X | Self::Y => NumberSpec::length(None),
            Self::Width | Self::Height => NumberSpec::length(Some(1.0)),
            Self::BorderRadius | Self::StrokeWidth => NumberSpec::length(Some(0.0)),
            // Zero is not a size anything can be, so a font size has a floor
            // even though nothing about the renderer requires one.
            Self::FontSize => NumberSpec::length(Some(1.0)),
            Self::Opacity => NumberSpec::percent(),
            // A gap or a padding is a distance and cannot be negative.
            Self::Gap
            | Self::CrossGap
            | Self::PaddingHorizontal
            | Self::PaddingVertical
            | Self::PaddingTop
            | Self::PaddingRight
            | Self::PaddingBottom
            | Self::PaddingLeft
            | Self::MinWidth
            | Self::MaxWidth
            | Self::MinHeight
            | Self::MaxHeight
            | Self::Track { .. } => NumberSpec::length(Some(0.0)),
            // A count of tracks is a whole number of things.
            Self::GridColumns
            | Self::GridRows
            | Self::GridColumnSpan
            | Self::GridRowSpan
            | Self::GridColumn
            | Self::GridRow => NumberSpec::count(),
        }
    }
}

/// The one number two sides agree on, when they agree.
///
/// The two sides of a padding that disagree are a disagreement, not an absence:
/// the padding is set, and the panel simply cannot show one number for it.
fn agreeing(first: f32, second: f32) -> Option<f32> {
    (first == second).then_some(first)
}

fn floor_size(value: f32) -> f32 {
    value.max(1.0)
}

/// Which property the keyboard is pointed at, and at what.
///
/// `object` names the box a geometry edit applies to. A paint edit applies to
/// whatever is selected and so carries no object at all rather than a convenient
/// one: a field that remembered an object it did not mean would be a bug waiting
/// for a selection change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Focus {
    pub object: Option<model::EngineObjectId>,
    pub property: Property,
}

/// Read a property across a whole selection.
///
/// The single place a number becomes a three-state value, so a property cannot
/// be shown with one selection rule in one row and another in the next.
fn selected_value(selected: &[model::DesignObject], property: Property) -> Fold<f32> {
    Fold::from_iter(selected.iter().map(|object| property.read(object)))
}

// ═══════════════════════════════════════════════════════════════════════════
// Paint
// ═══════════════════════════════════════════════════════════════════════════

/// Which paint a control owns. Every one of them has an off state, a colour,
/// and a place in the appearance or typography section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleProperty {
    Fill,
    Stroke,
    TextColor,
}

impl StyleProperty {
    pub fn slug(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
            Self::TextColor => "text-color",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fill => "Fill",
            Self::Stroke => "Stroke",
            Self::TextColor => "Text colour",
        }
    }

    /// The edit that applies, or removes, this paint.
    pub fn edit(self, color: Option<model::Color>) -> model::StyleEdit {
        match self {
            Self::Fill => model::StyleEdit::Fill(color),
            Self::Stroke => model::StyleEdit::Stroke(color),
            Self::TextColor => model::StyleEdit::TextColor(color),
        }
    }
}

/// A paint property as the selection presents it.
///
/// Two independent three-states, because "is this filled" and "what colour is
/// it" disagree on different selections and for different reasons. A row that
/// derived the colour's state from whether the paint was on would call a
/// half-filled selection uniform, which is the mistake the three-state model
/// exists to prevent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Paint {
    /// Whether the paint is applied at all.
    pub present: Fold<bool>,
    /// The colour it is applied with.
    pub color: Fold<model::Color>,
    /// The first colour the paint *is* applied with, even when the selection
    /// disagrees.
    ///
    /// Offered when switching the paint on for a selection that has none:
    /// "fill these with something" needs a colour, and this is the only one the
    /// selection actually has.
    pub representative: Option<model::Color>,
}

impl Paint {
    /// Read one paint across a selection.
    pub fn read(
        selected: &[model::DesignObject],
        read: impl Fn(&model::DesignObject) -> Option<model::Color>,
    ) -> Self {
        let color = Fold::from_iter(selected.iter().map(&read));
        Self {
            present: Fold::from_iter(selected.iter().map(|object| Some(read(object).is_some()))),
            color,
            representative: selected.iter().find_map(&read),
        }
    }

    /// What the colour trigger reads.
    pub fn label(&self) -> String {
        match self.color {
            Fold::One(color) => color_hex(color),
            Fold::Unset => UNSET.to_owned(),
            Fold::Mixed => MIXED.to_owned(),
        }
    }

    /// The colour to put on the swatch: the agreed one, else a representative,
    /// else the panel's own surface so an absent paint looks absent rather than
    /// looking like black.
    pub fn swatch(&self, fallback: u32) -> u32 {
        match self.color {
            Fold::One(color) => color.to_rgb(),
            _ => self.representative.map_or(fallback, model::Color::to_rgb),
        }
    }
}

pub fn color_hex(color: model::Color) -> String {
    color.to_hex()
}

// ═══════════════════════════════════════════════════════════════════════════
// Auto layout
// ═══════════════════════════════════════════════════════════════════════════

/// The index of the cell nothing is on.
///
/// The picker offers three cells on each axis, and a cell can be off because
/// the selection disagrees about where the items sit rather than because the
/// items sit at the end.
const NOTHING: i32 = -1;

/// The index that lights a whole axis.
///
/// An auto gap spreads the items along the whole main axis, so every cell on
/// that axis is on; wrapped lines spread across the flow light the whole cross
/// axis the same way.
const SPREAD: i32 = 9;

/// Why a layout row cannot be used on a layer that cannot hold a layout.
/// Why a layout control is disabled: the layer is in an instance.
const IN_INSTANCE: &str = "In an instance, this comes from the main component";

const NO_FRAME: &str = "Auto layout needs a frame";

/// Why a layout row cannot be used on a frame that has no auto layout.
const NO_AUTO_LAYOUT: &str = "This layer has no auto layout";

/// Why a layout row cannot be used on a selection that disagrees about it.
const MIXED_AUTO_LAYOUT: &str = "Mixed selection has no agreed auto layout";

/// What the selection's auto layout says.
///
/// One fold per property, so a disagreement is a disagreement about *that*
/// property: two frames that flow the same way but space their children
/// differently agree about the direction and disagree about the gap.
///
/// The three states come from the engine's model rather than from a flag the
/// panel keeps: a frame with no auto layout has no gap, no padding and no
/// alignment at all, which is not the same as a gap of zero.
#[derive(Clone, Debug)]
struct LayoutState {
    /// Whether the selected layers have an auto layout.
    present: Fold<bool>,
    mode: Fold<model::LayoutMode>,
    wrap: Fold<bool>,
    gap: Fold<f32>,
    cross_gap: Fold<f32>,
    padding_horizontal: Fold<f32>,
    padding_vertical: Fold<f32>,
    main_align: Fold<model::MainAlign>,
    cross_align: Fold<model::CrossAlign>,
    content_align: Fold<model::ContentAlign>,
    grid_columns: Fold<f32>,
    grid_rows: Fold<f32>,
    sizing_h: Fold<figcraft_doc::Sizing>,
    sizing_v: Fold<figcraft_doc::Sizing>,
    constrain: Fold<bool>,
    min_w: Fold<f32>,
    max_w: Fold<f32>,
    min_h: Fold<f32>,
    max_h: Fold<f32>,
    column_span: Fold<f32>,
    row_span: Fold<f32>,
    align_h: Fold<figcraft_doc::CellAlign>,
    align_v: Fold<figcraft_doc::CellAlign>,
    column_tracks: Vec<figcraft_doc::GridTrack>,
    row_tracks: Vec<figcraft_doc::GridTrack>,
    grid_column: Fold<f32>,
    grid_row: Fold<f32>,
    strokes_included: Fold<bool>,
    reverse_z: Fold<bool>,
    /// The frames' clip setting, when the selection agrees on one.
    ///
    /// Clip belongs to the frame rather than to its auto layout, so
    /// [`Self::read`] cannot see it and leaves it empty: the section fills it
    /// in from the document. `None` is a disagreement, or no reading at all.
    clip: Option<bool>,
    width: Fold<f32>,
    height: Fold<f32>,
}

impl LayoutState {
    /// Read the auto layout of a selection.
    fn read(selected: &[model::DesignObject]) -> Self {
        let present = Fold::from_iter(
            selected
                .iter()
                .map(|object| Some(object.auto_layout.is_some())),
        );
        let numbers = |read: fn(&model::AutoLayout) -> f32| {
            Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.as_ref().map(read)),
            )
        };
        let padding = |read: fn(&model::AutoLayout) -> (f32, f32)| {
            Fold::from_iter(selected.iter().map(|object| {
                object.auto_layout.as_ref().and_then(|layout| {
                    let (first, second) = read(layout);
                    agreeing(first, second)
                })
            }))
        };
        Self {
            present,
            mode: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.as_ref().map(|layout| layout.mode)),
            ),
            wrap: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.as_ref().map(|layout| layout.wrap)),
            ),
            gap: numbers(|layout| layout.gap),
            cross_gap: numbers(|layout| layout.cross_gap),
            // The sides that disagree are a disagreement, not an absence: the
            // padding is there, and the panel cannot show one number for it.
            padding_horizontal: disagreeing(
                padding(|layout| (layout.padding[3], layout.padding[1])),
                present,
            ),
            padding_vertical: disagreeing(
                padding(|layout| (layout.padding[0], layout.padding[2])),
                present,
            ),
            main_align: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.as_ref().map(|layout| layout.main_align)),
            ),
            cross_align: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.as_ref().map(|layout| layout.cross_align)),
            ),
            content_align: Fold::from_iter(selected.iter().map(|object| {
                object
                    .auto_layout
                    .as_ref()
                    .map(|layout| layout.content_align)
            })),
            grid_columns: numbers(|layout| layout.grid_columns as f32),
            grid_rows: numbers(|layout| layout.grid_rows as f32),
            sizing_h: Fold::from_iter(selected.iter().map(|object| Some(object.sizing_h))),
            sizing_v: Fold::from_iter(selected.iter().map(|object| Some(object.sizing_v))),
            constrain: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| Some(object.constrain_proportions)),
            ),
            min_w: Fold::from_iter(selected.iter().map(|object| object.min_w)),
            max_w: Fold::from_iter(selected.iter().map(|object| object.max_w)),
            min_h: Fold::from_iter(selected.iter().map(|object| object.min_h)),
            max_h: Fold::from_iter(selected.iter().map(|object| object.max_h)),
            column_span: Fold::from_iter(selected.iter().map(|object| Some(object.column_span))),
            row_span: Fold::from_iter(selected.iter().map(|object| Some(object.row_span))),
            align_h: Fold::from_iter(selected.iter().map(|object| object.grid_align_h)),
            align_v: Fold::from_iter(selected.iter().map(|object| object.grid_align_v)),
            // The tracks are the grid frame's own, and the panel edits the one
            // the fields are read from.
            column_tracks: selected
                .first()
                .map(|object| object.column_tracks.clone())
                .unwrap_or_default(),
            row_tracks: selected
                .first()
                .map(|object| object.row_tracks.clone())
                .unwrap_or_default(),
            grid_column: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.grid_column.map(|column| column as f32 + 1.0)),
            ),
            grid_row: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.grid_row.map(|row| row as f32 + 1.0)),
            ),
            strokes_included: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.map(|layout| layout.strokes_included)),
            ),
            reverse_z: Fold::from_iter(
                selected
                    .iter()
                    .map(|object| object.auto_layout.map(|layout| layout.reverse_z)),
            ),
            clip: None,
            width: Fold::from_iter(selected.iter().map(|object| Some(object.size.width))),
            height: Fold::from_iter(selected.iter().map(|object| Some(object.size.height))),
        }
    }

    /// Fill in the frames' clip setting, which a layout reading cannot see.
    ///
    /// Clip is a property of the frame, not of its auto layout, so it is read
    /// from the document by the section that shows it rather than folded from
    /// [`model::DesignObject`], which does not carry it.
    fn with_clip(mut self, clip: Option<bool>) -> Self {
        self.clip = clip;
        self
    }

    /// Whether the flow wraps.
    ///
    /// A grid has no wrap: its tracks are its lines.
    fn wraps(&self) -> bool {
        self.wrap == Fold::One(true) && !self.is_grid()
    }

    /// Whether the flow is a grid.
    fn is_grid(&self) -> bool {
        self.mode == Fold::One(model::LayoutMode::Grid)
    }

    /// Whether the items are spread along the main axis by the free space.
    fn auto_gap(&self) -> bool {
        matches!(self.main_align, Fold::One(align) if align.is_auto_gap())
    }

    /// Whether the wrapped lines are spread across the flow.
    fn spread_lines(&self) -> bool {
        !self.is_grid()
            && self.wrap == Fold::One(true)
            && self.content_align == Fold::One(model::ContentAlign::SpaceBetween)
    }
}

/// A padding whose sides disagree is a disagreement, not an absence.
///
/// Only when there is an auto layout to disagree about: a frame without one
/// has no padding at all, and that is a different answer.
fn disagreeing(value: Fold<f32>, present: Fold<bool>) -> Fold<f32> {
    match present {
        Fold::One(true) => match value {
            Fold::Unset => Fold::Mixed,
            other => other,
        },
        _ => value,
    }
}

/// Whether the layout rows can be used, and why not.
///
/// The engine's own rules: an auto layout needs a frame, and a gap belongs to
/// a frame that has one. A frame without one is offered the button that adds
/// it, rather than a control that would add one as a side effect of a number.
fn layout_availability(state: &LayoutState, frames: bool) -> Availability {
    if !frames {
        return Availability::Disabled(NO_FRAME);
    }
    match state.present {
        Fold::One(true) => Availability::Supported,
        // Agreement that there is no auto layout, and no reading at all, are
        // the same answer here: there is no layout to put a gap in.
        Fold::One(false) | Fold::Unset => Availability::Disabled(NO_AUTO_LAYOUT),
        Fold::Mixed => Availability::Disabled(MIXED_AUTO_LAYOUT),
    }
}

/// The word the strokes setting shows for its value.
fn strokes_word(value: Fold<bool>) -> &'static str {
    match value {
        Fold::One(true) => "Included",
        Fold::One(false) => "Excluded",
        Fold::Mixed => MIXED,
        Fold::Unset => NOT_SET,
    }
}

/// The word the canvas stacking setting shows for its value.
fn stacking_word(value: Fold<bool>) -> &'static str {
    match value {
        Fold::One(true) => "First on top",
        Fold::One(false) => "Last on top",
        Fold::Mixed => MIXED,
        Fold::Unset => NOT_SET,
    }
}

/// Which layout menu is open, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutMenu {
    /// How the gap between the items is made.
    GapMode,
    /// How the gap between the wrapped lines is made.
    CrossGapMode,
}

/// One cell of the alignment picker.
///
/// Where it sits in the grid, whether it is on, and which way the flow runs —
/// the three things that decide what the cell means and what it draws.
#[derive(Clone, Copy, Debug)]
struct AlignmentCell {
    /// The main axis's cell: 0 is the start, 1 the middle, 2 the end.
    main: i32,
    /// The cross axis's cell, the same way.
    cross: i32,
    /// Whether the selection agrees this is where the items sit.
    on: bool,
    /// Whether the flow runs across rather than down.
    horizontal: bool,
}

// ═══════════════════════════════════════════════════════════════════════════
// The layer name
// ═══════════════════════════════════════════════════════════════════════════

/// A layer name being edited.
///
/// A buffer, not a second name store: the name only becomes real when Enter
/// hands it to the engine as one semantic operation. Escape and an empty name
/// abandon it, leaving the document untouched.
struct RenameSession {
    id: model::EngineObjectId,
    buffer: String,
    select_all: bool,
}

/// What a key did to an open rename.
#[derive(Clone, Debug, PartialEq, Eq)]
enum RenameEffect {
    /// The buffer changed; the rename is still open.
    Continue,
    /// The rename closed and this name should be committed, if it is not empty.
    Commit(String),
    /// The rename closed and nothing should reach the document.
    Abandon,
}

impl RenameSession {
    /// Open a rename.
    ///
    /// An empty buffer is the right one when the user clicked the name: the
    /// caret is already where the text goes, and `select_all` still means the
    /// first keystroke replaces rather than appends.
    fn opening(id: model::EngineObjectId) -> Self {
        Self {
            id,
            buffer: String::new(),
            select_all: true,
        }
    }

    /// Open a rename on a name that already exists.
    fn replacing(id: model::EngineObjectId, buffer: String) -> Self {
        Self {
            id,
            buffer,
            select_all: true,
        }
    }

    /// Apply one keystroke to the open rename.
    ///
    /// The buffer and the selection are [`TextDraft`]'s grammar; Enter and
    /// Escape keep the rename's own meaning.
    fn apply_key(&mut self, key: &str) -> RenameEffect {
        match TextDraft::edit(&mut self.buffer, &mut self.select_all, key) {
            KeyOutcome::Commit => {
                let name = self.buffer.clone();
                self.close();
                RenameEffect::Commit(name)
            }
            KeyOutcome::Cancel => {
                self.close();
                RenameEffect::Abandon
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => RenameEffect::Continue,
        }
    }

    fn close(&mut self) {
        self.buffer.clear();
        self.select_all = false;
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The Inspector
// ═══════════════════════════════════════════════════════════════════════════

/// The Inspector.
///
/// Owns interaction state — which section is collapsed, which field the keyboard
/// is pointed at, what is being typed, what is being dragged — and owns no
/// document state at all. Every edit leaves through [`Inspector::commit_number`]
/// or [`Inspector::commit_paint`], which hand it to the engine.
pub struct Inspector {
    /// The engine canvas: the document this panel reads and writes.
    ///
    /// `None` until the shell attaches it: the shell builds the Inspector
    /// before it builds the engine canvas, so the two are joined afterwards by
    /// [`Inspector::set_engine_canvas`].
    engine: Option<Entity<EngineCanvas>>,
    /// A Check designs click waiting for the shell, which owns the dialog.
    check_designs_asked: bool,
    /// A colour profile click waiting for the shell, which owns the dialog.
    color_profile_asked: bool,
    /// The panel's drawn width, fitted to the window by the shell.
    width: f32,
    /// The effects section's own state. It is an ENTITY, because a field being
    /// typed into needs a focus handle and a keyboard.
    effects: Option<Entity<EffectsPanel>>,
    /// The components section's state: which of its menus is open.
    ///
    /// The section is a function, not an entity, so the state lives here and
    /// the section is handed a handle to it.
    components_state: Rc<RefCell<ComponentsPanelState>>,
    /// The export section's state: which row is being edited, and what is being
    /// typed into it.
    export_state: Rc<RefCell<ExportPanelState>>,
    /// The Scale tool's state: the factor being typed and the anchor picked.
    scale_state: Rc<RefCell<ScalePanelState>>,
    /// The Selection colors section's state: which row is being typed into.
    selection_colors_state: SelectionColorsStateHandle,
    /// The Fill paint list's state: which row's picker is open and what is
    /// being typed into it.
    paints_state: Rc<RefCell<PaintsState>>,
    /// The Stroke paint list's state.
    ///
    /// A second handle rather than one shared with Fill, because a draft
    /// records only its row index: with one state the Inspector could not tell
    /// which list a typed opacity belonged to.
    stroke_paints_state: Rc<RefCell<PaintsState>>,
    /// The stroke settings panel's state: which menu is open and what is being
    /// typed into it.
    stroke_state: Rc<RefCell<StrokePanelState>>,
    /// The Versions section's state: the open form, menus and delete confirm.
    versions_state: Rc<RefCell<VersionsPanelState>>,
    /// The styles section's state: which slot's browser is open, what is being
    /// typed into it, and which folders are folded away.
    styles_state: Rc<RefCell<StylesPanelState>>,
    /// The assets section's state: which image is being edited and what is
    /// being typed into it.
    assets_state: Rc<RefCell<AssetsPanelState>>,
    /// The fill or stroke row highlighted for copy and paste.
    property_row: Option<Highlight>,
    /// The paint copied from its row, while it is the last thing copied.
    property_copy: Option<Copied>,
    /// Where the layout settings popover was opened, while it is open.
    layout_settings: Option<gpui::Point<f32>>,
    /// The Markdown section's draft of the selected document's source.
    markdown_state: Rc<RefCell<MarkdownPanelState>>,
    /// The Variables window, while it is open.
    variables_dialog: Option<VariablesDialogHandle>,
    /// The Frame tool's preset panel: which categories are open.
    frame_presets_state: Rc<RefCell<FramePresetsState>>,
    /// The mind map outline of the selected mind node, when the engine is there.
    mind_outline: Option<Entity<MindOutlinePanel>>,
    /// The Comments section's state: which menu is open, what the list is
    /// filtered by, and what is being typed into the search field.
    comments_state: Rc<RefCell<CommentsPanelState>>,
    /// The Dev Mode tab's own state: which menu is open, what is being typed
    /// into it, and which annotations the canvas shows.
    devmode_state: Rc<RefCell<DevPanelState>>,
    /// The Accessibility section's state: what is being typed into the name.
    a11y_state: Rc<RefCell<A11yPanelState>>,
    /// The Arrange section's state: which of its menus is open.
    arrange_state: Rc<RefCell<ArrangePanelState>>,
    /// The Prototype tab's own state: which menu is open, what is being typed
    /// into it, and which interaction's editor is open.
    prototyping_state: Rc<RefCell<ProtoPanelState>>,
    /// The variables section's state: which collection and group the table
    /// shows, what is being typed into it, and which menu is open.
    variables_state: Rc<RefCell<VariablesPanelState>>,
    /// The typography section's state: which menu is open and what is being
    /// typed into it.
    typography_state: Rc<RefCell<TypographyPanelState>>,
    /// The font picker's own state: its search, filter and mark.
    typography_picker_state: Rc<RefCell<crate::engine::typography_picker::FontPickerState>>,
    /// Whether the font picker was mounted the last time the Typography
    /// section drew.
    ///
    /// The family row opens and closes the picker, but the picker's own Escape
    /// closes it while the row stays open: mounting on the row's edge, rather
    /// than mirroring it every frame, keeps that Escape from being undone by
    /// the next repaint.
    typography_picker_mounted: Cell<bool>,
    /// The colour picker's state: the colour being edited and the draft.
    color_state: Rc<RefCell<ColorPickerState>>,
    tab: usize,
    sections: Sections,
    /// The property the arrow keys move, once a field has been touched.
    ///
    /// Runtime state, and it says so: a field that remembers where the pointer
    /// was would be a second copy of the document.
    focus: Option<Focus>,
    /// The field being typed into, if one is open.
    edit: Option<NumberEdit>,
    /// The drag in progress, if one is open.
    scrub: Option<Scrub>,
    /// The layer name being typed, if one is open.
    rename: Option<RenameSession>,
    /// Which colour control has its palette open, if any.
    palette: Option<StyleProperty>,
    /// Which layout menu is open, if any.
    layout_menu: Option<LayoutMenu>,
    /// The right menu's state: which menu is open, where it is anchored, and
    /// which row is hovered.
    menu_state: Rc<RefCell<MenuState>>,
    /// The right menu being shown, if one is open.
    menu: Option<Menu>,
    /// Repaints that must outlive the constructor.
    ///
    /// The Inspector is a view of the document: an engine edit has to repaint it
    /// or a field shows a value the engine has already moved past. Held, not
    /// dropped, because a GPUI subscription detaches its observer when it goes.
    observations: Vec<gpui::Subscription>,
}

impl Inspector {
    /// The Inspector, before the engine canvas is attached.
    ///
    /// The engine's canvas is not read yet: the panel reads the engine's
    /// document and writes through the engine's commands, and the shell builds
    /// the Inspector before it builds the engine canvas, so the two are joined
    /// afterwards by [`Inspector::set_engine_canvas`].
    pub fn new() -> Self {
        Self {
            engine: None,
            check_designs_asked: false,
            color_profile_asked: false,
            width: 264.0,
            effects: None,
            components_state: Rc::new(RefCell::new(ComponentsPanelState::default())),
            export_state: Rc::new(RefCell::new(ExportPanelState::default())),
            scale_state: Rc::new(RefCell::new(ScalePanelState::default())),
            selection_colors_state: Rc::new(RefCell::new(SelectionColorsState::new())),
            paints_state: Rc::new(RefCell::new(PaintsState::new())),
            stroke_paints_state: Rc::new(RefCell::new(PaintsState::new())),
            stroke_state: Rc::new(RefCell::new(StrokePanelState::new())),
            versions_state: Rc::new(RefCell::new(VersionsPanelState::default())),
            styles_state: Rc::new(RefCell::new(StylesPanelState::default())),
            variables_state: Rc::new(RefCell::new(VariablesPanelState::default())),
            prototyping_state: Rc::new(RefCell::new(ProtoPanelState::new())),
            devmode_state: Rc::new(RefCell::new(DevPanelState::new())),
            comments_state: Rc::new(RefCell::new(CommentsPanelState::new())),
            a11y_state: Rc::new(RefCell::new(A11yPanelState::default())),
            arrange_state: Rc::new(RefCell::new(ArrangePanelState::default())),
            assets_state: Rc::new(RefCell::new(AssetsPanelState::default())),
            property_row: None,
            property_copy: None,
            layout_settings: None,
            markdown_state: Rc::new(RefCell::new(MarkdownPanelState::new())),
            variables_dialog: None,
            frame_presets_state: Rc::new(RefCell::new(FramePresetsState::new())),
            mind_outline: None,
            typography_state: Rc::new(RefCell::new(TypographyPanelState::default())),
            typography_picker_state: Rc::new(RefCell::new(
                crate::engine::typography_picker::FontPickerState::new(),
            )),
            typography_picker_mounted: Cell::new(false),
            color_state: Rc::new(RefCell::new(ColorPickerState::default())),
            tab: 0,
            sections: Sections::new(),
            focus: None,
            edit: None,
            scrub: None,
            rename: None,
            palette: None,
            layout_menu: None,
            menu_state: Rc::new(RefCell::new(MenuState::default())),
            menu: None,
            observations: Vec::new(),
        }
    }

    /// The Check designs click, once: the shell opens the review with it.
    pub fn take_check_designs(&mut self) -> bool {
        std::mem::take(&mut self.check_designs_asked)
    }

    /// The colour profile click, once: the shell opens the profile window with it.
    pub fn take_color_profile(&mut self) -> bool {
        std::mem::take(&mut self.color_profile_asked)
    }

    /// The width the panel draws at: the shell fits it to the window.
    pub fn width(&self) -> f32 {
        self.width
    }

    /// Draw the panel `width` points wide (the shell fits it with
    /// [`crate::engine::state::fit_panels`]).
    pub fn set_width(&mut self, width: f32) {
        self.width = width;
    }

    /// The file's colour profile, when the engine is attached.
    fn color_profile(&self, cx: &mut Context<Self>) -> Option<figcraft_doc::color::ColorProfile> {
        let engine = self.engine.as_ref()?;
        engine
            .read(cx)
            .with_session(|session| session.doc().ok().map(|doc| doc.color_profile))
    }

    /// The document's colour profile, which opens the profile window.
    fn color_profile_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(profile) = self.color_profile(cx) else {
            return div().into_any_element();
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(12.0))
            .py(px(6.0))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Color profile"),
            )
            .child(
                div()
                    .id("color-profile-button")
                    .debug_selector(|| "color-profile-button".to_owned())
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .bg(rgb(theme::tokens_now().field))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child(profile.label().to_owned())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.color_profile_asked = true;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Check designs: asks the shell for the hard-coded-values review.
    fn check_designs_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .px(px(12.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Check designs"),
            )
            .child(
                div()
                    .id("check-designs-button")
                    .debug_selector(|| "check-designs-button".to_owned())
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .bg(rgb(theme::tokens_now().field))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child("Find hard-coded values")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.check_designs_asked = true;
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    /// Attach the engine canvas the Inspector reads and writes through.
    ///
    /// The engine canvas owns the session both panels share, so attaching it is
    /// what makes this panel a view of the engine's document rather than of
    /// anything else. The Inspector observes it, so an edit made on the canvas
    /// repaints the panel and the panel shows what is selected.
    ///
    /// The shell owns the wiring and calls this once it has built the engine
    /// canvas, which it builds after the Inspector.
    #[allow(dead_code)]
    /// Open the Variables window (the rail's Variables item).
    pub fn open_variables_window(&mut self, cx: &mut Context<Self>) {
        if self.variables_dialog.is_none() {
            self.variables_dialog = Some(Rc::new(RefCell::new(VariablesDialogState::default())));
        }
        cx.notify();
    }

    pub fn set_engine_canvas(&mut self, engine: Entity<EngineCanvas>, cx: &mut Context<Self>) {
        let observation = cx.observe(&engine, |_, _, cx| cx.notify());
        self.observations.push(observation);
        // The effects section is an ENTITY, because a field being typed into
        // needs a focus handle and the keyboard. It is built here, once, from the
        // same engine canvas this panel reads.
        //
        // The row highlight is shared with it: a click there highlights its row
        // in this panel's state, which owns the copy.
        let highlight: Rc<RefCell<Option<usize>>> = Rc::new(RefCell::new(None));
        let shown = Rc::clone(&highlight);
        let me = cx.entity().downgrade();
        type HighlightAction = Rc<dyn Fn(usize, &mut gpui::App)>;
        let on_highlight: HighlightAction = Rc::new(move |index, cx| {
            *shown.borrow_mut() = Some(index);
            if let Some(me) = me.upgrade() {
                me.update(cx, |inspector, cx| inspector.highlight_effect(index, cx));
            }
        });
        let effects = cx.new(|cx| {
            EffectsPanel::new(engine.clone(), cx).with_highlight(on_highlight, highlight)
        });
        // The mind outline is an ENTITY too: its rows take the keyboard while
        // one is edited.
        let mind_session = engine.read(cx).session_handle();
        self.mind_outline = Some(cx.new(|cx| MindOutlinePanel::new(mind_session, cx)));
        // The effects section is its own entity, so a field opening in it is
        // not a change this panel is told about — unless it observes it. The
        // claim on the keyboard is read from this panel's own state, so the
        // panel has to know when the effects section opens a field.
        let observation = cx.observe(&effects, |_, _, cx| cx.notify());
        self.observations.push(observation);
        self.effects = Some(effects);
        self.engine = Some(engine);
        cx.notify();
    }

    /// Highlight effect row `index`: Cmd/Ctrl+C then copies it rather than the layers.
    fn highlight_effect(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(doc) = self.engine.as_ref().and_then(|engine| {
            engine
                .read(cx)
                .with_session(|session| session.ds().ok().map(|ds| ds.uid))
        }) else {
            return;
        };
        let ids = self.selection(cx);
        self.property_row = Some(Highlight {
            kind: PropertyKind::Effect,
            index,
            ids,
            doc,
            rect: None,
        });
        cx.notify();
    }

    /// Open a rename on a layer another surface asked about.
    ///
    /// The panel states the request and the surface that owns the editing model
    /// opens it, so a name typed from either side is the same buffer, the same
    /// commit, and the same Escape behaviour. The existing name arrives
    /// selected, because a rename that appends to the old name is a different
    /// command from renaming.
    ///
    /// The layer is named by the engine's identity. There is no other id space
    /// to name it by, and a request in a form the engine cannot answer is not
    /// a rename of some other layer.
    pub fn open_rename(&mut self, id: model::EngineObjectId, cx: &mut Context<Self>) {
        // Closing the others first is what makes the interaction states
        // mutually exclusive: a rename, a typed number and a panel's field are
        // different things to be doing, and the Escape ladder above them is
        // simpler when at most one of them can be true.
        self.cancel_in_flight(cx);
        let Some(name) = self.name_of(id, cx) else {
            return;
        };
        self.rename = Some(RenameSession::replacing(id, name));
    }

    /// Open a rename on the layer the engine has selected.
    ///
    /// The engine's selection is the only selection there is, so a rename
    /// asked for from the keyboard names the layer the user is looking at.
    pub fn open_rename_for_the_selection(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selection(cx).first().copied() else {
            return;
        };
        self.open_rename(id, cx);
    }

    /// Which layer the engine is renaming, if any.
    #[allow(dead_code)]
    pub fn renaming_node(&self) -> Option<model::EngineObjectId> {
        self.rename.as_ref().map(|session| session.id)
    }

    /// Whether the Inspector is part-way through something Escape could give up.
    ///
    /// Read-only, and kept deliberately in step with
    /// [`Self::cancel_in_flight`]: the editor's Escape ladder reads this to
    /// decide which rung is on top, and only then asks the Inspector to act on
    /// it. Two separate questions, so the ladder can be decided from state
    /// rather than from whatever happened to be cancelled first.
    pub fn is_busy(&self) -> bool {
        self.field_is_open()
            || self.scrub.is_some()
            // The Arrange menu's entries are not text fields, but a menu being
            // worked in still owns the Escape ladder.
            || self.arrange_state.borrow().is_busy()
            // Its dropdowns and popovers.
            || self.menu.is_some()
            || self.layout_menu.is_some()
            || self.layout_settings.is_some()
    }

    /// The panels whose open field is a text buffer.
    ///
    /// The one list [`Self::is_busy`] and [`Self::has_text_field`] share, so a
    /// panel with a field cannot be counted by one and forgotten by the other.
    fn field_is_open(&self) -> bool {
        self.edit.is_some()
            || self.rename.is_some()
            || self.export_state.borrow().is_busy()
            || self.styles_state.borrow().is_busy()
            || self.typography_state.borrow().is_busy()
            || self.color_state.borrow().is_busy()
            || self.assets_state.borrow().is_busy()
            || self.devmode_state.borrow().is_busy()
            || self.a11y_state.borrow().is_busy()
            || self.paints_state.borrow().is_busy()
            || self.stroke_paints_state.borrow().is_busy()
            || self.stroke_state.borrow().is_busy()
            || self.variables_state.borrow().is_busy()
            || self.prototyping_state.borrow().is_busy()
            || self.scale_state.borrow().is_editing()
    }

    /// Whether a text field is open somewhere in the Inspector.
    ///
    /// The question the keyboard asks. A character typed into an open field is
    /// a character and not an editor shortcut, and the engine's keymap binds
    /// letters that are tool shortcuts — so the shell's key gate asks this
    /// before it lets a shortcut run, and the canvas asks it before it
    /// answers a key as a gesture.
    ///
    /// Every panel that owns a field answers it, and it is one question so
    /// that the gate and the canvas cannot disagree about what "a field is
    /// open" means. A panel with a field of its own — the Effects section, the
    /// Comments search — answers through the surface that holds it.
    pub fn has_text_field(&self, window: &Window, cx: &App) -> bool {
        self.field_is_open()
            || self.comments_state.borrow().is_searching(window)
            || self
                .effects
                .as_ref()
                .is_some_and(|effects| effects.read(cx).is_editing())
    }

    /// Tell the canvas who owns the keyboard.
    ///
    /// The canvas answers keys as the engine's gestures, so it is the one
    /// surface that has to be told when a text field wants the keyboard
    /// instead. The render is where the answer is known: every panel that
    /// owns a field notifies the Inspector when it opens one, and the
    /// Inspector is what draws them.
    fn claim_the_keyboard(&self, window: &Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let claimed = self.has_text_field(window, cx);
        engine.update(cx, |canvas, cx| canvas.set_keyboard_claimed(claimed, cx));
    }

    /// Give up whatever the Inspector is part-way through.
    ///
    /// A text buffer before a gesture, in the order the editor's Escape ladder
    /// implies: what the user typed into is above what they are dragging.
    /// Returns whether anything was given up, so the ladder knows the key was
    /// consumed.
    pub fn cancel_in_flight(&mut self, cx: &mut Context<Self>) -> bool {
        // The two are mutually exclusive — opening either closes the other — so
        // short-circuiting cannot leave one open.
        if self.edit.take().is_some() || self.rename.take().is_some() {
            cx.notify();
            return true;
        }
        if let Some(scrub) = self.scrub.take() {
            // Abandoning restores the engine's document and records nothing:
            // the same promise the engine keeps for a canvas drag.
            let _ = scrub;
            self.cancel_gesture(cx);
            cx.notify();
            return true;
        }
        // The Scale tool's factor draft.
        if self.scale_state.borrow_mut().factor.take().is_some() {
            cx.notify();
            return true;
        }
        // The Export section's draft. The read and the write are SEPARATE
        // statements: a RefCell borrow alive across the `if` body would panic.
        let export_cancelled = self.export_state.borrow_mut().cancel();
        if export_cancelled {
            cx.notify();
            return true;
        }
        // The styles, typography and colour sections' own drafts. The read and
        // the write are SEPARATE statements: a RefCell borrow alive across the
        // body would panic.
        let styles_cancelled = self.styles_state.borrow_mut().cancel();
        if styles_cancelled {
            cx.notify();
            return true;
        }
        let typography_cancelled = self.typography_state.borrow_mut().cancel();
        if typography_cancelled {
            cx.notify();
            return true;
        }
        let colour_cancelled = self.color_state.borrow_mut().cancel();
        if colour_cancelled {
            cx.notify();
            return true;
        }
        // The paint lists' opacity drafts and the stroke panel's number draft.
        let paints_cancelled = self.paints_state.borrow_mut().cancel();
        if paints_cancelled {
            cx.notify();
            return true;
        }
        let stroke_paints_cancelled = self.stroke_paints_state.borrow_mut().cancel();
        if stroke_paints_cancelled {
            cx.notify();
            return true;
        }
        let stroke_cancelled = self.stroke_state.borrow_mut().cancel();
        if stroke_cancelled {
            cx.notify();
            return true;
        }
        let assets_cancelled = self.assets_state.borrow_mut().cancel();
        if assets_cancelled {
            cx.notify();
            return true;
        }
        let devmode_cancelled = self.devmode_state.borrow_mut().cancel();
        if devmode_cancelled {
            cx.notify();
            return true;
        }
        let a11y_cancelled = self.a11y_state.borrow_mut().cancel();
        if a11y_cancelled {
            cx.notify();
            return true;
        }
        let arrange_cancelled = self.arrange_state.borrow_mut().cancel();
        if arrange_cancelled {
            cx.notify();
            return true;
        }
        // The Variables section's draft and the Prototype tab's. Guarded, so
        // that giving up a field that was never open does not close a menu
        // the user opened on purpose.
        if self.variables_state.borrow().is_busy() {
            let cancelled = self.variables_state.borrow_mut().cancel();
            if cancelled {
                cx.notify();
                return true;
            }
        }
        if self.prototyping_state.borrow().is_busy() {
            let cancelled = self.prototyping_state.borrow_mut().cancel();
            if cancelled {
                cx.notify();
                return true;
            }
        }
        // The Inspector's own dropdowns and popovers, topmost first.
        if self.layout_settings.take().is_some() {
            cx.notify();
            return true;
        }
        if self.menu.take().is_some() {
            self.menu_state.borrow_mut().close();
            cx.notify();
            return true;
        }
        if self.layout_menu.take().is_some() {
            cx.notify();
            return true;
        }
        // A highlighted property row goes, the selection stays.
        if self.property_row.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    /// What copy and paste do when a property row is highlighted: `true` when
    /// the row took the key, so the layers are not copied.
    pub fn property_key(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        match id {
            "edit.copy" => self.copy_property(cx),
            "edit.paste" => self.paste_property(cx),
            _ => false,
        }
    }

    /// The highlighted row, while it still belongs to the selection shown.
    fn current_property_row(&self, cx: &mut Context<Self>) -> Option<Highlight> {
        let row = self.property_row.clone()?;
        let belongs = self.engine.as_ref().is_some_and(|engine| {
            engine.read(cx).with_session(|session| {
                session
                    .ds()
                    .is_ok_and(|ds| ds.uid == row.doc && ds.selection == row.ids)
            })
        });
        belongs.then_some(row)
    }

    /// Copy the highlighted paint, and remember it as the last thing copied.
    fn copy_property(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.current_property_row(cx) else {
            return false;
        };
        let params = serde_json::json!({ "ids": row.ids, "index": row.index });
        self.run(row.kind.copy_command(), params, cx);
        let generation = self.engine.as_ref().map_or(0, |engine| {
            engine
                .read(cx)
                .with_session(|session| session.clipboard.layers_generation)
        });
        self.property_copy = Some(Copied {
            kind: row.kind,
            layers_generation: generation,
            mirror: None,
        });
        true
    }

    /// Paste the copied paint onto the selection while it is still the last
    /// thing copied.
    fn paste_property(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(copied) = self.property_copy.clone() else {
            return false;
        };
        let still_last = self.engine.as_ref().is_some_and(|engine| {
            engine.read(cx).with_session(|session| {
                copied.layers_generation == session.clipboard.layers_generation
                    && copied.kind.on_clipboard(&session.clipboard)
            })
        });
        if !still_last {
            return false;
        }
        let ids = self.selection(cx);
        if ids.is_empty() {
            // Nothing to paste onto: the layers copied before would be surprising.
            return true;
        }
        let mut params = serde_json::json!({ "ids": ids });
        // The highlighted row only supplies the index while it still belongs to
        // the selection shown: a stale one would paste into another layer's slot.
        if let Some(row) = self
            .current_property_row(cx)
            .filter(|row| row.kind == copied.kind)
        {
            params["index"] = serde_json::json!(row.index);
        }
        self.run(copied.kind.paste_command(), params, cx);
        true
    }

    /// Keys the Inspector claims before the editor's own shortcuts.
    ///
    /// A text buffer is not an editor shortcut: typing `f` into a name must not
    /// also switch to the frame tool, and typing `12` into a field must not also
    /// select the rectangle tool. So the Inspector gets first refusal on every
    /// key and declines the ones it has nothing open for.
    ///
    /// Returns whether the key was consumed. Escape is never claimed here: it
    /// belongs to the editor's ladder, which walks down from the topmost thing,
    /// and a text buffer that answered it first would make the rung it belongs
    /// to depend on which listener saw the key first.
    pub fn handle_key(&mut self, key: &str, modifiers: Modifiers, cx: &mut Context<Self>) -> bool {
        if key == "escape" {
            return false;
        }
        // ALT+UP/DOWN STEPS THE SELECTED VARIABLE, which is why the chord gate below
        // does not see it: the table reads it first.
        if modifiers.alt && matches!(key, "up" | "down") {
            let action = self.variables_state.borrow_mut().handle_key(key, modifiers);
            if let Some(action) = action {
                self.run_variables_action(action, cx);
                cx.notify();
                return true;
            }
        }
        // A HIGHLIGHTED ROW TAKES COPY AND PASTE.
        //
        // The chord is not a character, but it is the row's: the shell asks the
        // Inspector before the editor's table runs, so answering here is what
        // keeps ⌘C from copying the layers instead.
        if (modifiers.platform || modifiers.control) && !modifiers.alt {
            match key {
                "c" if self.property_row.is_some() => {
                    return self.property_key("edit.copy", cx);
                }
                "v" if self.property_copy.is_some() => {
                    return self.property_key("edit.paste", cx);
                }
                _ => {}
            }
        }
        // A CHORD IS NOT A CHARACTER.
        //
        // `⌘Z` is undo and `⌘B` is bold: they are editor chords, and a field
        // that took one as text would type a `z` into a colour code. So a
        // keystroke with a command, control or alt key on it is not claimed
        // here — it belongs to whatever answers chords, and the editor's own
        // table is the one that does. The exception is a key capture: there
        // the chord IS the value being recorded, so it is the panel's.
        if (modifiers.platform || modifiers.control || modifiers.alt)
            && !self.prototyping_state.borrow().capturing_key()
        {
            return false;
        }
        let shift = modifiers.shift;
        // The Scale tool's factor field handles its own keys through its
        // element listener; the Inspector only has to keep them from reaching
        // the global table while it is open.
        if self.scale_state.borrow().is_editing() {
            return true;
        }
        // The Versions panel owns its forms and menus, so the Inspector routes
        // the key to it and runs the command it asks for.
        if self.versions_state.borrow().is_busy() {
            let action = self.versions_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                let rows: Vec<panel_versions::VersionRow> = self
                    .engine
                    .clone()
                    .map(|engine| {
                        engine.read(cx).with_session(|session| {
                            VersionsModel::read(session).listed().cloned().collect()
                        })
                    })
                    .unwrap_or_default();
                let command = self.versions_state.borrow_mut().apply(action, &rows);
                if let Some(command) = command {
                    self.run_version_command(command, cx);
                }
            }
            cx.notify();
            return true;
        }
        // The Selection colors field owns its buffer, so the Inspector routes
        // the key to it and runs the paint change it asks for.
        if self.selection_colors_state.borrow().is_busy() {
            let model = self.selection_colors_model(cx);
            let action = self
                .selection_colors_state
                .borrow_mut()
                .handle_key(key, &model);
            if let Some(action) = action {
                self.run_selection_colors_action(action, cx);
            }
            cx.notify();
            return true;
        }
        // The Export section's own text fields: a size, a suffix or a bleed
        // being typed. The section owns the buffer; the Inspector routes the key
        // to it and runs the change it asks for.
        if self.export_state.borrow().is_busy() {
            let action = self.export_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_export_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.styles_state.borrow().is_busy() {
            let action = self.styles_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_styles_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.typography_state.borrow().is_busy() {
            let action = self.typography_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_typography_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.devmode_state.borrow().is_busy() {
            let action = self.devmode_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_dev_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.a11y_state.borrow().is_busy() {
            let action = self.a11y_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_a11y_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.assets_state.borrow().is_busy() {
            let action = self.assets_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_assets_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.color_state.borrow().is_busy() {
            let action = self.color_state.borrow_mut().handle_key(key);
            if let Some(action) = action {
                self.run_color_action(action, cx);
            }
            cx.notify();
            return true;
        }
        // The paint lists' opacity fields and the stroke panel's number field.
        // Each paint list has its own state, so the slot a draft belongs to is
        // never a guess.
        if self.paints_state.borrow().is_busy() {
            let ids = self.selection(cx);
            let action = self
                .paints_state
                .borrow_mut()
                .handle_key(key, PaintSlot::Fill, &ids);
            if let Some(action) = action {
                self.run_paint_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.stroke_paints_state.borrow().is_busy() {
            let ids = self.selection(cx);
            let action =
                self.stroke_paints_state
                    .borrow_mut()
                    .handle_key(key, PaintSlot::Stroke, &ids);
            if let Some(action) = action {
                self.run_paint_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.stroke_state.borrow().is_busy() {
            let action = match self.stroke_model(cx) {
                Some(model) => self.stroke_state.borrow_mut().handle_key(key, &model),
                None => None,
            };
            if let Some(action) = action {
                self.run_stroke_action(action, cx);
            }
            cx.notify();
            return true;
        }
        // The Variables section's own field, and the Prototype tab's. They are
        // text buffers like any other, and the key the user types has to reach
        // them rather than the editor's shortcuts.
        if self.variables_state.borrow().is_busy() {
            let action = self.variables_state.borrow_mut().handle_key(key, modifiers);
            if let Some(action) = action {
                self.run_variables_action(action, cx);
            }
            cx.notify();
            return true;
        }
        if self.prototyping_state.borrow().is_busy() {
            let action = self
                .prototyping_state
                .borrow_mut()
                .handle_key(key, modifiers);
            if let Some(action) = action {
                self.run_proto_action(action, cx);
            }
            cx.notify();
            return true;
        }
        // Delete takes the open interaction away, as the reference's panel does. Only
        // when no field has the keyboard - a draft's Delete is a character's.
        if matches!(key, "delete" | "backspace") {
            let removal = self
                .prototyping_state
                .borrow_mut()
                .remove_open_interaction();
            if let Some(action) = removal {
                self.run_proto_action(action, cx);
                cx.notify();
                return true;
            }
        }
        if self.rename.is_some() {
            return self.rename_key(key, cx);
        }
        if self.edit.is_some() {
            return self.edit_key(key, shift, cx);
        }
        self.arrow_key(key, shift, cx)
    }

    /// One keystroke into the open number field.
    fn edit_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        // Arrows nudge a typed value instead of being characters, and `⇧` makes
        // the nudge ten steps the way it does everywhere else in the editor.
        let arrow = match key {
            "up" => Some(-1.0),
            "down" => Some(1.0),
            "left" => Some(-1.0),
            "right" => Some(1.0),
            _ => None,
        };
        if let Some(sign) = arrow {
            let step = if shift { 10.0 } else { 1.0 };
            if let Some(edit) = self.edit.as_mut() {
                edit.nudge(sign * step);
            }
            cx.notify();
            return true;
        }
        let Some(edit) = self.edit.as_mut() else {
            return false;
        };
        let focus = edit.focus;
        match edit.apply_key(key) {
            EditEffect::Continue => cx.notify(),
            EditEffect::Commit(text) => {
                self.edit = None;
                self.commit_text(focus, &text, cx);
            }
            EditEffect::Abandon => cx.notify(),
        }
        true
    }

    /// One keystroke into the open layer name.
    fn rename_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.rename.as_mut() else {
            return false;
        };
        let id = session.id;
        let effect = session.apply_key(key);
        if effect == RenameEffect::Continue {
            cx.notify();
            return true;
        }
        self.rename = None;
        if let RenameEffect::Commit(name) = effect {
            let name = name.trim().to_owned();
            if !name.is_empty() {
                let (command, params) = model::rename_command(id, &name);
                self.run(&command, params, cx);
            }
        }
        cx.notify();
        true
    }

    /// Arrow keys moving the field the user last touched.
    ///
    /// One key press is one semantic operation, the same as one field drag. The
    /// field owns only its own axis: `↑` on the X field is a request for
    /// vertical movement, and the editor's own nudge is better placed to answer
    /// it than a horizontal field is.
    fn arrow_key(&mut self, key: &str, shift: bool, cx: &mut Context<Self>) -> bool {
        let Some(focus) = self.focus else {
            return false;
        };
        let step = if shift { 10.0 } else { 1.0 };
        let (vertical, delta) = match key {
            "left" => (false, -step),
            "right" => (false, step),
            "up" => (true, -step),
            "down" => (true, step),
            _ => return false,
        };
        if vertical == focus.property.is_horizontal() {
            return false;
        }
        // The field may have gone Mixed or disabled since it opened (a shift
        // click on the canvas), and then an arrow must not commit.
        let selected = self.selected(cx);
        if !self
            .availability(
                focus.property,
                &selected_value(&selected, focus.property),
                selected.len(),
            )
            .is_editable()
        {
            return false;
        }
        let Some(object) = focus.object else {
            return false;
        };
        let spec = focus.property.spec();
        let Some(current) = self.geometry_of(object, cx) else {
            return false;
        };
        let display = spec.display(focus.property.read_geometry(current)) + delta;
        self.commit_number(focus, display, cx);
        true
    }

    // ── The engine, read ─────────────────────────────────────────────────────

    /// The layers the engine has selected, with the properties the panel shows.
    fn selected(&self, cx: &mut Context<Self>) -> Vec<model::DesignObject> {
        self.selected_objects(cx)
    }

    /// The layers the engine has selected, with the properties the panel shows.
    ///
    /// The panel shows what the engine has selected, so this is the one place
    /// that answer comes from: the engine's session, read live. The canvas
    /// draws its selection overlay from the same session, so the two cannot
    /// be about different layers.
    pub fn selected_objects(&self, app: &gpui::App) -> Vec<model::DesignObject> {
        let Some(engine) = self.engine.as_ref() else {
            return Vec::new();
        };
        engine.read(app).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return Vec::new();
            };
            model::selected_objects(doc, &session.selection())
        })
    }

    /// The layers the engine has selected, by identity.
    fn selection(&self, cx: &mut Context<Self>) -> Vec<model::EngineObjectId> {
        let Some(engine) = self.engine.as_ref() else {
            return Vec::new();
        };
        engine.read(cx).selection()
    }

    /// The words the layout section shows, in the order it shows them.
    ///
    /// For the window-level tests: what the user would read for the layout
    /// rows — a number, "Mixed", "Not set" or "Auto" — so a test can say what
    /// the panel says without reading pixels.
    #[cfg(test)]
    pub fn test_layout_words(&self, cx: &mut Context<Self>) -> Vec<String> {
        let state = LayoutState::read(&self.selected(cx));
        let gap = NumberWords {
            automatic: state.auto_gap().then_some(AUTO),
            ..NumberWords::layout()
        };
        vec![
            gap.shown(state.gap, Property::Gap.spec()),
            NumberWords::layout()
                .shown(state.padding_horizontal, Property::PaddingHorizontal.spec()),
            NumberWords::layout().shown(state.padding_vertical, Property::PaddingVertical.spec()),
        ]
    }

    /// The text in the colour picker's open field, if one is open.
    ///
    /// For the window-level tests: the buffer the user is typing into, read the
    /// way the user reads it — the characters, in order. A field that shows
    /// `d9770` because the last keystroke was eaten is a field that lost a
    /// character, and no other reading of the state would show it.
    #[cfg(test)]
    pub fn test_color_draft(&self) -> Option<String> {
        self.color_state
            .borrow()
            .draft
            .as_ref()
            .map(|draft| draft.text.clone())
    }

    /// The box of one layer, in the frame the layer is in.
    fn geometry_of(
        &self,
        id: model::EngineObjectId,
        cx: &mut Context<Self>,
    ) -> Option<model::Geometry> {
        let engine = self.engine.as_ref()?;
        engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            model::geometry(doc, id)
        })
    }

    /// The name one layer has in the engine's document.
    fn name_of(&self, id: model::EngineObjectId, cx: &mut Context<Self>) -> Option<String> {
        let engine = self.engine.as_ref()?;
        engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            doc.node(id).map(|node| node.name.clone())
        })
    }

    /// Whether every selected layer sits in a parent with an auto layout: the
    /// reference sizes children by their parent's layout too.
    fn in_layout_of(&self, ids: &[model::EngineObjectId], cx: &mut Context<Self>) -> bool {
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return false;
            };
            !ids.is_empty()
                && ids.iter().all(|id| {
                    doc.node(*id)
                        .and_then(|node| node.parent)
                        .and_then(|parent| doc.node(parent))
                        .is_some_and(|parent| parent.layout.is_some())
                })
        })
    }

    /// Whether every selected layer sits inside an instance: its layout comes from
    /// the main component, so the controls are disabled.
    fn in_instance_of(&self, ids: &[model::EngineObjectId], cx: &mut Context<Self>) -> bool {
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return false;
            };
            !ids.is_empty()
                && ids
                    .iter()
                    .all(|id| figcraft_engine::components::inside_instance(doc, *id))
        })
    }

    /// Whether every selected layer's parent has a grid auto layout: where a cell
    /// span and its alignment mean something.
    fn grid_parent_of(&self, ids: &[model::EngineObjectId], cx: &mut Context<Self>) -> bool {
        let Some(engine) = self.engine.as_ref() else {
            return false;
        };
        engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return false;
            };
            !ids.is_empty()
                && ids.iter().all(|id| {
                    doc.node(*id)
                        .and_then(|node| node.parent)
                        .and_then(|parent| doc.node(parent))
                        .and_then(|parent| parent.layout.as_ref())
                        .is_some_and(|layout| layout.mode == figcraft_doc::LayoutMode::Grid)
                })
        })
    }

    /// Whether the Variables panel has a text draft open: its letters are not
    /// shortcuts.
    pub fn variables_draft_open(&self) -> bool {
        self.variables_state.borrow().draft.is_some()
            || self
                .variables_dialog
                .as_ref()
                .is_some_and(|dialog| dialog.borrow().panel.borrow().draft.is_some())
    }

    /// The selection's common clip setting, read from the engine's document.
    ///
    /// `None` when the selection disagrees: one frame clips its content and
    /// another does not. A layer the document no longer holds is skipped, the
    /// way [`Inspector::selected_objects`] skips it.
    fn clip_of(&self, ids: &[model::EngineObjectId], cx: &mut Context<Self>) -> Option<bool> {
        let engine = self.engine.as_ref()?;
        engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            Fold::from_values(
                ids.iter()
                    .filter_map(|id| doc.node(*id))
                    .map(|node| node.clip),
            )
            .value()
        })
    }

    // ── The engine, written ──────────────────────────────────────────────────

    /// Run one engine command.
    ///
    /// The engine's commands are the operation surface: the panel, the toolbar,
    /// the keymap, the command palette, the CLI and a future agent all dispatch
    /// command ids, so an edit made by a click and an edit made by a shortcut
    /// go through the same code and produce the same history.
    /// Run one engine command, giving back its answer (`None` when there is no
    /// engine, or it failed).
    fn run(&mut self, id: &str, params: JsonValue, cx: &mut Context<Self>) -> Option<JsonValue> {
        let engine = self.engine.clone()?;
        engine.update(cx, |canvas, cx| canvas.run_engine_command(id, params, cx))
    }

    /// The effects section: the selected layer's effects, in the engine's
    /// vocabulary.
    ///
    /// It is an entity, so the section's own state -- which row is open, which
    /// field is being typed into -- lives with it and keeps its focus.
    fn effects_section(&self, _cx: &mut Context<Self>) -> AnyElement {
        match self.effects.clone() {
            Some(panel) => panel.into_any_element(),
            None => empty_note("No effects yet.").into_any_element(),
        }
    }

    /// The Arrange section: alignment, order, distribution and booleans.
    fn arrange_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No selection").into_any_element();
        };
        let model: ArrangeModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return ArrangeModel::default();
            };
            panel_arrange::selected_arrange(doc, &session.selection())
        });
        let state = self.arrange_state.clone();
        panel_arrange::section(&model, &state, cx).into_any_element()
    }

    /// Run an arrange change through the engine.
    fn run_arrange_action(&mut self, action: ArrangeAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// The export section: the selected layer's export settings.
    fn export_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("Add export setting").into_any_element();
        };
        let model: ExportModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return ExportModel::default();
            };
            panel_export::selected_exports(doc, &session.selection())
        });
        let state = self.export_state.clone();
        panel_export::section(&model, &state, cx).into_any_element()
    }

    /// The Scale tool's panel: the selection's size, a factor and an anchor.
    ///
    /// Only while the Scale tool is active, as in figcraft: it is the tool's
    /// panel, not a property of the layer.
    fn scale_section(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let engine = self.engine.clone()?;
        if engine.read(cx).active_tool() != "scale" {
            return None;
        }
        let model = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return ScaleModel::default();
            };
            ScaleModel::read(doc, &session.selection())
        });
        Some(panel_scale::section(&model, &self.scale_state, cx).into_any_element())
    }

    /// The Scale section, or nothing when the Scale tool is not active.
    fn scale_inspector_section(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.scale_section(cx) {
            Some(body) => self
                .inspector_section("Scale", SectionSlot::SCALE, body, cx)
                .into_any_element(),
            None => div().into_any_element(),
        }
    }

    /// The selection's colours, read from the engine's document.
    fn selection_colors_model(&self, cx: &mut Context<Self>) -> SelectionColorsModel {
        let Some(engine) = self.engine.clone() else {
            return SelectionColorsModel::default();
        };
        engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return SelectionColorsModel::default();
            };
            SelectionColorsModel::read(doc, &session.selection(), InteractionLock::of(session))
        })
    }

    /// The Selection colors section, or nothing when the selection has no
    /// colour worth a section ([`SelectionColorsModel::is_visible`]).
    fn selection_colors_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let model = self.selection_colors_model(cx);
        if !model.is_visible() {
            return div().into_any_element();
        }
        let body = panel_selection_colors::section(&model, &self.selection_colors_state, cx);
        self.inspector_section("Selection colors", SectionSlot::SELECTION_COLORS, body, cx)
            .into_any_element()
    }

    /// One paint list of the selection, read from the engine's document.
    fn paint_list_model(&self, slot: PaintSlot, cx: &mut Context<Self>) -> Option<PaintListModel> {
        let engine = self.engine.clone()?;
        engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            let mut model = PaintListModel::read(doc, &session.selection(), slot);
            let kind = match slot {
                PaintSlot::Fill => PropertyKind::Fill,
                PaintSlot::Stroke => PropertyKind::Stroke,
            };
            model.highlight = self
                .property_row
                .as_ref()
                .filter(|row| row.kind == kind && row.ids == session.selection())
                .map(|row| row.index);
            Some(model)
        })
    }

    /// The selection's stroke settings, read from the engine's document.
    fn stroke_model(&self, cx: &mut Context<Self>) -> Option<StrokeModel> {
        let engine = self.engine.clone()?;
        engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            Some(StrokeModel::read(doc, &session.selection()))
        })
    }

    /// One paint list's section, mounted beside the paint row it edits.
    fn paints_section(
        &self,
        slot: PaintSlot,
        state: Rc<RefCell<PaintsState>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(model) = self.paint_list_model(slot, cx) else {
            return div().into_any_element();
        };
        panel_paints::section(&model, state, cx).into_any_element()
    }

    /// The stroke settings section, mounted beside the stroke paint row.
    fn stroke_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(model) = self.stroke_model(cx) else {
            return div().into_any_element();
        };
        panel_stroke::section(&model, self.stroke_state.clone(), cx).into_any_element()
    }

    /// The Versions section: the document's saved versions and branches.
    fn versions_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return div().into_any_element();
        };
        let model = engine.read(cx).with_session(VersionsModel::read);
        let state = self.versions_state.clone();
        panel_versions::versions_section(&model, &state, cx).into_any_element()
    }

    /// The components section: what the selected layer is, in the components
    /// vocabulary.
    ///
    /// The model is read from the engine's document, the same one the rest of
    /// the panel reads, so the two cannot be about different layers.
    fn components_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return div().into_any_element();
        };
        let model = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return ComponentsModel::empty();
            };
            ComponentsModel::read(doc, &session.selection())
        });
        let state = self.components_state.clone();
        panel_components::components_section(&model, &state, cx)
    }

    /// The styles section: the selected layers' style links, and the browser
    /// of the styles a slot offers.
    fn styles_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No styles yet.").into_any_element();
        };
        let model: StylesModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return StylesModel::default();
            };
            StylesModel::read(doc, &session.selection())
        });
        let state = self.styles_state.clone();
        panel_styles::styles_section(&model, &state, cx).into_any_element()
    }

    /// The assets section: the document's images, and the selection's own image
    /// fill.
    fn assets_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No images yet.").into_any_element();
        };
        let model: AssetsModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return AssetsModel::default();
            };
            AssetsModel::read(doc, &session.selection())
        });
        let state = self.assets_state.clone();
        panel_assets::assets_section(&model, &state, cx).into_any_element()
    }

    /// The tab it shows.
    pub fn tab(&self) -> usize {
        self.tab
    }

    /// Open one of the Inspector's tabs.
    ///
    /// The Prototype tab is a MODE as well as a panel: the canvas draws the
    /// prototype's connections while it is open, so the canvas is told.
    pub fn open_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        // A field left open on the old tab would be invisible and still take keys.
        self.cancel_in_flight(cx);
        self.tab = index;
        if let Some(engine) = self.engine.clone() {
            engine.update(cx, |canvas, cx| {
                canvas.set_prototype_mode(index == 1, cx);
                canvas.set_dev_mode(index == panel_devmode::TAB_DEV_MODE, cx);
            });
        }
        cx.notify();
    }

    /// Dev Mode on and off.
    ///
    /// figcraft's `view.devMode` switches the right-hand tab between Inspect
    /// and Design; this is the same answer.
    pub fn toggle_dev_mode(&mut self, cx: &mut Context<Self>) {
        let next = panel_devmode::dev_mode_tab(self.tab);
        self.open_tab(next, cx);
    }

    /// The Dev Mode tab: the layer's handoff status, its annotations, its dev
    /// resources, its inspected properties and its assets -- or, with nothing
    /// selected, what is ready for dev.
    fn dev_mode_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No Dev Mode yet.").into_any_element();
        };
        let state = self.devmode_state.clone();
        let color_format = state.borrow().color_format;
        let model: DevModeModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return DevModeModel::default();
            };
            let Ok(page) = session.page() else {
                return DevModeModel::default();
            };
            let focused = session.ds().ok().and_then(|ds| ds.focused());
            DevModeModel::read(doc, page, &session.selection(), focused, color_format)
        });
        panel_devmode::dev_mode_panel(&model, &state, cx).into_any_element()
    }

    /// The Comments section: the document's comment threads, and the selected
    /// layers' own comment.
    fn comments_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No comments yet.").into_any_element();
        };
        let model: CommentsModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return CommentsModel::default();
            };
            let page = session.page().ok();
            let user = figcraft_engine::cmd::comment::user_name(session);
            CommentsModel::read(doc, &session.selection(), page, &user)
        });
        let state = self.comments_state.clone();
        panel_comments::comments_section(&model, &state, cx).into_any_element()
    }

    /// The Accessibility section: what a screen reader reads of the selection.
    fn a11y_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("Select an object on the canvas or in Layers.").into_any_element();
        };
        let model: A11yModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return A11yModel::default();
            };
            A11yModel::read(doc, &session.selection())
        });
        let state = self.a11y_state.clone();
        panel_a11y::a11y_section(&model, &state, cx).into_any_element()
    }

    /// The Prototype tab: the page's flows, the selected layers' interactions
    /// and the prototype's settings.
    fn prototype_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No prototype yet.").into_any_element();
        };
        let model: ProtoModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return ProtoModel::default();
            };
            let Ok(page) = session.page() else {
                return ProtoModel::default();
            };
            ProtoModel::read(doc, page, &session.selection())
        });
        let state = self.prototyping_state.clone();
        panel_prototyping::proto_panel(&model, &state, cx).into_any_element()
    }

    /// The variables section: the document's variables, and the selected
    /// layers' own bindings and modes.
    fn variables_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("No variables yet.").into_any_element();
        };
        let model: VariablesModel = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return VariablesModel::default();
            };
            VariablesModel::read(doc, &session.selection())
        });
        let state = self.variables_state.clone();
        // The table's swatches open this picker: the same one the Appearance rows use,
        // so two pickers can never be open at once.
        state.borrow_mut().color_state = Some(self.color_state.clone());
        let mut out = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_end()
                    .child(self.open_variables_button(cx)),
            )
            .child(panel_variables::variables_section(&model, &state, cx));
        // A variable's picker is drawn under the table it was opened from.
        let variable_target = match self.color_state.borrow().open.clone() {
            Some(target @ panel_colorpicker::ColorTarget::Variable { .. }) => Some(target),
            _ => None,
        };
        if let Some(target) = variable_target {
            let context = {
                let canvas = engine.read(cx);
                let doc = canvas.doc_arc();
                doc.map(|doc| {
                    canvas.with_session(|session| (doc, session.selection(), session.page().ok()))
                })
            };
            if let Some((doc, selection, page)) = context {
                if let Some(element) = panel_colorpicker::picker(
                    &doc,
                    &selection,
                    page,
                    target,
                    self.color_state.clone(),
                    cx,
                ) {
                    out = out.child(element);
                }
            }
        }
        out.into_any_element()
    }

    /// The button that opens the Variables window.
    fn open_variables_button(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id("variables-open-window")
            .debug_selector(|| "variables-open-window".to_owned())
            .px(px(6.0))
            .py(px(3.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("⤢")
            .on_click(cx.listener(|this, _, _, cx| {
                this.variables_dialog =
                    Some(Rc::new(RefCell::new(VariablesDialogState::default())));
                cx.notify();
            }))
            .into_any_element()
    }

    /// The typography section: the selection's text layers and their type.
    fn typography_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.clone() else {
            return empty_note("This layer has no text").into_any_element();
        };
        // The model reads the EDITED RANGE: a selected range's styles are what
        // the panel shows, not the whole layer's.
        let model: TypographyModel = engine.read(cx).with_session(TypographyModel::from_session);
        if !model.has_text {
            return empty_note("This layer has no text").into_any_element();
        }
        let state = self.typography_state.clone();
        // The family menu is the ported picker: its catalog follows the document
        // and its recent list the panel's own. Built inside the session borrow so
        // the document is not cloned every frame.
        let current = model.font_family.clone().value();
        let recent = state.borrow().recent_families.clone();
        let mut picker = engine.read(cx).with_session(|session| {
            crate::engine::typography_picker::FontPickerModel::load(
                session.doc().ok(),
                current.as_deref(),
                recent,
            )
        });
        let picker_state = self.typography_picker_state.clone();
        // The family row is what opens the picker: while it is open the picker
        // is mounted, and when it closes the picker goes with it. Only the edge
        // is acted on, so a repaint cannot undo the picker's own Escape.
        let family_open = state.borrow().open == Some(panel_typography::TypographyMenu::FontFamily);
        let was_open = self.typography_picker_mounted.replace(family_open);
        if family_open != was_open {
            let mut picker = picker_state.borrow_mut();
            if family_open {
                picker.open();
            } else {
                picker.close();
            }
        }
        panel_typography::section(
            &model,
            &state,
            &mut picker,
            &picker_state,
            self.width - 28.0,
            cx,
        )
        .into_any_element()
    }

    /// Run a Dev Mode change through the engine.
    fn run_dev_action(&mut self, action: DevAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run an accessibility change through the engine.
    fn run_a11y_action(&mut self, action: A11yAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run a styles change through the engine.
    fn run_styles_action(&mut self, action: StylesAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run a typography change through the engine.
    fn run_typography_action(&mut self, action: TypographyAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run a colour change through the engine.
    fn run_color_action(&mut self, action: ColorAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run a component change through the engine.
    ///
    /// The engine's commands are the operation surface, so a change made from
    /// the section is the same change the CLI or a shortcut would make, and it
    /// lands in the same history.
    fn run_component_action(&mut self, action: ComponentAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Run an export change through the engine.
    ///
    /// The engine's commands are the operation surface, so a change made from
    /// the section is the same change the CLI or a shortcut would make, and it
    /// lands in the same history.
    fn run_export_action(&mut self, action: ExportAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }

    /// Write one property of one layer's box.
    fn commit_box(
        &mut self,
        property: model::BoxProperty,
        value: f32,
        object: model::EngineObjectId,
        cx: &mut Context<Self>,
    ) {
        let (command, params) = model::box_command(property, value, object);
        self.run(&command, params, cx);
    }

    /// Open a gesture: the engine holds one undo step open for it.
    ///
    /// The engine's own tools do this for a drag on the canvas, and the history
    /// reads the same either way: one drag, one step.
    fn begin_gesture(&mut self, label: &str, cx: &mut Context<Self>) -> bool {
        let Some(engine) = self.engine.clone() else {
            return false;
        };
        engine.update(cx, |canvas, cx| {
            canvas.with_session_mut(cx, |session| session.begin_interaction(label).is_ok())
        })
    }

    /// Close a gesture as one undo step.
    fn commit_gesture(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        engine.update(cx, |canvas, cx| {
            canvas.with_session_mut(cx, |session| session.commit_interaction().is_ok())
        });
    }

    /// Abandon a gesture, restoring the document and recording nothing.
    fn cancel_gesture(&mut self, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        engine.update(cx, |canvas, cx| {
            canvas.with_session_mut(cx, |session| session.cancel_interaction().is_ok())
        });
    }

    // ── The one way a number reaches the document ──────────────────────────

    /// Commit a number the user read in display units.
    ///
    /// Every numeric control ends here, so "one edit is one semantic operation"
    /// is a property of this function rather than something each row has to
    /// remember. Geometry is per-object because a box has one position; paint is
    /// a property of whatever is selected, which is why the same field can be
    /// typed for one object and for forty.
    fn commit_number(&mut self, focus: Focus, display: f32, cx: &mut Context<Self>) {
        let spec = focus.property.spec();
        let stored = spec.stored(spec.clamp_display(display));
        if let Some(property) = focus.property.box_property() {
            let Some(object) = focus.object else {
                return;
            };
            let Some(before) = self.geometry_of(object, cx) else {
                return;
            };
            let next = focus.property.write(before, stored);
            let value = focus.property.read_geometry(next);
            self.commit_box(property, value, object, cx);
        } else if let Some(edit) = focus.property.style_edit(stored) {
            self.commit_style(edit, cx);
        } else if let Some(axis) = focus.property.spacing_axis() {
            // The spacing is not a node property: the engine has the command
            // that spaces the selection's tracks.
            let ids: Vec<u64> = self.selection(cx).iter().map(|id| id.0).collect();
            if ids.is_empty() {
                return;
            }
            self.run(
                "arrange.spacing",
                serde_json::json!({ "ids": ids, axis.key(): stored, "fromGesture": true }),
                cx,
            );
        } else if let Some(edit) = focus.property.layout_edit(stored) {
            self.commit_layout(edit, cx);
        }
    }

    /// Commit typed text, if it is a number this property can hold.
    ///
    /// Text that does not parse is not an error the user needs told about; it is
    /// a keystroke that produced something that is not a value, and the field
    /// simply closes.
    fn commit_text(&mut self, focus: Focus, text: &str, cx: &mut Context<Self>) {
        let spec = focus.property.spec();
        // A relative edit (`+10`, `*2`, `50%`) starts from the value the field
        // shows: one object's, or the selection's when the field names none - a
        // gap or a padding belongs to the selection, not to one layer.
        let current = {
            let selected = self.selected(cx);
            match focus.object {
                Some(object) => selected
                    .iter()
                    .find(|row| row.id == object)
                    .and_then(|row| focus.property.read(row)),
                None => selected_value(&selected, focus.property).value(),
            }
        };
        let percent = if spec.suffix == "%" {
            widget_field_math::Percent::Unit
        } else {
            widget_field_math::Percent::Relative
        };
        let Some(typed) = widget_field_math::parse(text, percent) else {
            return;
        };
        let typed = match (typed, current) {
            (widget_field_math::Typed::Value(v), _) => v,
            (widget_field_math::Typed::Rel(rel), Some(cur)) => match rel.apply(f64::from(cur)) {
                Some(v) => v,
                None => return,
            },
            // Without a value, `+4` is 4 and other relative edits are nothing.
            (widget_field_math::Typed::Rel(widget_field_math::Rel::Add(v)), None) => v,
            (widget_field_math::Typed::Rel(_), None) => return,
        };
        if !typed.is_finite() {
            return;
        }
        // A finite f64 can be wider than f32: `as f32` would make it an
        // infinity, which a spec with no maximum would then pass on.
        let typed = typed as f32;
        if !typed.is_finite() {
            return;
        }
        self.commit_number(focus, spec.clamp_display(typed), cx);
    }

    /// Commit a style change, which is always one operation across the
    /// selection.
    ///
    /// The one exit for paint, so a preset chip, a colour trigger and a
    /// segmented choice all produce the same single history entry rather than
    /// each deciding for itself what "one edit" means.
    fn commit_style(&mut self, edit: model::StyleEdit, cx: &mut Context<Self>) {
        let ids = self.selection(cx);
        let (command, params) = model::style_command(&edit, &ids);
        self.run(&command, params, cx);
    }

    /// Commit a change to the selection's auto layout.
    ///
    /// The one exit for the layout rows, so a direction, a gap and a padding
    /// all produce the same single history entry rather than each deciding for
    /// itself what "one edit" means.
    ///
    /// An auto layout belongs to the frame rather than to one of its children,
    /// so this applies to the whole selection: "make these all flow this way"
    /// is one operation.
    fn commit_layout(&mut self, edit: model::LayoutEdit, cx: &mut Context<Self>) {
        let ids = self.selection(cx);
        let (command, params) = model::layout_command(&edit, &ids);
        self.run(&command, params, cx);
    }

    /// Commit a paint, which is a style change with the colour already decided.
    fn commit_paint(
        &mut self,
        property: StyleProperty,
        color: Option<model::Color>,
        cx: &mut Context<Self>,
    ) {
        self.commit_style(property.edit(color), cx);
    }

    // ── Scrubbing ───────────────────────────────────────────────────────────

    fn begin_scrub(&mut self, focus: Focus, screen_x: f32, cx: &mut Context<Self>) {
        // Pressing the pointer anywhere ends whatever was open in this panel: a
        // previous drag is finished rather than abandoned, because the pointer
        // went down somewhere else, and a rename loses to a drag the same way.
        self.end_scrub(cx);
        self.rename = None;
        let Some(object) = focus.object else {
            return;
        };
        let Some(property) = focus.property.box_property() else {
            return;
        };
        let Some(before) = self.geometry_of(object, cx) else {
            return;
        };
        // The engine holds the gesture open, so the whole drag is one undo step
        // when it ends and none at all if it is abandoned.
        if !self.begin_gesture(model::gesture_label(property), cx) {
            return;
        }
        self.focus = Some(focus);
        self.scrub = Some(Scrub::begin(focus.property, object, before, screen_x));
        cx.notify();
    }

    fn move_scrub(&mut self, screen_x: f32, cx: &mut Context<Self>) {
        let Some(scrub) = self.scrub else {
            return;
        };
        let Some(property) = scrub.property().box_property() else {
            return;
        };
        // Recomputed from where the gesture started, never accumulated, so the
        // field and the document cannot drift apart over a long drag.
        let next = scrub.geometry_at(screen_x);
        let value = scrub.property().read_geometry(next);
        self.commit_box(property, value, scrub.object(), cx);
    }

    fn end_scrub(&mut self, cx: &mut Context<Self>) {
        if self.scrub.take().is_none() {
            return;
        }
        // One semantic operation for the whole drag, or none at all if it landed
        // where it started — the engine decides which, exactly as it does for a
        // drag that began on the canvas itself.
        self.commit_gesture(cx);
    }

    // ── Opening a field ─────────────────────────────────────────────────────

    /// Open a field for typing, with its current text selected.
    fn open_edit(&mut self, focus: Focus, cx: &mut Context<Self>) {
        // Closing the others first is what makes the interaction states
        // mutually exclusive: a rename, a typed number and a drag are three
        // different things to be doing, and the Escape ladder above them is
        // simpler when at most one of them can be true.
        self.cancel_in_flight(cx);
        let selected = self.selected(cx);
        let text = match selected_value(&selected, focus.property) {
            Fold::One(value) => format_number(value, focus.property.spec()),
            // `Mixed` and `Unset` both open empty. A field the user cannot read
            // has nothing to select, and the first keystroke supplies it.
            _ => String::new(),
        };
        self.focus = Some(focus);
        self.edit = Some(NumberEdit::editing(focus, text));
        cx.notify();
    }

    /// Open the field of one spacing axis at `value`.
    fn open_spacing(&mut self, axis: SpacingAxis, value: f32, cx: &mut Context<Self>) {
        self.cancel_in_flight(cx);
        let focus = Focus {
            object: None,
            property: Property::spacing(axis),
        };
        let text = format_number(value, focus.property.spec());
        self.focus = Some(focus);
        self.edit = Some(NumberEdit::editing(focus, text));
        cx.notify();
    }

    /// The selection's spacing, when it has tracks to space: the reference's row.
    fn layout_selection_spacing(
        &self,
        selected: &[model::DesignObject],
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(engine) = self.engine.as_ref() else {
            return div();
        };
        let ids: Vec<model::EngineObjectId> = selected.iter().map(|object| object.id).collect();
        let (horizontal, vertical) = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return (None, None);
            };
            let layout = figcraft_engine::selection_spacing::selection_spacing(doc, &ids);
            (
                layout
                    .horizontal
                    .as_ref()
                    .and_then(|axis| axis.value)
                    .map(|value| value as f32),
                layout
                    .vertical
                    .as_ref()
                    .and_then(|axis| axis.value)
                    .map(|value| value as f32),
            )
        });
        if horizontal.is_none() && vertical.is_none() {
            return div();
        }
        let mut fields = div().flex().items_center().gap_2();
        for (axis, value) in [
            (SpacingAxis::Horizontal, horizontal),
            (SpacingAxis::Vertical, vertical),
        ] {
            let Some(value) = value else { continue };
            let property = Property::spacing(axis);
            let editing = self
                .edit
                .as_ref()
                .is_some_and(|edit| edit.focus.property == property);
            let shown = match (&self.edit, editing) {
                (Some(edit), true) => format!("{}|", edit.text()),
                _ => format!("{} {}", axis.label(), format_number(value, property.spec())),
            };
            let selector = format!("inspector-spacing-{}", axis.key());
            let debug = selector.clone();
            fields = fields.child(
                div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug.clone())
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_sm()
                    .bg(rgb(theme::tokens_now().bg))
                    .border_1()
                    .border_color(rgb(if editing {
                        theme::tokens_now().accent
                    } else {
                        theme::BORDER_SOFT
                    }))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_text()
                    .child(shown)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_spacing(axis, value, cx);
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child("Spacing"),
            )
            .child(fields)
    }

    /// Drop interaction state the current selection has invalidated.
    ///
    /// A field can be open when the selection changes underneath it — clicking
    /// the canvas replaces the selection — and a field left editing an object
    /// that is no longer selected would commit a number into the wrong place, or
    /// into nothing at all.
    fn reconcile(&mut self, selected: &[model::DesignObject]) {
        let gone = |object: Option<model::EngineObjectId>| match object {
            Some(object) => !selected.iter().any(|other| other.id == object),
            // A field with no object is a paint field, and paint applies to
            // whatever is selected — so a changed selection never invalidates it.
            None => false,
        };
        if self
            .edit
            .as_ref()
            .is_some_and(|edit| gone(edit.focus.object))
        {
            self.edit = None;
        }
        if self.focus.is_some_and(|focus| gone(focus.object)) {
            self.focus = None;
        }
        if self
            .rename
            .as_ref()
            .is_some_and(|rename| !selected.iter().any(|object| object.id == rename.id))
        {
            self.rename = None;
        }
    }

    /// Whether a control can be used, and why not.
    ///
    /// The asymmetry is the interesting part. Paint can be set across a mixed
    /// selection because "make these all this colour" is one operation, so a
    /// mixed colour is still editable. Geometry cannot, because there is no one
    /// position to show and therefore no one position to set.
    fn availability(&self, property: Property, value: &Fold<f32>, count: usize) -> Availability {
        if count > 1 && property.is_geometry() {
            return Availability::Disabled(MIXED_GEOMETRY);
        }
        if property == Property::StrokeWidth && value.is_unset() {
            return Availability::Disabled(NO_STROKE);
        }
        Availability::Supported
    }
}

impl AssetsHost for Inspector {
    /// Run an assets change through the engine.
    fn run_assets_action(&mut self, action: AssetsAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }
}

impl FramePresetsHost for Inspector {
    /// Run one preset click through the engine.
    fn run_frame_preset_action(&mut self, action: FramePresetAction, cx: &mut Context<Self>) {
        // The panel's contract: the commands after the first run only when it
        // succeeded - a failed framing keeps the Frame tool so its error shows.
        for (command, params) in action.commands() {
            if self.run(&command, params, cx).is_none() {
                break;
            }
        }
    }
}

impl MarkdownHost for Inspector {
    /// Run a Markdown change through the engine.
    fn run_markdown_action(&mut self, action: MarkdownAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }
}

impl DesignMapHost for Inspector {
    /// Run a design map change through the engine: the selection, then the zoom.
    fn run_design_map_action(&mut self, action: DesignMapAction, cx: &mut Context<Self>) {
        for (command, params) in action.commands() {
            self.run(command, params, cx);
        }
    }
}

impl CommentsHost for Inspector {
    /// Run a comments change through the engine.
    fn run_comments_action(&mut self, action: CommentsAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }
}

impl DevHost for Inspector {
    /// Run a Dev Mode change through the engine.
    fn run_dev_action(&mut self, action: DevAction, cx: &mut Context<Self>) {
        Inspector::run_dev_action(self, action, cx);
    }

    /// The canvas draws the callouts the filter selects, so the canvas is told.
    fn set_dev_category_filter(&mut self, filter: CategoryFilter, cx: &mut Context<Self>) {
        if let Some(engine) = self.engine.clone() {
            engine.update(cx, |canvas, cx| canvas.set_dev_category_filter(filter, cx));
        }
    }
}

impl A11yHost for Inspector {
    /// Run an accessibility change through the engine.
    fn run_a11y_action(&mut self, action: A11yAction, cx: &mut Context<Self>) {
        Inspector::run_a11y_action(self, action, cx);
    }
}

impl ProtoHost for Inspector {
    /// Run a prototype change through the engine.
    fn run_proto_action(&mut self, action: ProtoAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }
}

impl StylesHost for Inspector {
    /// Run a styles change through the engine.
    fn run_styles_action(&mut self, action: StylesAction, cx: &mut Context<Self>) {
        Inspector::run_styles_action(self, action, cx);
    }
}

impl VariablesHost for Inspector {
    /// Run a variables change through the engine.
    fn run_variables_action(
        &mut self,
        action: VariablesAction,
        cx: &mut Context<Self>,
    ) -> Option<JsonValue> {
        let (command, params) = action.command();
        self.run(&command, params, cx)
    }
}

impl VariablesDialogHost for Inspector {
    /// Close the Variables window.
    fn close_variables(&mut self, cx: &mut Context<Self>) {
        self.variables_dialog = None;
        cx.notify();
    }

    /// Run one of the window's commands on the engine.
    fn run_variables_command(
        &mut self,
        id: &str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value> {
        let engine = self.engine.clone()?;
        engine.update(cx, |canvas, cx| {
            canvas.with_session_mut(cx, |session| match session.execute(id, &params) {
                Ok(answer) => Some(answer),
                Err(error) => {
                    eprintln!("spool_engine_command_failed id={id} error={error}");
                    None
                }
            })
        })
    }
}

impl TypographyHost for Inspector {
    /// Run a typography change through the engine.
    fn run_typography_action(&mut self, action: TypographyAction, cx: &mut Context<Self>) {
        Inspector::run_typography_action(self, action, cx);
    }
}

impl crate::engine::typography_picker::FontPickerHost for Inspector {
    /// Set the family through the same edit the panel's own family row makes.
    fn pick_family(&mut self, family: &str, cx: &mut Context<Self>) {
        let Some(engine) = self.engine.clone() else {
            return;
        };
        let target = engine
            .read(cx)
            .with_session(TypographyModel::from_session)
            .target();
        self.run_typography_action(
            TypographyAction::Edit {
                edit: panel_typography::TypographyEdit::FontFamily(family.to_owned()),
                target,
            },
            cx,
        );
        {
            let mut state = self.typography_state.borrow_mut();
            state.open = None;
            state
                .recent_families
                .retain(|f| !f.eq_ignore_ascii_case(family));
            state.recent_families.insert(0, family.to_owned());
            state.recent_families.truncate(8);
        }
        cx.notify();
    }
}

impl ColorHost for Inspector {
    /// Run a colour change through the engine.
    fn run_color_action(&mut self, action: ColorAction, cx: &mut Context<Self>) {
        Inspector::run_color_action(self, action, cx);
    }

    /// Open a gesture: the engine holds ONE undo step open for it.
    ///
    /// A drag on the colour square is one operation, not one per pointer
    /// movement, and the engine's own canvas drags work the same way -- so the
    /// history reads the same either way.
    fn begin_color_gesture(&mut self, label: &str, cx: &mut Context<Self>) -> bool {
        self.begin_gesture(label, cx)
    }

    /// Close a gesture as one undo step.
    fn commit_color_gesture(&mut self, cx: &mut Context<Self>) {
        self.commit_gesture(cx);
    }
}

impl ArrangeHost for Inspector {
    /// Run an arrange change through the engine.
    fn run_arrange_action(&mut self, action: ArrangeAction, cx: &mut Context<Self>) {
        Inspector::run_arrange_action(self, action, cx);
    }
}

impl ExportHost for Inspector {
    /// Run an export change through the engine.
    fn run_export_action(&mut self, action: ExportAction, cx: &mut Context<Self>) {
        Inspector::run_export_action(self, action, cx);
    }
}

impl ScaleHost for Inspector {
    /// The layers the Scale panel acts on: the engine's selection.
    fn scale_selection(&self, cx: &mut Context<Self>) -> Vec<figcraft_doc::NodeId> {
        match self.engine.clone() {
            Some(engine) => engine.read(cx).selection(),
            None => Vec::new(),
        }
    }

    /// Run a scale command through the engine.
    fn run_scale_command(&mut self, id: &'static str, params: JsonValue, cx: &mut Context<Self>) {
        self.run(id, params, cx);
    }
}

impl SelectionColorsHost for Inspector {
    /// Run a colour change through the engine, or open the picker it asks for.
    fn run_selection_colors_action(
        &mut self,
        action: SelectionColorsAction,
        cx: &mut Context<Self>,
    ) {
        if let Some((id, params)) = action.command() {
            self.run(&id, params, cx);
            return;
        }
        // The colour and style pickers for arbitrary paint slots are not
        // ported: the Inspector's picker addresses fill, stroke and text only,
        // so the row's swatch and style buttons have nothing to open yet.
        cx.notify();
    }
}

impl PaintsHost for Inspector {
    /// Run one paint change through the engine.
    fn run_paint_action(&mut self, action: PaintAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        // The row state follows the list only when the engine took the change:
        // remapping it for a command that failed would point it at rows that
        // did not move.
        if self.run(&command, params, cx).is_some() {
            let state = match action.slot() {
                PaintSlot::Fill => Rc::clone(&self.paints_state),
                PaintSlot::Stroke => Rc::clone(&self.stroke_paints_state),
            };
            match &action {
                PaintAction::Remove { index, .. } => state.borrow_mut().removed(*index),
                PaintAction::Move { from, to, .. } => state.borrow_mut().moved(*from, *to),
                _ => {}
            }
        }
    }

    /// Open the Inspector's colour picker for the list the swatch belongs to.
    fn toggle_paint_picker(&mut self, slot: PaintSlot, cx: &mut Context<Self>) {
        let target = match slot {
            PaintSlot::Fill => panel_colorpicker::ColorTarget::Fill,
            PaintSlot::Stroke => panel_colorpicker::ColorTarget::Stroke,
        };
        self.palette = None;
        self.color_state.borrow_mut().toggle(target);
        cx.notify();
    }

    /// Highlight a fill or stroke row: Cmd/Ctrl+C then copies it, not the layers.
    fn highlight_paint(
        &mut self,
        slot: PaintSlot,
        index: usize,
        ids: &[model::EngineObjectId],
        cx: &mut Context<Self>,
    ) {
        let kind = match slot {
            PaintSlot::Fill => PropertyKind::Fill,
            PaintSlot::Stroke => PropertyKind::Stroke,
        };
        let Some(doc) = self.engine.as_ref().and_then(|engine| {
            engine
                .read(cx)
                .with_session(|session| session.ds().ok().map(|ds| ds.uid))
        }) else {
            return;
        };
        self.property_row = Some(Highlight {
            kind,
            index,
            ids: ids.to_vec(),
            doc,
            rect: None,
        });
        cx.notify();
    }
}

impl StrokeHost for Inspector {
    /// Run one stroke change through the engine.
    fn run_stroke_action(&mut self, action: StrokeAction, cx: &mut Context<Self>) {
        let (command, params) = action.command();
        self.run(&command, params, cx);
    }
}

impl VersionsHost for Inspector {
    /// Run a version change through the engine.
    fn run_version_command(&mut self, command: VersionCommand, cx: &mut Context<Self>) {
        self.run(&command.id, command.params, cx);
    }
}

impl ComponentsHost for Inspector {
    /// Run a component change through the engine.
    fn run_component_action(&mut self, action: ComponentAction, cx: &mut Context<Self>) {
        Inspector::run_component_action(self, action, cx);
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::diagnostics::count("inspector_build", 1);
        let start = crate::diagnostics::start();
        let selected = self.selected(cx);
        crate::diagnostics::record("inspector_projection", start);
        crate::diagnostics::count("inspector_objects_copied", selected.len() as u64);
        self.reconcile(&selected);
        // The canvas answers keys as the engine's gestures, so it is the one
        // surface that has to be told when a field wants the keyboard.
        self.claim_the_keyboard(window, cx);

        let body = match self.tab {
            1 => self.prototype_body(cx),
            2 => self.dev_mode_body(cx),
            3 => ai_body(),
            // The Frame tool shows its presets instead of the Design rows, as the
            // reference's right panel does.
            _ if self
                .engine
                .as_ref()
                .is_some_and(|engine| engine.read(cx).active_tool() == "frame") =>
            {
                self.frame_presets_body(cx)
            }
            _ => self.design_body(&selected, cx),
        };
        // Check designs is the design tab's, at the end of the right panel.
        let body = if self.tab == 0 {
            let document = self.engine.as_ref().and_then(|engine| {
                engine.read(cx).with_session(|session| {
                    let doc = session.doc().ok()?;
                    MarkdownDocument::read(doc, &session.selection())
                })
            });
            let markdown = panel_markdown::markdown_section(
                document.as_ref(),
                &self.markdown_state,
                window,
                cx,
            );
            let mut column = div().flex().flex_col().child(body);
            if let Some(mind) = self
                .mind_outline
                .as_ref()
                .map(|panel| panel.clone().into_any_element())
            {
                column = column.child(mind);
            }
            if let Some(markdown) = markdown {
                column = column.child(markdown);
            }
            if selected.is_empty() {
                column.into_any_element()
            } else {
                column
                    .child(self.color_profile_row(cx))
                    .child(self.check_designs_section(cx))
                    .into_any_element()
            }
        } else {
            body
        };

        // The right menu draws over the sections, and nothing draws while no
        // menu is open.
        let menu = match self.menu.as_ref() {
            Some(menu) => menu_popup(
                "inspector-menu",
                menu,
                self.menu_state.clone(),
                Size {
                    width: 264.0,
                    height: f32::from(window.viewport_size().height),
                },
                cx,
            ),
            None => None,
        };

        let mut root = div()
            .flex()
            .flex_col()
            .w(px(self.width))
            .flex_shrink_0()
            .bg(rgb(theme::tokens_now().panel))
            .border_l_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .child(self.tabs(cx))
            .child(
                div()
                    .id("inspector-scroll")
                    .debug_selector(|| "inspector-scroll".to_owned())
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            );
        // The Variables window, over the panel while it is open.
        if let Some(state) = &self.variables_dialog {
            if let Some(engine) = self.engine.clone() {
                let session = engine.read(cx).session_handle();
                let viewport = (
                    f32::from(window.viewport_size().width),
                    f32::from(window.viewport_size().height),
                );
                root = root.child(variables_dialog(state, &session, viewport, cx));
            }
        }
        // The layout settings float over the panel (and the canvas beside it).
        root = root.child(self.settings_popover(window, cx));
        if let Some(menu) = menu {
            root = root.child(menu);
        }
        root
    }
}

impl MenuHost for Inspector {
    fn run_menu_command(&mut self, command: MenuCommand, cx: &mut Context<Self>) {
        self.run(command.id.as_ref(), command.params, cx);
    }
}

impl Inspector {
    // ── Chrome ──────────────────────────────────────────────────────────────

    /// The reference's top of the right panel (`right::right_panel`): you,
    /// Play and Share in a 48 pt bar, then the Design and Prototype tabs with
    /// the zoom menu in a 40 pt row.
    fn tabs(&self, cx: &mut Context<Self>) -> Div {
        let t = theme::tokens_now();
        let zoom = self
            .engine
            .as_ref()
            .and_then(|engine| {
                engine
                    .read(cx)
                    .with_session(|s| s.ds().ok().map(|d| d.view.zoom))
            })
            .unwrap_or(1.0);
        let me = self
            .engine
            .as_ref()
            .map(|engine| {
                engine
                    .read(cx)
                    .with_session(figcraft_engine::cmd::comment::user_name)
            })
            .unwrap_or_default();
        let open_menu = |menu: Menu| {
            cx.listener(
                move |this: &mut Inspector, event: &gpui::ClickEvent, _, cx| {
                    let at = event.position();
                    this.menu = Some(menu.clone());
                    this.menu_state.borrow_mut().toggle(
                        "inspector-menu",
                        MenuRect::new(f32::from(at.x), f32::from(at.y), 0.0, 0.0),
                    );
                    if !this.menu_state.borrow().is_open("inspector-menu") {
                        this.menu = None;
                    }
                    cx.notify();
                },
            )
        };
        let play_menu = Menu::new()
            .item(
                "Present",
                MenuCommand::new("proto.present", serde_json::json!({})),
            )
            .item(
                "Preview",
                MenuCommand::new("proto.preview", serde_json::json!({})),
            );
        let mut zoom_menu = Menu::new();
        for (label, cmd) in [
            ("Zoom in", "view.zoomIn"),
            ("Zoom out", "view.zoomOut"),
            ("Zoom to fit", "view.zoomFit"),
            ("Zoom to 50%", "view.zoom50"),
            ("Zoom to 100%", "view.zoom100"),
            ("Zoom to 200%", "view.zoom200"),
            ("Zoom to selection", "view.zoomSelection"),
        ] {
            zoom_menu = zoom_menu.item(label, MenuCommand::new(cmd, serde_json::json!({})));
        }
        let view = self.engine.as_ref().and_then(|engine| {
            engine
                .read(cx)
                .with_session(|s| s.ds().ok().map(|d| d.view.clone()))
        });
        if let Some(v) = view {
            zoom_menu = zoom_menu.separator();
            for (label, scale) in [("Pixel preview 1x", 1u8), ("Pixel preview 2x", 2)] {
                let on = v.pixel_preview && v.pixel_scale == scale;
                zoom_menu = zoom_menu.check(
                    on,
                    label,
                    "",
                    MenuCommand::new(
                        "view.pixelPreview",
                        serde_json::json!({"on": !on, "scale": scale}),
                    ),
                );
            }
            for (label, cmd, on) in [
                ("Pixel grid", "view.pixelGrid", v.pixel_grid),
                ("Snap to pixel grid", "view.snapPixel", v.snap_pixel),
                ("Layout grids", "view.layoutGrids", v.layout_grids),
                ("Rulers", "view.rulers", v.rulers),
                ("Outlines", "view.outlines", v.outlines),
            ] {
                zoom_menu =
                    zoom_menu.check(on, label, "", MenuCommand::new(cmd, serde_json::json!({})));
            }
        }
        let top = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(48.0))
            .px(px(12.0))
            .gap(px(8.0))
            .child(
                // Your avatar and the people chevron: the reference's people bar with no one
                // else in it (2pt in, the chevron's 16x24 cell 2pt past the avatar).
                // ponytail: the chevron's people menu waits on live sessions (deferred server).
                div()
                    .flex()
                    .items_center()
                    .ml(px(2.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.0))
                            .rounded_full()
                            .bg(rgb(t.success))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .child(figcraft_engine::live::initials(&me)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(16.0))
                            .h(px(24.0))
                            .child(crate::engine::icons::icon(
                                crate::engine::icons::Icon::Chevron,
                                10.0,
                                rgb(t.icon_secondary).into(),
                            )),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("inspector-play")
                    .debug_selector(|| "inspector-play".to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .w(px(42.0))
                    .h(px(28.0))
                    .rounded(px(5.0))
                    .hover(|style| style.bg(rgb(t.hover)))
                    .on_click(open_menu(play_menu))
                    .child(crate::engine::icons::icon(
                        crate::engine::icons::Icon::PlayOutline,
                        16.0,
                        rgb(t.icon).into(),
                    ))
                    .child(crate::engine::icons::icon(
                        crate::engine::icons::Icon::Chevron,
                        10.0,
                        rgb(t.icon_secondary).into(),
                    )),
            )
            .child(
                div()
                    .id("inspector-share")
                    .debug_selector(|| "inspector-share".to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(56.0))
                    .h(px(32.0))
                    .px(px(12.0))
                    .mr(px(2.0))
                    .rounded(px(6.0))
                    .bg(rgb(t.accent))
                    .hover(|style| style.bg(rgb(t.accent_hover)))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(t.accent_on))
                    .on_click(open_menu(Menu::new().item(
                        "Export…",
                        MenuCommand::new("file.export", serde_json::json!({})),
                    )))
                    .child("Share"),
            );
        let mut tabs = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(40.0))
            .px(px(8.0))
            .gap(px(2.0))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(t.border));
        for (index, label) in [(0usize, "Design"), (1, "Prototype")] {
            let active = self.tab == index;
            let selector = format!("inspector-tab-{index}");
            tabs = tabs.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .when(active, |tab| tab.bg(rgb(t.hover)))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(if active { t.text } else { t.text_secondary }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tab(index, cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        tabs = tabs.child(div().flex_1()).child(
            div()
                .id("inspector-zoom")
                .debug_selector(|| "inspector-zoom".to_owned())
                .flex()
                .items_center()
                .justify_between()
                .w(px(56.0))
                .h(px(24.0))
                .pl(px(6.0))
                .pr(px(4.0))
                .rounded(px(5.0))
                .hover(|style| style.bg(rgb(t.hover)))
                .text_size(px(11.0))
                .text_color(rgb(t.text))
                .on_click(open_menu(zoom_menu))
                .child(format!("{}%", (zoom * 100.0).round()))
                .child(crate::engine::icons::icon(
                    crate::engine::icons::Icon::Chevron,
                    10.0,
                    rgb(t.icon_secondary).into(),
                )),
        );
        div().flex().flex_col().flex_none().child(top).child(tabs)
    }

    /// A collapsible section, its header always drawn and its body only when
    /// open.
    ///
    /// The slot decides *which* section collapses and the title says what it is
    /// called. Deriving the name from the slot instead is how a section ends up
    /// labelled "Effects" while showing font sizes.
    fn inspector_section(
        &self,
        title: &'static str,
        slot: SectionSlot,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        self.inspector_section_with(title, slot, None, body, cx)
    }

    /// A collapsible section with a button in its header.
    ///
    /// The same section, with one control beside the collapse chevron: the
    /// layout section's "add auto layout" is a header button because it is
    /// about the section as a whole rather than about one row of it.
    fn inspector_section_with(
        &self,
        title: &'static str,
        slot: SectionSlot,
        action: Option<AnyElement>,
        body: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        let collapsed = self.sections.is_collapsed(slot);
        let mut section = column()
            .border_b_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .child(
                div()
                    .id(SharedString::from(format!("section-{}", slot.index())))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .py(px(12.0))
                    .hover(|style| style.bg(rgb(theme::tokens_now().field)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sections.toggle(slot);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(theme::tokens_now().text))
                            .child(title),
                    )
                    .child({
                        let mut right = div().flex().items_center().gap_2();
                        if let Some(action) = action {
                            right = right.child(action);
                        }
                        right.child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::tokens_now().text_tertiary))
                                .child(if collapsed { "＋" } else { "−" }),
                        )
                    }),
            );
        if !collapsed {
            section = section.child(body);
        }
        section
    }

    // ── Composition ─────────────────────────────────────────────────────────

    /// The Frame tool's preset panel, in place of the Design rows.
    fn frame_presets_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(engine) = self.engine.as_ref() else {
            return div().into_any_element();
        };
        let model = engine.read(cx).with_session(|session| {
            let doc = session.doc().ok()?;
            Some(FramePresetsModel::read(doc, &session.selection()))
        });
        let Some(model) = model else {
            return div().into_any_element();
        };
        panel_frame_presets::section(&model, &self.frame_presets_state, cx)
    }

    /// The page background's picker, under its row while open.
    fn page_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = matches!(
            self.color_state.borrow().open,
            Some(panel_colorpicker::ColorTarget::PageBackground)
        );
        if !open {
            return None;
        }
        let engine = self.engine.clone()?;
        let canvas = engine.read(cx);
        let doc = canvas.doc_arc()?;
        let (selection, page) =
            canvas.with_session(|session| (session.selection(), session.page().ok()));
        panel_colorpicker::picker(
            &doc,
            &selection,
            page,
            panel_colorpicker::ColorTarget::PageBackground,
            self.color_state.clone(),
            cx,
        )
    }

    /// The reference's page section (`right::page_section`), shown with
    /// nothing selected: the page's background, the colour profile, local
    /// variables and styles, and Check designs.
    fn page_section(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme::tokens_now();
        let Some(engine) = self.engine.clone() else {
            return div().into_any_element();
        };
        let (bg, profile, vars, styles) = engine.read(cx).with_session(|session| {
            let Ok(doc) = session.doc() else {
                return (None, None, 0, false);
            };
            let bg = session
                .page()
                .ok()
                .and_then(|page| match doc.node(page).map(|n| &n.kind) {
                    Some(figcraft_doc::NodeKind::Page { background, .. }) => Some(*background),
                    _ => None,
                });
            let vars = doc
                .variables
                .variables
                .iter()
                .filter(|v| !figcraft_engine::library::is_remote_variable(doc, &v.id))
                .count();
            let styles = figcraft_engine::library::local_styles(doc).next().is_some();
            (bg, Some(doc.color_profile), vars, styles)
        });
        let bg = bg.unwrap_or(figcraft_doc::color::Color::DEFAULT_PAGE);
        let header = |label: &'static str, dim: bool| {
            div()
                .flex()
                .items_center()
                .h(px(40.0))
                .px(px(12.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(if dim { t.text_secondary } else { t.text }))
                .child(label)
        };
        let separator = || div().h(px(1.0)).bg(rgb(t.border));
        let row = || {
            div()
                .flex()
                .items_center()
                .h(px(32.0))
                .px(px(12.0))
                .mb(px(8.0))
        };
        let dropdown = |id: &'static str,
                        label: String,
                        width: f32,
                        icon: Option<crate::engine::icons::Icon>| {
            div()
                .id(id)
                .debug_selector(move || id.to_owned())
                .flex()
                .items_center()
                .gap(px(6.0))
                .w(px(width))
                .h(px(24.0))
                .px(px(6.0))
                .rounded(px(5.0))
                .bg(rgb(t.field))
                .hover(|style| style.bg(rgb(t.hover)))
                .text_size(px(11.0))
                .text_color(rgb(t.text))
                .when_some(icon, |d, icon| {
                    d.child(crate::engine::icons::icon(icon, 12.0, rgb(t.icon).into()))
                })
                .child(div().flex_1().child(label))
                .child(crate::engine::icons::icon(
                    crate::engine::icons::Icon::Chevron,
                    10.0,
                    rgb(t.icon_secondary).into(),
                ))
        };
        let [r, g, b, _] = bg.to_rgba8();
        let swatch = (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b);
        column()
            .child(header("Page", false))
            .child(
                row().child(
                    div()
                        .id("page-background")
                        .debug_selector(|| "page-background".to_owned())
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .w_full()
                        .h(px(24.0))
                        .px(px(6.0))
                        .rounded(px(5.0))
                        .bg(rgb(t.field))
                        .text_size(px(11.0))
                        .text_color(rgb(t.text))
                        .child(
                            div()
                                .id("page-background-swatch")
                                .debug_selector(|| "page-background-swatch".to_owned())
                                .size(px(14.0))
                                .rounded(px(2.0))
                                .border_1()
                                .border_color(rgb(t.border))
                                .bg(rgb(swatch))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.color_state
                                        .borrow_mut()
                                        .toggle(panel_colorpicker::ColorTarget::PageBackground);
                                    cx.notify();
                                })),
                        )
                        .child(div().flex_1().child(bg.to_hex()))
                        .child(format!("{}%", (bg.a * 100.0).round())),
                ),
            )
            .children(self.page_picker(cx))
            .child(separator())
            .child(header("Color profile", false))
            .child(
                row().child(
                    dropdown(
                        "color-profile-button",
                        profile.map(|p| p.label().to_owned()).unwrap_or_default(),
                        140.0,
                        None,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.color_profile_asked = true;
                        cx.notify();
                    })),
                ),
            )
            .child(separator())
            .child(header("Local variables", vars == 0))
            .child(
                row().child(
                    dropdown(
                        "variables-open-window",
                        format!("Open variables ({vars})"),
                        200.0,
                        Some(crate::engine::icons::Icon::Styles),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.variables_dialog =
                            Some(Rc::new(RefCell::new(VariablesDialogState::default())));
                        cx.notify();
                    })),
                ),
            )
            .child(separator())
            .child(header("Local styles", !styles))
            .child(separator())
            .child(header("Check designs", false))
            .child(
                row().child(
                    div()
                        .id("check-designs-button")
                        .debug_selector(|| "check-designs-button".to_owned())
                        .flex()
                        .items_center()
                        .h(px(24.0))
                        .px(px(10.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(rgb(t.border))
                        .hover(|style| style.bg(rgb(t.hover)))
                        .text_size(px(11.0))
                        .text_color(rgb(t.text))
                        .child("Find hard-coded values")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.check_designs_asked = true;
                            cx.notify();
                        })),
                ),
            )
            .child(separator())
            // export_panel::page_section: the whole page as one PNG.
            .child(header("Export", false))
            .child(
                row().child(
                    div()
                        .id("export-page-png")
                        .debug_selector(|| "export-page-png".to_owned())
                        .flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .h(px(28.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(rgb(t.border))
                        .hover(|style| style.bg(rgb(t.hover)))
                        .text_size(px(11.0))
                        .text_color(rgb(t.text))
                        .child("Export page as PNG")
                        .on_click(cx.listener(|this, _, _, cx| {
                            // The shell owns the save dialog.
                            if let Some(engine) = this.engine.clone() {
                                let session = engine.read(cx).session_handle();
                                session
                                    .borrow_mut()
                                    .ui_requests
                                    .push(figcraft_engine::UiRequest {
                                        kind: "export.page".into(),
                                        data: serde_json::json!({}),
                                    });
                            }
                            cx.notify();
                        })),
                ),
            )
            .child(separator())
            .into_any_element()
    }

    fn design_body(&self, selected: &[model::DesignObject], cx: &mut Context<Self>) -> AnyElement {
        match selected {
            [] => self.page_section(cx),
            [object] => {
                let selection = std::slice::from_ref(object);
                // Typography appears only when the object has text, and the
                // content travels with it. Figma groups them for the same
                // reason: a font size with nothing to set is a control that
                // cannot mean anything.
                let typography = match object.text_content.as_deref() {
                    Some(text) => {
                        let text = text.to_owned();
                        column()
                            .child(text_block(&text))
                            .child(self.typography_fields(selection, cx))
                            .child(self.typography_section(cx))
                    }
                    None => section_body().child(empty_note("This layer has no text")),
                };
                column()
                    .child(self.layer_header(object, cx))
                    .child(self.position_section(selection, cx))
                    .child(self.layout_section(selection, cx))
                    .child(self.inspector_section(
                        "Appearance",
                        SectionSlot::APPEARANCE,
                        self.appearance_fields(selection, cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Arrange",
                        SectionSlot::ARRANGE,
                        self.arrange_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Typography",
                        SectionSlot::TYPOGRAPHY,
                        typography,
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Effects",
                        SectionSlot::EFFECTS,
                        self.effects_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Export",
                        SectionSlot::EXPORT,
                        self.export_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Styles",
                        SectionSlot::STYLES,
                        self.styles_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Assets",
                        SectionSlot::ASSETS,
                        self.assets_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Accessibility",
                        SectionSlot::A11Y,
                        self.a11y_section(cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Variables",
                        SectionSlot::VARIABLES,
                        self.variables_section(cx),
                        cx,
                    ))
                    .child(self.scale_inspector_section(cx))
                    .child(self.selection_colors_section(cx))
                    .child(self.inspector_section(
                        "Versions",
                        SectionSlot::VERSIONS,
                        self.versions_section(cx),
                        cx,
                    ))
                    .child(self.components_section(cx))
                    .child(self.comments_section(cx))
                    .into_any_element()
            }
            _ => {
                let mut sections = column()
                    .child(multi_header(selected.len()))
                    .child(self.position_section(selected, cx))
                    // The layout section is here too: a selection of several
                    // frames has one layout each, and a disagreement about it
                    // is a disagreement the panel has to say out loud.
                    .child(self.layout_section(selected, cx))
                    .child(self.inspector_section(
                        "Appearance",
                        SectionSlot::APPEARANCE,
                        self.appearance_fields(selected, cx),
                        cx,
                    ))
                    .child(self.inspector_section(
                        "Arrange",
                        SectionSlot::ARRANGE,
                        self.arrange_section(cx),
                        cx,
                    ));
                // Typography is offered when any selected object has text: a
                // mixed selection of shapes and words still has words in it, and
                // setting one colour applies to all of them at once.
                if selected.iter().any(|object| object.text_content.is_some()) {
                    sections = sections.child(
                        self.inspector_section(
                            "Typography",
                            SectionSlot::TYPOGRAPHY,
                            column()
                                .child(self.typography_fields(selected, cx))
                                .child(self.typography_section(cx)),
                            cx,
                        ),
                    );
                }
                // The Effects section is here for the MULTI-selection, and that
                // is the whole point of the per-property fold: this is where
                // "Mixed" is reachable. A single selection can never disagree
                // with itself.
                sections = sections.child(self.inspector_section(
                    "Effects",
                    SectionSlot::EFFECTS,
                    self.effects_section(cx),
                    cx,
                ));
                // The Accessibility section is here for the MULTI-selection too:
                // that is where "Mixed" is reachable.
                sections = sections.child(self.inspector_section(
                    "Accessibility",
                    SectionSlot::A11Y,
                    self.a11y_section(cx),
                    cx,
                ));
                sections = sections.child(self.scale_inspector_section(cx));
                sections = sections.child(self.selection_colors_section(cx));
                sections = sections.child(self.inspector_section(
                    "Versions",
                    SectionSlot::VERSIONS,
                    self.versions_section(cx),
                    cx,
                ));
                sections.into_any_element()
            }
        }
    }

    fn layer_header(&self, object: &model::DesignObject, cx: &mut Context<Self>) -> Div {
        column().child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(14.0))
                .py(px(13.0))
                .border_b_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(theme::tokens_now().text_tertiary))
                                .child("▱"),
                        )
                        .child(self.object_name(object, cx)),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(object.kind.clone()),
                ),
        )
    }

    /// The object's name, or the rename buffer while one is open.
    ///
    /// Clicking the name opens a rename; the typed text is a buffer in this
    /// view and becomes a real name only when Enter hands it to the engine as
    /// one semantic operation. Escape and an empty name abandon it, leaving the
    /// document untouched.
    fn object_name(&self, object: &model::DesignObject, cx: &mut Context<Self>) -> Stateful<Div> {
        let renaming = self
            .rename
            .as_ref()
            .filter(|session| session.id == object.id)
            .map(|session| session.buffer.clone());
        let name = div()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if renaming.is_some() {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().text
            }))
            .child(match &renaming {
                Some(buffer) => format!("{buffer}|"),
                None => object.name.clone(),
            });
        let id = object.id;
        let already_open = renaming.is_some();
        let name = if already_open {
            name.cursor_text()
        } else {
            name.cursor_pointer()
        };
        name.id(SharedString::from(format!("rename-{}", object.id.0)))
            // A test looks the name up by the engine's node id, so a test can
            // say which layer the panel is showing. A no-op in a release build.
            .debug_selector(|| format!("rename-{}", object.id.0))
            .on_click(cx.listener(move |this, _, _, cx| {
                if already_open {
                    return;
                }
                this.rename = Some(RenameSession::opening(id));
                cx.notify();
            }))
    }

    // ── Sections ────────────────────────────────────────────────────────────

    /// The vector edit surface's model, when a vector is being edited.
    ///
    /// While the canvas is in vector edit mode the Design panel shows the
    /// POINTS, not the layer -- that is what figcraft does, and the points
    /// are a different set of facts with a different set of commands.
    fn vector_model(&self, cx: &mut Context<Self>) -> Option<panel_vector::VectorModel> {
        let engine = self.engine.as_ref()?;
        engine.read(cx).with_session(|session| {
            let edit = figcraft_engine::vectoredit::editing(session).ok()?;
            let doc = session.doc().ok()?;
            Some(panel_vector::VectorModel::read(doc, &edit))
        })
    }

    fn position_section(&self, selected: &[model::DesignObject], cx: &mut Context<Self>) -> Div {
        // A VECTOR IN EDIT MODE SHOWS ITS POINTS, not the layer.
        //
        // The layer's own position and size are the wrong facts here: the
        // points have their own transform box, their own corner radius, their
        // own mirroring, and their own cap and join. So the section is
        // replaced, not added to.
        if let Some(model) = self.vector_model(cx) {
            return self.inspector_section(
                model.title(),
                SectionSlot::POSITION,
                panel_vector::section(&model),
                cx,
            );
        }
        let object = selected.first().map(|object| object.id);
        let count = selected.len();
        let body = section_body()
            .child(field_pair(
                self.panel_number_field(
                    Property::X,
                    object,
                    selected_value(selected, Property::X),
                    count,
                    cx,
                ),
                self.panel_number_field(
                    Property::Y,
                    object,
                    selected_value(selected, Property::Y),
                    count,
                    cx,
                ),
            ))
            .child(field_pair(
                self.panel_number_field(
                    Property::Width,
                    object,
                    selected_value(selected, Property::Width),
                    count,
                    cx,
                ),
                self.panel_number_field(
                    Property::Height,
                    object,
                    selected_value(selected, Property::Height),
                    count,
                    cx,
                ),
            ));
        self.inspector_section("Position and size", SectionSlot::POSITION, body, cx)
    }

    /// The layout section: the auto layout of what is selected.
    ///
    /// The engine's own model, read through the model and written through the
    /// engine's commands — the same contract the engine's own design panel
    /// uses. Every row is one of the engine's layout properties, and every one
    /// of them says which of the three states it is in.
    fn layout_section(&self, selected: &[model::DesignObject], cx: &mut Context<Self>) -> Div {
        let ids: Vec<model::EngineObjectId> = selected.iter().map(|object| object.id).collect();
        let in_layout = self.in_layout_of(&ids, cx);
        let grid_parent = self.grid_parent_of(&ids, cx);
        let state = LayoutState::read(selected).with_clip(self.clip_of(&ids, cx));
        let frames = !selected.is_empty() && selected.iter().all(|object| object.frame_like);
        // An instance's layers take their layout from the main component.
        let availability = if self.in_instance_of(&ids, cx) {
            Availability::Disabled(IN_INSTANCE)
        } else {
            layout_availability(&state, frames)
        };
        // The engine's own name for the section: "Auto layout" once there is
        // one, "Layout" before that.
        let title = match state.present {
            Fold::One(true) => "Auto layout",
            _ => "Layout",
        };
        let body = self.layout_body(
            &state,
            availability,
            frames,
            in_layout,
            grid_parent,
            selected,
            cx,
        );
        // The engine adds a layout to frames and converts a single group in
        // place, so the button is offered for both - the reference does.
        let can_layout = frames
            || (selected.len() == 1
                && selected
                    .first()
                    .is_some_and(|object| object.kind.eq_ignore_ascii_case("group")));
        let action = self.layout_action(&state, can_layout, cx);
        self.inspector_section_with(title, SectionSlot::LAYOUT, action, body, cx)
    }

    /// The header's button: add or remove the auto layout.
    ///
    /// The engine's own commands, because they are the ones that know what
    /// adding a layout means: the gap and the padding are read off the
    /// children rather than guessed at.
    fn layout_action(
        &self,
        state: &LayoutState,
        can_layout: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let ids = self.selection(cx);
        if ids.is_empty() {
            return None;
        }
        let (command, label, selector) = match state.present {
            // Adding a layout to a frame that already has one would wrap it in
            // a new frame instead, so the button is only offered when there is
            // none to add.
            Fold::One(false) if can_layout => {
                ("layout.add", "＋ Add auto layout", "inspector-layout-add")
            }
            Fold::One(true) | Fold::Mixed => (
                "layout.remove",
                "− Remove auto layout",
                "inspector-layout-remove",
            ),
            _ => return None,
        };
        let params = serde_json::json!({
            "ids": ids.iter().map(|id| id.0).collect::<Vec<_>>(),
        });
        Some(
            div()
                .id(SharedString::from(selector))
                .debug_selector(|| selector.to_owned())
                .px(px(6.0))
                .py(px(3.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    // The header is a click target too: without this the click
                    // would also collapse the section it belongs to.
                    cx.stop_propagation();
                    this.run(command, params.clone(), cx);
                }))
                .into_any_element(),
        )
    }

    /// The layout rows: the direction, the alignment, the spacing, and clip.
    #[expect(
        clippy::too_many_arguments,
        reason = "the layout row's inputs are independent"
    )]
    fn layout_body(
        &self,
        state: &LayoutState,
        availability: Availability,
        frames: bool,
        in_layout: bool,
        grid_parent: bool,
        selected: &[model::DesignObject],
        cx: &mut Context<Self>,
    ) -> Div {
        let mut body = section_body();
        // The reason the rows cannot be used, said out loud. A dimmed row with
        // no explanation is a row the user has to guess about.
        if let Some(reason) = availability.reason() {
            body = body.child(disabled_note(reason));
        }
        body = body.child(self.layout_direction(state, availability, cx));
        // The reference shows sizing for auto layout frames (and their children): a
        // layer in a layout frame is sized by its parent, so it has the row even
        // without a layout of its own. A selection with neither has none.
        let sizing = match state.present {
            Fold::One(true) => Some(availability),
            // A child of a layout frame is sized by it - unless it sits in an
            // instance, whose layout is the main component's.
            _ if in_layout => Some(if availability == Availability::Disabled(IN_INSTANCE) {
                availability
            } else {
                Availability::Supported
            }),
            _ => None,
        };
        if let Some(sizing) = sizing {
            body =
                body.child(self.layout_sizing(state, sizing, grid_parent, in_layout, selected, cx));
        }
        body = body.child(self.layout_alignment(state, availability, cx));
        body = body.child(self.layout_spacing(state, availability, cx));
        // The spacing between the selection's tracks is the selection's, not a
        // layout's: the reference offers it here too.
        body = body.child(self.layout_selection_spacing(selected, cx));
        // Clip is a frame fact, not a layout one: the reference offers it to
        // every frame, with or without an auto layout.
        if frames {
            body = body.child(self.layout_clip(state, selected, cx));
        }
        body
    }

    /// The direction of the flow, and whether it wraps.
    ///
    /// The engine's three directions, in the engine's own order: vertical,
    /// horizontal and grid.
    fn layout_direction(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = availability.is_editable();
        let selected = match state.mode {
            Fold::One(model::LayoutMode::Vertical) => Some(0),
            Fold::One(model::LayoutMode::Horizontal) => Some(1),
            Fold::One(model::LayoutMode::Grid) => Some(2),
            _ => None,
        };
        let word = if state.mode.is_mixed() {
            Some(MIXED)
        } else {
            None
        };
        let direction = segmented(
            "inspector-layout-direction",
            &[
                ("Vertical", enabled),
                ("Horizontal", enabled),
                ("Grid", enabled),
            ],
            selected,
            word,
            false,
            |index, this: &mut Inspector, cx: &mut Context<Inspector>| {
                let mode = match index {
                    0 => model::LayoutMode::Vertical,
                    1 => model::LayoutMode::Horizontal,
                    _ => model::LayoutMode::Grid,
                };
                this.commit_layout(model::LayoutEdit::Mode(mode), cx);
            },
            cx,
        );
        // The direction and the wrap are two things, so they are two rows: the
        // direction's three words are as wide as the panel allows, and the wrap
        // would run off the edge beside them.
        let mut rows = column().gap_2();
        rows = rows.child(div().flex().items_center().gap_2().child(direction));
        // Wrap belongs to the flow: a horizontal one wraps into rows, a
        // vertical one into columns. A grid has no wrap to offer.
        if !state.is_grid() {
            rows = rows.child(self.layout_wrap(state, enabled, cx));
        }
        rows
    }

    /// The wrap toggle.
    fn layout_wrap(&self, state: &LayoutState, enabled: bool, cx: &mut Context<Self>) -> Div {
        let on = state.wrap == Fold::One(true);
        let word = if state.wrap.is_mixed() {
            Some(MIXED)
        } else {
            None
        };
        segmented(
            "inspector-layout-wrap",
            &[("Wrap", enabled)],
            if on { Some(0) } else { None },
            word,
            false,
            move |_, this: &mut Inspector, cx: &mut Context<Inspector>| {
                this.commit_layout(model::LayoutEdit::Wrap(!on), cx);
            },
            cx,
        )
    }

    /// How the selection is sized on each axis: fixed, hugging its contents, or
    /// filling its parent.
    fn layout_sizing(
        &self,
        state: &LayoutState,
        availability: Availability,
        grid_parent: bool,
        in_layout: bool,
        selected: &[model::DesignObject],
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = availability.is_editable();
        // The options the reference offers: Hug only where the layer can hug (it
        // has a layout or is text), Fill only where a parent lays it out.
        let text = selected
            .first()
            .is_some_and(|object| object.text_content.is_some());
        let options = model::sizing_options(state.present == Fold::One(true), text, in_layout);
        // One row, as the reference has W, H and the proportion link on one: a row
        // per axis pushes the rest of the panel below the fold.
        let row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(self.sizing_axis(
                "W",
                state.sizing_h,
                "inspector-layout-sizing-w",
                model::LayoutEdit::SizingH,
                enabled,
                &options,
                cx,
            ))
            .child(self.sizing_axis(
                "H",
                state.sizing_v,
                "inspector-layout-sizing-h",
                model::LayoutEdit::SizingV,
                enabled,
                &options,
                cx,
            ))
            .child(self.layout_link(state, enabled, cx))
            .child(self.limit_menu(state, selected, enabled, cx))
            .child(self.settings_chip(cx));
        let object = selected.first().map(|object| object.id);
        let count = selected.len();
        let mut rows = column().gap_1().child(row);
        // A limit's field shows once the limit exists, as the reference's does:
        // the menu adds the first one.
        if state.min_w.value().is_some() || state.max_w.value().is_some() {
            rows = rows.child(field_pair(
                self.panel_number_field(Property::MinWidth, object, state.min_w, count, cx),
                self.panel_number_field(Property::MaxWidth, object, state.max_w, count, cx),
            ));
        }
        if state.min_h.value().is_some() || state.max_h.value().is_some() {
            rows = rows.child(field_pair(
                self.panel_number_field(Property::MinHeight, object, state.min_h, count, cx),
                self.panel_number_field(Property::MaxHeight, object, state.max_h, count, cx),
            ));
        }
        // How many cells a grid item takes: a fact of the grid it is IN, so it
        // shows when the parent is a grid, not when the layer itself is one.
        if grid_parent {
            rows = rows.child(field_pair(
                self.panel_number_field(
                    Property::GridColumnSpan,
                    object,
                    state.column_span,
                    count,
                    cx,
                ),
                self.panel_number_field(Property::GridRowSpan, object, state.row_span, count, cx),
            ));
            // Where the item sits in its cell: auto follows the frame.
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.align_axis(
                        "H",
                        state.align_h,
                        ["Auto", "Left", "Center", "Right"],
                        "inspector-grid-align-h",
                        model::LayoutEdit::GridAlignH,
                        enabled,
                        cx,
                    ))
                    .child(self.align_axis(
                        "V",
                        state.align_v,
                        ["Auto", "Top", "Center", "Bottom"],
                        "inspector-grid-align-v",
                        model::LayoutEdit::GridAlignV,
                        enabled,
                        cx,
                    )),
            );
            // Which cell the item is anchored to (auto placement otherwise).
            let anchored = state.grid_column.value().is_some() || state.grid_row.value().is_some();
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(self.panel_number_field(
                        Property::GridColumn,
                        object,
                        state.grid_column,
                        count,
                        cx,
                    )))
                    .child(div().flex_1().child(self.panel_number_field(
                        Property::GridRow,
                        object,
                        state.grid_row,
                        count,
                        cx,
                    )))
                    .child(self.grid_auto(anchored, enabled, cx)),
            );
        }
        // The tracks are the grid's own: they show while the layer is one, not
        // while its parent is.
        if state.is_grid() {
            let ids: Vec<model::EngineObjectId> = selected.iter().map(|object| object.id).collect();
            // Each track's size and sizing: the columns, then the rows. As many
            // rows as the layout has tracks (a track with no spec yet is the
            // engine's default).
            for (axis, tracks, count_of) in [
                (
                    model::TrackAxis::Columns,
                    state.column_tracks.clone(),
                    state.grid_columns,
                ),
                (
                    model::TrackAxis::Rows,
                    state.row_tracks.clone(),
                    state.grid_rows,
                ),
            ] {
                // The count is document data: a huge one would build that many
                // UI rows and freeze the window. The cap is a drawing limit,
                // not a document limit; every existing track is still shown.
                const MAX_GRID_TRACKS: usize = 256;
                let authored = count_of.value().unwrap_or(0.0) as usize;
                let n = authored.min(MAX_GRID_TRACKS).max(tracks.len());
                for index in 0..n {
                    let track = tracks.get(index).copied().unwrap_or_default();
                    let letter = if axis == model::TrackAxis::Columns {
                        "C"
                    } else {
                        "R"
                    };
                    rows = rows.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .w(px(24.0))
                                    .text_xs()
                                    .text_color(rgb(theme::tokens_now().text_secondary))
                                    .child(SharedString::from(format!("{letter}{}", index + 1))),
                            )
                            .child(div().flex_1().child(self.panel_number_field(
                                Property::Track {
                                    axis,
                                    index,
                                    sizing: model::TrackSizing(track.sizing),
                                },
                                object,
                                Fold::One(track.value as f32),
                                count,
                                cx,
                            )))
                            .child(self.track_sizing(axis, index, track.sizing, enabled, &ids, cx)),
                    );
                }
            }
        }
        rows
    }

    /// The reset back to automatic grid placement, dimmed while nothing is anchored.
    fn grid_auto(&self, anchored: bool, enabled: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut chip = div()
            .id("inspector-grid-auto")
            .debug_selector(|| "inspector-grid-auto".to_owned())
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(6.0))
            .rounded_sm()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child("Auto");
        if anchored && enabled {
            chip = chip
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.commit_layout(model::LayoutEdit::GridAuto, cx);
                }));
        } else {
            chip = chip.opacity(0.4);
        }
        chip
    }

    /// One grid track's sizing: its word, and a click for the next.
    fn track_sizing(
        &self,
        axis: model::TrackAxis,
        index: usize,
        sizing: figcraft_doc::Sizing,
        enabled: bool,
        ids: &[model::EngineObjectId],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        use figcraft_doc::Sizing;
        let word = match sizing {
            Sizing::Fixed => "Fixed",
            Sizing::Hug => "Hug",
            Sizing::Fill => "Fill",
        };
        let selector = format!("inspector-track-{}-{index}", axis.key());
        let mut menu = Menu::new();
        for option in [Sizing::Fixed, Sizing::Hug, Sizing::Fill] {
            let (command, params) = model::layout_command(
                &model::LayoutEdit::Track {
                    axis,
                    index,
                    sizing: option,
                    value: None,
                },
                ids,
            );
            let word = match option {
                Sizing::Fixed => "Fixed",
                Sizing::Hug => "Hug",
                Sizing::Fill => "Fill",
            };
            menu = menu.check(
                option == sizing,
                word,
                "",
                MenuCommand::new(command, params),
            );
        }
        let chip = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(6.0))
            .rounded_sm()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(word);
        if !enabled {
            return chip;
        }
        chip.cursor_pointer()
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let at = event.position();
                this.menu = Some(menu.clone());
                this.menu_state.borrow_mut().toggle(
                    "inspector-menu",
                    MenuRect::new(f32::from(at.x), f32::from(at.y), 0.0, 0.0),
                );
                if !this.menu_state.borrow().is_open("inspector-menu") {
                    this.menu = None;
                }
                cx.notify();
            }))
    }

    /// One axis's alignment in a grid cell: its letter, the setting, and a click for the next.
    #[expect(
        clippy::too_many_arguments,
        reason = "the axis cell's inputs are independent"
    )]
    fn align_axis(
        &self,
        axis: &'static str,
        value: Fold<figcraft_doc::CellAlign>,
        labels: [&'static str; 4],
        selector: &'static str,
        edit: fn(Option<figcraft_doc::CellAlign>) -> model::LayoutEdit,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        use figcraft_doc::CellAlign;

        let options = [
            None,
            Some(CellAlign::Min),
            Some(CellAlign::Center),
            Some(CellAlign::Max),
        ];
        let current = match value {
            Fold::One(align) => Some(align),
            _ => None,
        };
        let at = options
            .iter()
            .position(|option| *option == current)
            .unwrap_or(0);
        let next = options[(at + 1) % options.len()];
        let word = if value.is_mixed() { MIXED } else { labels[at] };
        let mut chip = div()
            .id(SharedString::from(selector))
            .debug_selector(move || selector.to_owned())
            .flex()
            .flex_1()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .rounded_sm()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(SharedString::from(format!("{axis} {word}")));
        if enabled {
            chip = chip
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.commit_layout(edit(next), cx);
                }));
        }
        chip
    }

    /// The proportion lock: with it on, resizing one side moves the other.
    fn layout_link(
        &self,
        state: &LayoutState,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let locked = state.constrain == Fold::One(true);
        let word = state.constrain.is_mixed().then_some(MIXED);
        let mut chip = div()
            .id("inspector-layout-link")
            .debug_selector(|| "inspector-layout-link".to_owned())
            .flex()
            .items_center()
            .justify_center()
            .w(px(22.0))
            .h(px(22.0))
            .rounded_sm()
            .bg(rgb(if locked {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().bg
            }))
            .text_xs()
            .text_color(rgb(if locked {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().text_tertiary
            }))
            .child(word.unwrap_or("⛓"));
        if enabled {
            chip = chip
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.commit_layout(model::LayoutEdit::ConstrainProportions(!locked), cx);
                }));
        }
        chip
    }

    /// One axis's sizing: its letter, the mode it is in, and a click for the next.
    #[expect(
        clippy::too_many_arguments,
        reason = "the axis cell's inputs are independent"
    )]
    fn sizing_axis(
        &self,
        axis: &'static str,
        sizing: Fold<figcraft_doc::Sizing>,
        selector: &'static str,
        edit: fn(figcraft_doc::Sizing) -> model::LayoutEdit,
        enabled: bool,
        options: &[figcraft_doc::Sizing],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = match sizing {
            Fold::One(sizing) => Some(sizing),
            _ => None,
        };
        let word = match current {
            Some(figcraft_doc::Sizing::Fixed) => "Fixed",
            Some(figcraft_doc::Sizing::Hug) => "Hug",
            Some(figcraft_doc::Sizing::Fill) => "Fill",
            None => MIXED,
        };
        // The three modes are one control that cycles: the row is too narrow for
        // two segmented controls and the lock beside them.
        let next = model::next_sizing(current, options);
        let mut chip = div()
            .id(SharedString::from(selector))
            .debug_selector(move || selector.to_owned())
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(6.0))
            .rounded_sm()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(SharedString::from(format!("{axis} {word}")));
        if enabled {
            chip = chip
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.commit_layout(edit(next), cx);
                }));
        }
        chip
    }
    /// The layout's advanced settings, grouped as the reference groups them:
    /// the strokes and the canvas stacking as labelled rows with their own
    /// menus, and the text baselines under them (a horizontal stack only).
    fn layout_settings(
        &self,
        state: &LayoutState,
        availability: Availability,
        selected: &[model::DesignObject],
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = availability.is_editable();
        let ids: Vec<model::EngineObjectId> = selected.iter().map(|object| object.id).collect();
        let strokes = state.strokes_included == Fold::One(true);
        let stacking = state.reverse_z == Fold::One(true);
        let mut body = column().gap_2();
        body = body.child(setting_row(
            "Strokes",
            self.setting_menu(
                "inspector-layout-strokes",
                strokes_word(state.strokes_included),
                enabled,
                Menu::new()
                    .check(
                        strokes,
                        "Included in layout",
                        "",
                        layout_menu_command(model::LayoutEdit::StrokesIncluded(true), &ids),
                    )
                    .check(
                        !strokes,
                        "Excluded from layout",
                        "",
                        layout_menu_command(model::LayoutEdit::StrokesIncluded(false), &ids),
                    ),
                cx,
            ),
        ));
        body = body.child(setting_row(
            "Canvas stacking",
            self.setting_menu(
                "inspector-layout-reverse",
                stacking_word(state.reverse_z),
                enabled,
                Menu::new()
                    .check(
                        !stacking,
                        "Last on top",
                        "",
                        layout_menu_command(model::LayoutEdit::ReverseZ(false), &ids),
                    )
                    .check(
                        stacking,
                        "First on top",
                        "",
                        layout_menu_command(model::LayoutEdit::ReverseZ(true), &ids),
                    ),
                cx,
            ),
        ));
        // Text baselines only mean something on a horizontal stack.
        if matches!(state.mode, Fold::One(model::LayoutMode::Horizontal)) {
            body = body.child(self.layout_baselines(state, availability, cx));
        }
        body
    }

    /// A layout setting's dropdown: the word for its value, opening `menu`
    /// under it in the panel's one menu.
    fn setting_menu(
        &self,
        selector: &'static str,
        label: &'static str,
        enabled: bool,
        menu: Menu,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let trigger = div()
            .id(SharedString::from(selector))
            .debug_selector(move || selector.to_owned())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .w(px(120.0))
            .px(px(8.0))
            .py(px(5.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(SharedString::from(label))
            .child(
                div()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("▾"),
            );
        if !enabled {
            return trigger.opacity(0.55);
        }
        trigger
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                let at = event.position();
                this.menu = Some(menu.clone());
                this.menu_state.borrow_mut().toggle(
                    "inspector-menu",
                    MenuRect::new(f32::from(at.x), f32::from(at.y), 0.0, 0.0),
                );
                if !this.menu_state.borrow().is_open("inspector-menu") {
                    this.menu = None;
                }
                cx.notify();
            }))
    }

    /// The button that opens the layout settings where it is clicked.
    fn settings_chip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.layout_settings.is_some();
        div()
            .id("inspector-layout-settings")
            .debug_selector(|| "inspector-layout-settings".to_owned())
            .flex()
            .items_center()
            .justify_center()
            .w(px(22.0))
            .h(px(22.0))
            .rounded_sm()
            .bg(rgb(if open {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().bg
            }))
            .text_xs()
            .text_color(rgb(if open {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().text_tertiary
            }))
            .cursor_pointer()
            .child("⋯")
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                let at = event.position();
                this.layout_settings = if this.layout_settings.is_some() {
                    None
                } else {
                    Some(gpui::point(f32::from(at.x), f32::from(at.y)))
                };
                cx.notify();
            }))
    }

    /// The layout settings, floating in a popover where they were opened.
    fn settings_popover(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(at) = self.layout_settings else {
            return div().into_any_element();
        };
        let selected = self.selected(cx);
        let ids: Vec<model::EngineObjectId> = selected.iter().map(|object| object.id).collect();
        let state = LayoutState::read(&selected);
        let frames = !selected.is_empty() && selected.iter().all(|object| object.frame_like);
        // An instance's layers take their layout from the main component, so
        // the popover's rows are disabled there too.
        let availability = if self.in_instance_of(&ids, cx) {
            Availability::Disabled(IN_INSTANCE)
        } else {
            layout_availability(&state, frames)
        };
        let content = self.layout_settings(&state, availability, &selected, cx);
        let screen = figcraft_geom::Rect::new(
            0.0,
            0.0,
            f64::from(window.viewport_size().width),
            f64::from(window.viewport_size().height),
        );
        // The chip that opened it is held out, so its own click toggles it shut.
        let hold = figcraft_geom::Rect::new(
            f64::from(at.x) - 11.0,
            f64::from(at.y) - 11.0,
            f64::from(at.x) + 11.0,
            f64::from(at.y) + 11.0,
        );
        widget_popover::PopoverCard::new(
            "Auto layout",
            // Under the chip that opened it, not over it.
            figcraft_geom::Point::new(f64::from(at.x), f64::from(at.y) + 14.0),
            screen,
        )
        .hold(hold)
        .element(
            content,
            |this: &mut Inspector, _window, cx| {
                this.layout_settings = None;
                cx.notify();
            },
            cx,
        )
    }

    /// The limits menu: add a min or max for an axis from the layer's size, or remove
    /// both. It opens the panel's one menu (`inspector-menu`).
    /// The limit items a menu offers: a size with no single value (Mixed) seeds
    /// nothing, and a limit already set is not offered again.
    fn limit_items(
        width: Option<f32>,
        height: Option<f32>,
        limits: [bool; 4],
    ) -> Vec<(&'static str, serde_json::Value)> {
        let [min_w, max_w, min_h, max_h] = limits;
        let mut items = Vec::new();
        if let Some(width) = width {
            if !min_w {
                items.push(("Add min width", serde_json::json!({ "minWidth": width })));
            }
            if !max_w {
                items.push(("Add max width", serde_json::json!({ "maxWidth": width })));
            }
        }
        if let Some(height) = height {
            if !min_h {
                items.push(("Add min height", serde_json::json!({ "minHeight": height })));
            }
            if !max_h {
                items.push(("Add max height", serde_json::json!({ "maxHeight": height })));
            }
        }
        items
    }

    fn limit_menu(
        &self,
        state: &LayoutState,
        selected: &[model::DesignObject],
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ids: Vec<u64> = selected.iter().map(|object| object.id.0).collect();
        // A mixed size has no number to seed a limit with: nothing is offered
        // for it rather than a limit of zero, which would collapse the layers.
        let has = |limit: Fold<f32>| limit.value().is_some();
        let (min_w, max_w) = (has(state.min_w), has(state.max_w));
        let (min_h, max_h) = (has(state.min_h), has(state.max_h));
        let set = |props: serde_json::Value| {
            MenuCommand::new(
                "node.set",
                serde_json::json!({ "ids": &ids, "props": props }),
            )
        };
        let mut menu = Menu::new();
        for (label, props) in Self::limit_items(
            state.width.value(),
            state.height.value(),
            [min_w, max_w, min_h, max_h],
        ) {
            menu = menu.item(label, set(props));
        }
        if min_w || max_w || min_h || max_h {
            menu = menu.separator();
            if min_w || max_w {
                menu = menu.item(
                    "Remove width limits",
                    set(serde_json::json!({ "minWidth": null, "maxWidth": null })),
                );
            }
            if min_h || max_h {
                menu = menu.item(
                    "Remove height limits",
                    set(serde_json::json!({ "minHeight": null, "maxHeight": null })),
                );
            }
        }
        let mut chip = div()
            .id("inspector-layout-limits")
            .debug_selector(|| "inspector-layout-limits".to_owned())
            .flex()
            .items_center()
            .justify_center()
            .h(px(24.0))
            .px(px(6.0))
            .rounded_sm()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child("Limits");
        if enabled && !menu.is_empty() {
            chip = chip.cursor_pointer().on_click(cx.listener(
                move |this, event: &gpui::ClickEvent, _, cx| {
                    let at = event.position();
                    this.menu = Some(menu.clone());
                    this.menu_state.borrow_mut().open(
                        "inspector-menu",
                        MenuRect::new(f32::from(at.x), f32::from(at.y), 0.0, 0.0),
                    );
                    cx.notify();
                },
            ));
        }
        chip
    }

    /// The alignment of the items, and the gap between them.
    fn layout_alignment(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        div()
            .flex()
            .gap_2()
            .child(self.alignment_picker(state, availability, cx))
            .child(self.gap_column(state, availability, cx))
    }

    /// The text baselines setting: the reference's checkbox row, in the
    /// settings popover. A horizontal stack only, because a vertical one
    /// stacks the text on top of itself.
    fn layout_baselines(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = availability.is_editable();
        let on = state.cross_align == Fold::One(model::CrossAlign::Baseline);
        let mut row = div()
            .id("inspector-layout-baselines")
            .debug_selector(|| "inspector-layout-baselines".to_owned())
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(14.0))
                    .h(px(14.0))
                    .rounded_sm()
                    .border_1()
                    .border_color(rgb(if on {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().border
                    }))
                    .bg(rgb(if on {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().bg
                    }))
                    .text_xs()
                    .text_color(rgb(if on {
                        theme::tokens_now().bg
                    } else {
                        theme::tokens_now().text
                    }))
                    .child(if on { "✓" } else { "" }),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child("Align text baselines"),
            );
        if state.cross_align.is_mixed() {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(MIXED),
            );
        }
        if enabled {
            row = row
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let align = if on {
                        model::CrossAlign::Min
                    } else {
                        model::CrossAlign::Baseline
                    };
                    this.commit_layout(model::LayoutEdit::CrossAlign(align), cx);
                }));
        } else {
            row = row.opacity(0.55);
        }
        row
    }

    /// The clip setting: whether a frame cuts its children to its bounds.
    ///
    /// A frame fact rather than an auto layout one, so it is offered for every
    /// frame selection, with or without a layout, and it does not go through
    /// the layout commands: a click is one `node.set` of the flipped value,
    /// the same command the engine's own panel runs. A selection that
    /// disagrees shows the mixed mark and a click turns every frame on, which
    /// is what the reference's unchecked box does.
    fn layout_clip(
        &self,
        state: &LayoutState,
        selected: &[model::DesignObject],
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        // The reference's three marks: on, off, and the selection disagrees.
        let mark = match state.clip {
            Some(true) => "☑",
            Some(false) => "☐",
            None => "◩",
        };
        let next = !matches!(state.clip, Some(true));
        let ids: Vec<u64> = selected.iter().map(|object| object.id.0).collect();
        div()
            .id("inspector-layout-clip")
            .debug_selector(|| "inspector-layout-clip".to_owned())
            .flex()
            .items_center()
            .gap_2()
            .cursor_pointer()
            .child(
                div()
                    .w(px(14.0))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(mark),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child("Clip content"),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.run(
                    "node.set",
                    serde_json::json!({ "ids": ids, "props": { "clip": next } }),
                    cx,
                );
            }))
    }

    /// The alignment picker: the main axis across, the cross axis down.
    ///
    /// Nine cells, each a main alignment and a cross alignment together. An
    /// auto gap keeps its mode — the free space is still spread out — so the
    /// cells only pick the cross alignment there.
    fn alignment_picker(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        let enabled = availability.is_editable();
        // A vertical flow runs down, so its main axis is the column.
        let horizontal = !matches!(state.mode, Fold::One(model::LayoutMode::Vertical));
        let main = match state.main_align {
            Fold::One(align) if align.is_auto_gap() => SPREAD,
            Fold::One(model::MainAlign::Min) => 0,
            Fold::One(model::MainAlign::Center) => 1,
            Fold::One(model::MainAlign::Max) => 2,
            _ => NOTHING,
        };
        // Wrapped lines spread across the flow light the whole cross axis, the
        // way an auto gap lights the whole main one.
        let cross = if state.spread_lines() {
            SPREAD
        } else {
            match state.cross_align {
                Fold::One(model::CrossAlign::Min) | Fold::One(model::CrossAlign::Baseline) => 0,
                Fold::One(model::CrossAlign::Center) => 1,
                Fold::One(model::CrossAlign::Max) => 2,
                _ => NOTHING,
            }
        };
        let mut picker = column().gap_1();
        for row in 0..3 {
            let mut line = div().flex().gap_1();
            for col in 0..3 {
                let (main_i, cross_i) = if horizontal { (col, row) } else { (row, col) };
                let on =
                    (main == main_i || main == SPREAD) && (cross == cross_i || cross == SPREAD);
                line = line.child(self.alignment_cell(
                    state,
                    AlignmentCell {
                        main: main_i,
                        cross: cross_i,
                        on,
                        horizontal,
                    },
                    enabled,
                    cx,
                ));
            }
            picker = picker.child(line);
        }
        picker
    }

    /// One cell of the alignment picker.
    fn alignment_cell(
        &self,
        state: &LayoutState,
        cell: AlignmentCell,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let grid = state.is_grid();
        let current = match state.main_align {
            Fold::One(align) => Some(align),
            _ => None,
        };
        // An auto gap keeps its mode: the cells pick the cross alignment.
        let keeps = !grid && current.is_some_and(|align| align.is_auto_gap());
        let selector = format!("inspector-layout-align-{}-{}", cell.main, cell.cross);
        let mark = if cell.on {
            div()
                .w(px(if cell.horizontal { 4.0 } else { 12.0 }))
                .h(px(if cell.horizontal { 12.0 } else { 4.0 }))
                .rounded_sm()
                .bg(rgb(theme::tokens_now().accent))
        } else {
            div()
                .w(px(3.0))
                .h(px(3.0))
                .rounded_full()
                .bg(rgb(theme::tokens_now().text_tertiary))
        };
        let cell_div = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .w(px(22.0))
            .h(px(20.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_sm()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child(mark);
        let cell_div = if enabled {
            cell_div.cursor_pointer()
        } else {
            cell_div.cursor_default().opacity(0.55)
        };
        if !enabled {
            // A dimmed cell is not a cell that works: the click handler is
            // what makes it live, so a disabled one does not get one.
            return cell_div;
        }
        cell_div.on_click(cx.listener(move |this, _, _, cx| {
            let main = if keeps {
                current
            } else {
                model::MainAlign::from_index(cell.main as usize)
            };
            let cross = model::CrossAlign::from_index(cell.cross as usize);
            if let (Some(main), Some(cross)) = (main, cross) {
                this.commit_layout(model::LayoutEdit::Alignment { main, cross }, cx);
            }
        }))
    }

    /// The gap between the items, and whether the flow makes it up.
    ///
    /// A grid has two gaps, between its columns and between its rows, so it
    /// gets two fields, each writing its own value. A flow has one gap, plus
    /// the mode that decides whether the free space makes it up.
    fn gap_column(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        if state.is_grid() {
            let words = NumberWords::layout();
            let column_gap =
                self.number_field(Property::Gap, None, state.gap, availability, words, cx);
            let row_gap = self.number_field(
                Property::CrossGap,
                None,
                state.cross_gap,
                availability,
                words,
                cx,
            );
            // Stacked rather than side by side: the column beside the picker
            // is too narrow for two fields with readable values in them.
            return column()
                .flex_1()
                .gap_2()
                .child(
                    column()
                        .gap_1()
                        .child(sublabel("Column gap"))
                        .child(column_gap),
                )
                .child(column().gap_1().child(sublabel("Row gap")).child(row_gap));
        }
        let words = NumberWords {
            automatic: state.auto_gap().then_some(AUTO),
            ..NumberWords::layout()
        };
        let gap = self.number_field(Property::Gap, None, state.gap, availability, words, cx);
        let mode = self.gap_mode(state, availability, cx);
        column().flex_1().gap_2().child(gap).child(mode)
    }

    /// How the gap between the items is made.
    ///
    /// The engine couples the two: an auto gap *is* a main alignment, so
    /// choosing one here is choosing how the items sit along the flow.
    fn gap_mode(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        let label = match state.main_align {
            Fold::One(model::MainAlign::SpaceBetween) => "Space between",
            Fold::One(model::MainAlign::SpaceAround) => "Space around",
            Fold::One(model::MainAlign::SpaceEvenly) => "Space evenly",
            Fold::One(_) => "Fixed gap",
            Fold::Unset => NOT_SET,
            Fold::Mixed => MIXED,
        };
        self.layout_menu(
            LayoutMenu::GapMode,
            "inspector-layout-gap-mode",
            label,
            availability,
            vec![
                ("Fixed", model::LayoutEdit::MainAlign(model::MainAlign::Min)),
                (
                    "Auto (space between)",
                    model::LayoutEdit::MainAlign(model::MainAlign::SpaceBetween),
                ),
                (
                    "Auto (space evenly)",
                    model::LayoutEdit::MainAlign(model::MainAlign::SpaceEvenly),
                ),
                (
                    "Auto (space around)",
                    model::LayoutEdit::MainAlign(model::MainAlign::SpaceAround),
                ),
            ],
            cx,
        )
    }

    /// The padding, and the rest of the spacing.
    fn layout_spacing(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        let words = NumberWords::layout();
        let mut body = column().gap_2();
        body = body.child(field_pair(
            self.number_field(
                Property::PaddingHorizontal,
                None,
                state.padding_horizontal,
                availability,
                words,
                cx,
            ),
            self.number_field(
                Property::PaddingVertical,
                None,
                state.padding_vertical,
                availability,
                words,
                cx,
            ),
        ));
        // A wrapped flow has a gap between its lines as well as between its
        // items.
        if state.wraps() {
            body = body.child(self.cross_gap_row(state, availability, cx));
        }
        // A grid has tracks rather than a flow.
        if state.is_grid() {
            body = body.child(field_pair(
                self.number_field(
                    Property::GridColumns,
                    None,
                    state.grid_columns,
                    availability,
                    words,
                    cx,
                ),
                self.number_field(
                    Property::GridRows,
                    None,
                    state.grid_rows,
                    availability,
                    words,
                    cx,
                ),
            ));
        }
        body
    }

    /// The gap between the wrapped lines, and whether the flow makes it up.
    fn cross_gap_row(
        &self,
        state: &LayoutState,
        availability: Availability,
        cx: &mut Context<Self>,
    ) -> Div {
        let vertical = matches!(state.mode, Fold::One(model::LayoutMode::Vertical));
        let name = if vertical { "Column gap" } else { "Row gap" };
        let spread = state.content_align == Fold::One(model::ContentAlign::SpaceBetween);
        let words = NumberWords {
            automatic: spread.then_some(AUTO),
            ..NumberWords::layout()
        };
        let label = match state.content_align {
            Fold::One(model::ContentAlign::SpaceBetween) => "Space between",
            Fold::One(_) => "Fixed gap",
            Fold::Unset => NOT_SET,
            Fold::Mixed => MIXED,
        };
        let gap = self.number_field(
            Property::CrossGap,
            None,
            state.cross_gap,
            availability,
            words,
            cx,
        );
        let mode = self.layout_menu(
            LayoutMenu::CrossGapMode,
            "inspector-layout-cross-gap-mode",
            label,
            availability,
            vec![
                (
                    "Fixed",
                    model::LayoutEdit::ContentAlign(model::ContentAlign::Auto),
                ),
                (
                    "Auto (space between)",
                    model::LayoutEdit::ContentAlign(model::ContentAlign::SpaceBetween),
                ),
            ],
            cx,
        );
        column()
            .gap_1()
            .child(sublabel(name))
            .child(field_pair(gap, mode))
    }

    /// A menu of choices: the trigger, and the list under it while it is open.
    fn layout_menu(
        &self,
        kind: LayoutMenu,
        selector: &'static str,
        label: &str,
        availability: Availability,
        options: Vec<(&'static str, model::LayoutEdit)>,
        cx: &mut Context<Self>,
    ) -> Div {
        let open = self.layout_menu == Some(kind);
        let enabled = availability.is_editable();
        let trigger = div()
            .id(SharedString::from(selector))
            .debug_selector(|| selector.to_owned())
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px(px(8.0))
            .py(px(8.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .child(
                div()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(if open { "▴" } else { "▾" }),
            );
        let trigger = if enabled {
            trigger
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        } else {
            trigger.cursor_default().opacity(0.55)
        };
        let mut menu = column().gap_1().child(trigger.on_click(cx.listener(
            move |this: &mut Inspector, _, _, cx: &mut Context<Inspector>| {
                if !enabled {
                    return;
                }
                this.layout_menu = if this.layout_menu == Some(kind) {
                    None
                } else {
                    Some(kind)
                };
                cx.notify();
            },
        )));
        if open && enabled {
            let mut list = div()
                .flex()
                .flex_col()
                .gap_1()
                .p(px(6.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::tokens_now().border));
            for (index, (name, edit)) in options.into_iter().enumerate() {
                let item = div()
                    .id(SharedString::from(format!("{selector}-item-{index}")))
                    .debug_selector(move || format!("{selector}-item-{index}"))
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.layout_menu = None;
                        this.commit_layout(edit, cx);
                    }));
                list = list.child(item);
            }
            menu = menu.child(list);
        }
        menu
    }

    fn appearance_fields(&self, selected: &[model::DesignObject], cx: &mut Context<Self>) -> Div {
        let count = selected.len();
        let fill = Paint::read(selected, |object| object.fill);
        let stroke = Paint::read(selected, |object| object.stroke.map(|stroke| stroke.color));
        section_body()
            .child(self.paint_block(StyleProperty::Fill, fill, theme::tokens_now().field, cx))
            .child(self.paint_block(
                StyleProperty::Stroke,
                stroke,
                theme::tokens_now().border,
                cx,
            ))
            // The paint lists and the stroke settings sit with the paint rows
            // they edit: a fill's stack and a stroke's weight are the same
            // section's business as the colour above them.
            .child(self.paints_section(PaintSlot::Fill, self.paints_state.clone(), cx))
            .child(self.paints_section(PaintSlot::Stroke, self.stroke_paints_state.clone(), cx))
            .child(self.stroke_section(cx))
            .child(self.preset_row(
                "Width",
                Property::StrokeWidth,
                selected_value(selected, Property::StrokeWidth),
                count,
                &["1", "2", "4", "8"],
                cx,
            ))
            .child(self.preset_row(
                "Radius",
                Property::BorderRadius,
                selected_value(selected, Property::BorderRadius),
                count,
                &["0", "4", "8", "16"],
                cx,
            ))
            .child(self.preset_row(
                "Opacity",
                Property::Opacity,
                selected_value(selected, Property::Opacity),
                count,
                &["25", "50", "75", "100"],
                cx,
            ))
    }

    fn typography_fields(&self, selected: &[model::DesignObject], cx: &mut Context<Self>) -> Div {
        // Only the text colour. The SIZE row moved into the typography panel, in
        // figcraft's position -- and it moved rather than being copied, because
        // two number widgets for one property is two owners of one value.
        let color = Paint::read(selected, |object| object.text_color);
        section_body().child(self.paint_block(
            StyleProperty::TextColor,
            color,
            theme::tokens_now().text,
            cx,
        ))
    }

    // ── Numbers ─────────────────────────────────────────────────────────────

    /// One labelled number.
    ///
    /// The same control for every numeric property, which is what makes the
    /// differences between properties honest: a field is editable, disabled or
    /// unsupported because the property said so, not because a row forgot to
    /// check. The affordances follow from what the document model can do —
    /// dragging where there is an unrecorded-then-committed operation, typing
    /// everywhere, and nothing at all where neither applies.
    fn number_field(
        &self,
        property: Property,
        object: Option<model::EngineObjectId>,
        value: Fold<f32>,
        availability: Availability,
        words: NumberWords,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let spec = property.spec();
        let focus = Focus { object, property };
        let editable = availability.is_editable();
        let scrubbable = editable && property.is_continuous();

        let editing = self
            .edit
            .as_ref()
            .filter(|edit| edit.focus == focus)
            .map(|edit| SharedString::from(edit.buffer().to_owned()));
        let shown = words.shown(value, spec);
        let text = editing.unwrap_or_else(|| SharedString::from(shown));
        let dragging = self.scrub.is_some() && self.focus == Some(focus);
        let border = if dragging {
            theme::tokens_now().accent
        } else {
            theme::BORDER_SOFT
        };

        let field = field_chrome(
            SharedString::from(property.label()),
            text,
            border,
            !editable,
        );
        let field = if scrubbable {
            field.cursor_ew_resize()
        } else {
            field.cursor_default()
        };

        field
            .id(property.control_id(object))
            // A test looks a field up by the engine's node id and the property,
            // so a test can say which layer's field it is looking at. A no-op in
            // a release build.
            .debug_selector(|| property.control_id(object).to_string())
            // A single click points the arrow keys at the field. Typing is a
            // double click, because a click is also how a drag starts, and a
            // control that opened an editor at the end of every scrub would make
            // scrubbing unusable.
            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                if !editable {
                    return;
                }
                if event.click_count() >= 2 {
                    this.open_edit(focus, cx);
                } else {
                    this.focus = Some(focus);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                    if scrubbable {
                        this.begin_scrub(focus, event.position.x.into(), cx);
                    }
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    let owns = this.scrub.is_some_and(|scrub| {
                        scrub.property() == property
                            && object.is_some_and(|object| scrub.object() == object)
                    });
                    if owns {
                        this.move_scrub(event.position.x.into(), cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.end_scrub(cx);
                }),
            )
    }

    /// One labelled number, with the panel's own availability and words.
    ///
    /// The shape every numeric row outside the layout section takes: the
    /// availability comes from the property itself and the words are the
    /// panel's. The layout section says which of its own numbers it means, so
    /// it uses [`Self::number_field`] directly.
    fn panel_number_field(
        &self,
        property: Property,
        object: Option<model::EngineObjectId>,
        value: Fold<f32>,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let availability = self.availability(property, &value, count);
        self.number_field(
            property,
            object,
            value,
            availability,
            NumberWords::panel(),
            cx,
        )
    }

    /// A number offered as one-click values.
    ///
    /// Presets rather than a scrub for paint: only geometry has an operation
    /// that records when the user lets go, and a drag on a field without one
    /// would be one history entry per pointer movement. Every preset is a value
    /// the style model can definitely express, so every chip is a control whose
    /// edit saves — and one click is one semantic operation, the same as a drag.
    fn preset_row(
        &self,
        label: &'static str,
        property: Property,
        value: Fold<f32>,
        count: usize,
        presets: &'static [&'static str],
        cx: &mut Context<Self>,
    ) -> Div {
        let spec = property.spec();
        let availability = self.availability(property, &value, count);
        let editable = availability.is_editable();
        let text = match value {
            Fold::One(number) => format_number(number, spec),
            Fold::Unset => NO_VALUE.to_owned(),
            Fold::Mixed => MIXED.to_owned(),
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(label),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(text),
            );
        for preset in presets {
            // The chip says what the user reads, so the value it commits is that
            // number put back through the spec. Opacity reads `100` and stores
            // `1.0`; without the round trip the presets would be off by a
            // hundred.
            let stored = spec.stored(preset.parse::<f32>().unwrap_or_default());
            let edit = property.style_edit(stored);
            let enabled = editable && edit.is_some();
            let chip = div()
                .id(SharedString::from(format!(
                    "preset-{}-{}",
                    property.slug(),
                    preset
                )))
                // GPUI's hook for locating an element from a test; a no-op in release builds.
                .debug_selector({
                    let selector = format!("preset-{}-{}", property.slug(), preset);
                    move || selector.clone()
                })
                .px(px(7.0))
                .py(px(5.0))
                .rounded_sm()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(*preset);
            // A dimmed chip is inert: no listener at all, not one that
            // commits anyway.
            let chip = if enabled {
                chip.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(edit) = edit {
                            this.commit_style(edit, cx);
                        }
                    }))
            } else {
                chip.cursor_default().opacity(0.55)
            };
            row = row.child(chip);
        }
        row
    }

    // ── Paint ───────────────────────────────────────────────────────────────

    /// A paint row with its palette, so the two are one block that opens and
    /// closes together.
    fn paint_block(
        &self,
        property: StyleProperty,
        paint: Paint,
        fallback: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut block = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(self.paint_row(property, paint, fallback, cx));
        // The engine's colour picker, under the row that opened it.
        if let Some(picker) = self.color_picker(property, cx) {
            block = block.child(picker);
        }
        block
    }

    /// One paint: whether it is on, and the colour it is on with.
    ///
    /// The two are separate controls because they disagree independently: a
    /// selection can agree on "filled" and disagree on the colour, or agree on
    /// neither. Reading one from the other is how a panel ends up calling a
    /// half-filled selection uniform.
    fn paint_row(
        &self,
        property: StyleProperty,
        paint: Paint,
        fallback: u32,
        cx: &mut Context<Self>,
    ) -> Div {
        let color = model::Color::from_rgb(paint.swatch(fallback));
        let selected = match paint.present {
            Fold::One(true) => Some(0),
            Fold::One(false) => Some(1),
            _ => None,
        };
        let state = if paint.present.is_mixed() {
            Some(MIXED)
        } else {
            None
        };
        // A mixed presence is still editable: switching a paint on or off
        // applies to the whole selection, which is one operation and the reason
        // `selection.md` says setting a value applies to all. So no option is
        // selected and the word `Mixed` says why.
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(property.label()),
            )
            .child(segmented(
                &format!("{}-state", property.slug()),
                &[("On", true), ("Off", true)],
                selected,
                state,
                false,
                move |index: usize, this: &mut Inspector, cx: &mut Context<Inspector>| {
                    let color = if index == 0 { Some(color) } else { None };
                    this.commit_paint(property, color, cx);
                },
                cx,
            ))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "{}-color-trigger",
                        property.slug()
                    )))
                    // A test looks the trigger up by name, the way it looks the
                    // picker's fields up. A no-op in a release build.
                    .debug_selector(|| format!("{}-color-trigger", property.slug()))
                    .flex()
                    .items_center()
                    .gap_1()
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded_sm()
                    .bg(rgb(theme::tokens_now().bg))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // The engine's colour picker, not the old static
                        // palette: it edits the colour the engine draws, and
                        // its drag is one undo step.
                        let target = match property {
                            StyleProperty::Fill => panel_colorpicker::ColorTarget::Fill,
                            StyleProperty::Stroke => panel_colorpicker::ColorTarget::Stroke,
                            StyleProperty::TextColor => panel_colorpicker::ColorTarget::TextColor,
                        };
                        this.palette = None;
                        this.color_state.borrow_mut().toggle(target);
                        cx.notify();
                    }))
                    .child(div().size(px(12.0)).rounded_sm().bg(rgb(color.to_rgb())))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child(paint.label()),
                    ),
            )
    }

    /// The engine's colour picker for one paint, if it is open.
    fn color_picker(&self, property: StyleProperty, cx: &mut Context<Self>) -> Option<AnyElement> {
        let engine = self.engine.clone()?;
        let target = match property {
            StyleProperty::Fill => panel_colorpicker::ColorTarget::Fill,
            StyleProperty::Stroke => panel_colorpicker::ColorTarget::Stroke,
            StyleProperty::TextColor => panel_colorpicker::ColorTarget::TextColor,
        };
        // The picker reads the document, not the canvas: the shared document and the
        // selection are all it needs, and any surface holding those can host it.
        let (doc, selection, page) = {
            let canvas = engine.read(cx);
            let doc = canvas.doc_arc()?;
            canvas.with_session(|session| (doc, session.selection(), session.page().ok()))
        };
        panel_colorpicker::picker(&doc, &selection, page, target, self.color_state.clone(), cx)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Shared chrome
// ═══════════════════════════════════════════════════════════════════════════

/// A plain vertical stack. The base every section and section body is built on.
fn column() -> Div {
    div().flex().flex_col()
}

/// The body of a section: one column, one gap, one padding.
///
/// One function so a section body cannot pick its own spacing. It had three —
/// `12`, `13`, and a nested `12` inside a `16` — which is the kind of drift that
/// makes a panel look assembled rather than drawn.
fn section_body() -> Div {
    div().flex().flex_col().gap_2().px(px(14.0)).py(px(12.0))
}

/// Two fields side by side.
fn field_pair(left: impl IntoElement, right: impl IntoElement) -> Div {
    div().flex().gap_2().child(left).child(right)
}

/// A setting's row: its name on the left, its control on the right.
fn setting_row(name: &'static str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(name),
        )
        .child(control)
}

/// The command a layout settings menu row runs.
fn layout_menu_command(edit: model::LayoutEdit, ids: &[model::EngineObjectId]) -> MenuCommand {
    let (command, params) = model::layout_command(&edit, ids);
    MenuCommand::new(command, params)
}

/// The shape every labelled field shares: a label on the left, a value on the
/// right, one border, one padding, one type size.
///
/// One function so a preset row and a scrubbable field cannot drift apart into
/// two looks for the same thing. `dimmed` is how a field that cannot be used
/// says so — the value stays readable, which matters, because a mixed selection
/// still has a value worth reading.
fn field_chrome(label: SharedString, value: SharedString, border: u32, dimmed: bool) -> Div {
    let field = div()
        .flex()
        .flex_1()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(8.0))
        .py(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(border))
        .text_xs()
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label),
        )
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(value),
        );
    if dimmed {
        field.opacity(0.55)
    } else {
        field
    }
}

/// A run of text above the controls it labels.
///
/// The engine's own panel labels a group of rows this way, and the reason
/// holds: a row gap with nothing to say which gap it is would be a control
/// that cannot mean anything.
fn sublabel(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// The reason a row of controls cannot be used.
///
/// Said rather than hidden: a dimmed control with no explanation is a control
/// the user has to guess about, and the reason is usually the one thing that
/// tells them what to do next.
fn disabled_note(reason: &'static str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(reason.to_owned())
}

/// A section with nothing in it yet.
///
/// The same note shape everywhere a section has no controls, so "nothing here
/// yet" is one visual thing rather than a sentence written four ways.
fn empty_note(message: &'static str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .px(px(14.0))
        .py(px(12.0))
        .child(message)
}

/// A run of text above the controls that change it.
///
/// Figma stacks a text field above its own typography rows, and the reason
/// holds: a font size with nothing to set is a control that cannot mean anything.
fn text_block(content: &str) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .px(px(14.0))
        .py(px(13.0))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Text content"),
        )
        .child(
            div()
                .text_sm()
                .text_color(rgb(theme::tokens_now().text))
                .child(content.to_owned()),
        )
}

/// The header a multi-selection gets instead of a layer name.
fn multi_header(count: usize) -> Div {
    section_body()
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(format!("{count} objects selected")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Style changes apply to the entire selection."),
        )
}

/// A row of mutually exclusive choices.
///
/// `selected` is an `Option` rather than an index because "none of these" is a
/// state a choice can be in: a selection where some objects are filled and some
/// are not is not `On` and is not `Off`, and a control that silently selected
/// neither would look broken rather than mixed. `state` is the word that says so.
///
/// `grow` is the one difference between the two shapes it draws — a tab strip
/// that fills the panel, and a compact pair that does not — and it is a
/// parameter rather than a second control because the gesture, the states and the
/// pressed look are the same in both.
fn segmented(
    prefix: &str,
    labels: &[(&'static str, bool)],
    selected: Option<usize>,
    state: Option<&'static str>,
    grow: bool,
    action: impl Fn(usize, &mut Inspector, &mut Context<Inspector>) + Copy + 'static,
    cx: &mut Context<Inspector>,
) -> Div {
    let mut row = div().flex().items_center().gap_1();
    if let Some(state) = state {
        row = row.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(state),
        );
    }
    for (index, (label, offered)) in labels.iter().enumerate() {
        let pressed = selected == Some(index);
        let enabled = *offered;
        // `action` is `Copy` and captures nothing, so every option below can
        // move its own copy into its own listener without sharing one.
        let option = div()
            .id(SharedString::from(format!("{prefix}-{index}")))
            // A test looks an option up by the control's name and the option's
            // index, so a test can say which choice it is clicking. A no-op in
            // a release build.
            .debug_selector(|| format!("{prefix}-{index}"))
            .flex()
            .items_center()
            .justify_center()
            .py(px(7.0))
            .px(px(8.0))
            .rounded_sm()
            .bg(rgb(if pressed {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().bg
            }))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(if pressed {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().text_secondary
            }))
            .child(*label);
        let option = if grow { option.flex_1() } else { option };
        let option = if enabled {
            option
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        } else {
            option.cursor_default().opacity(0.55)
        };
        row = row.child(option.on_click(cx.listener(
            move |this: &mut Inspector, _: &gpui::ClickEvent, _, cx: &mut Context<Inspector>| {
                if enabled {
                    action(index, this, cx);
                }
            },
        )));
    }
    row
}

// ═══════════════════════════════════════════════════════════════════════════
// The other two tabs
// ═══════════════════════════════════════════════════════════════════════════

fn ai_body() -> AnyElement {
    column()
        .gap_3()
        .p(px(15.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().text_color(rgb(theme::tokens_now().accent)).child("✦"))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme::tokens_now().text))
                        .child("Design with context"),
                ),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Spool can work with the selected Hero section and the styles around it."),
        )
        .child(crate::shell::agent_suggestion("↗", "Make this responsive"))
        .child(crate::shell::agent_suggestion(
            "✳",
            "Suggest spacing improvements",
        ))
        .into_any_element()
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

/// The Inspector's text fields, in a real window.
///
/// A field is a keyboard thing, and a keyboard thing is only visible in a
/// window: whether a keystroke reaches the field depends on which node holds
/// the focus and on whether a key binding claimed the key before any
/// `on_key_down` ran. A unit test holds the `Window` that would do that work
/// and never lets it, so it cannot see the defect.
pub(crate) mod draft;
pub(crate) mod fold;

#[cfg(test)]
mod field_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The engine's identity for the layer the tests use.
    fn layer() -> model::EngineObjectId {
        model::EngineObjectId(1)
    }

    fn geometry(x: f32, y: f32, width: f32, height: f32) -> model::Geometry {
        model::Geometry {
            position: point(x, y),
            size: size(width, height),
        }
    }

    fn scrub_of(property: Property, before: model::Geometry) -> Scrub {
        Scrub::begin(property, layer(), before, 100.0)
    }

    fn object(
        fill: Option<u32>,
        stroke: Option<(u32, f32)>,
        text_color: Option<u32>,
        font_size: Option<f32>,
    ) -> model::DesignObject {
        model::DesignObject {
            id: layer(),
            name: "Shape".to_string(),
            kind: "Rectangle".to_string(),
            position: point(0.0, 0.0),
            size: size(20.0, 20.0),
            text_content: None,
            text_color: text_color.map(model::Color::from_rgb),
            font_size,
            fill: fill.map(model::Color::from_rgb),
            stroke: stroke.map(|(color, width)| model::Stroke {
                color: model::Color::from_rgb(color),
                width,
            }),
            border_radius: Some(0.0),
            opacity: 1.0,
            auto_layout: None,
            frame_like: false,
            sizing_h: figcraft_doc::Sizing::Fixed,
            sizing_v: figcraft_doc::Sizing::Fixed,
            constrain_proportions: false,
            min_w: None,
            max_w: None,
            min_h: None,
            max_h: None,
            column_span: 1.0,
            row_span: 1.0,
            grid_align_h: None,
            grid_align_v: None,
            column_tracks: Vec::new(),
            row_tracks: Vec::new(),
            grid_column: None,
            grid_row: None,
        }
    }

    // ── Sections ────────────────────────────────────────────────────────────

    #[test]
    fn every_section_has_its_own_slot_in_range() {
        // A slot is read and written by a closure baked at render time, so an
        // out-of-range or shared slot is a bug that only shows up as the wrong
        // section collapsing. Asserting the slots means adding a section is a
        // compile-and-test question rather than a launch-and-complain one.
        let slots = [
            SectionSlot::POSITION,
            SectionSlot::LAYOUT,
            SectionSlot::APPEARANCE,
            SectionSlot::TYPOGRAPHY,
            SectionSlot::EFFECTS,
            SectionSlot::EXPORT,
            SectionSlot::STYLES,
            SectionSlot::VARIABLES,
            SectionSlot::ASSETS,
            SectionSlot::A11Y,
            SectionSlot::SCALE,
            SectionSlot::ARRANGE,
            SectionSlot::SELECTION_COLORS,
            SectionSlot::VERSIONS,
        ];
        assert_eq!(slots.len(), SECTION_COUNT, "every slot is accounted for");
        for (index, slot) in slots.iter().enumerate() {
            assert!(
                slot.index() < SECTION_COUNT,
                "section {index} is out of range"
            );
            assert!(
                !slots[..index].contains(slot),
                "section {index} shares a slot, so collapsing one collapses another"
            );
        }
    }

    #[test]
    fn collapsing_one_section_leaves_its_neighbours_alone() {
        let mut sections = Sections::new();
        sections.toggle(SectionSlot::LAYOUT);
        assert!(sections.is_collapsed(SectionSlot::LAYOUT));
        for slot in [
            SectionSlot::POSITION,
            SectionSlot::APPEARANCE,
            SectionSlot::TYPOGRAPHY,
            SectionSlot::EFFECTS,
            SectionSlot::EXPORT,
        ] {
            if slot != SectionSlot::LAYOUT {
                assert!(
                    !sections.is_collapsed(slot),
                    "toggling one section changed another"
                );
            }
        }
        sections.toggle(SectionSlot::LAYOUT);
        assert!(!sections.is_collapsed(SectionSlot::LAYOUT));
    }

    // ── The three states ────────────────────────────────────────────────────

    #[test]
    fn a_uniform_selection_has_a_value_and_an_unapplied_one_does_not() {
        assert_eq!(Fold::from_iter([Some(4.0), Some(4.0)]), Fold::One(4.0));
        assert_eq!(
            Fold::<f32>::from_iter([None, None]),
            Fold::Unset,
            "agreement that nothing is set is still agreement"
        );
    }

    #[test]
    fn a_disagreement_is_mixed_and_stays_mixed() {
        assert_eq!(Fold::from_iter([Some(1.0), Some(2.0)]), Fold::Mixed);
        assert_eq!(
            Fold::from_iter([Some(1.0), None]),
            Fold::Mixed,
            "one object having a value the other lacks is a disagreement"
        );
        // A later agreement cannot make a selection uniform again: the two
        // objects already differ, so the selection is mixed whatever the rest
        // say. Folding left to right gets this right without buffering.
        assert_eq!(
            Fold::from_iter([Some(1.0), Some(2.0), Some(1.0)]),
            Fold::Mixed
        );
        assert_eq!(Fold::from_iter([Some(1.0), None, Some(1.0)]), Fold::Mixed);
    }

    #[test]
    fn an_empty_selection_has_no_value_and_does_not_claim_one() {
        let empty: Vec<Option<f32>> = Vec::new();
        assert_eq!(Fold::from_iter(empty), Fold::Unset);
    }

    #[test]
    fn a_number_never_reads_as_zero_just_because_nothing_set_it() {
        // `Unset` and `Mixed` are different claims, and both are claims the
        // panel has to be able to make out loud.
        assert!(Fold::<f32>::Mixed.is_mixed() && !Fold::<f32>::Mixed.is_unset());
        assert!(Fold::<f32>::Unset.is_unset() && !Fold::<f32>::Unset.is_mixed());
        assert_eq!(
            format_number(0.0, Property::StrokeWidth.spec()),
            "0",
            "a width of zero is a width, and has to be readable as one"
        );
        assert_ne!(
            format_number(0.0, Property::StrokeWidth.spec()),
            NO_VALUE,
            "the same digits are the mark for a width that does not exist"
        );
    }

    // ── Availability ────────────────────────────────────────────────────────

    #[test]
    fn only_supported_is_editable_and_every_other_state_explains_itself() {
        assert!(Availability::Supported.is_editable());
        assert_eq!(Availability::Supported.reason(), None);

        // An unusable control that cannot say why is just a dead rectangle, and
        // a dead rectangle is worse than an absent one because it looks like a
        // promise somebody intends to keep.
        for reason in [
            NO_STROKE,
            MIXED_GEOMETRY,
            NO_FRAME,
            NO_AUTO_LAYOUT,
            MIXED_AUTO_LAYOUT,
        ] {
            assert!(!Availability::Disabled(reason).is_editable());
            assert_eq!(Availability::Disabled(reason).reason(), Some(reason));
        }
    }

    // ── Numbers ─────────────────────────────────────────────────────────────

    #[test]
    fn one_rounding_rule_writes_every_number_in_the_panel() {
        let pixels = NumberSpec::length(None);
        assert_eq!(format_number(0.0, pixels), "0");
        assert_eq!(format_number(100.0, pixels), "100");
        assert_eq!(format_number(-12.5, pixels), "-12.5");
        assert_eq!(
            format_number(12.0, pixels),
            "12",
            "a whole number is not a different number from the same one with a decimal"
        );
        let percent = NumberSpec::percent();
        assert_eq!(format_number(1.0, percent), "100%");
        assert_eq!(format_number(0.5, percent), "50%");
    }

    #[test]
    fn a_number_is_clamped_to_its_own_range_in_display_units() {
        let opacity = Property::Opacity.spec();
        assert_eq!(opacity.display(0.5), 50.0);
        assert_eq!(opacity.stored(50.0), 0.5);
        assert_eq!(
            format_number(2.0, opacity),
            "100%",
            "a value above the maximum reads as the maximum"
        );
        let width = Property::Width.spec();
        assert_eq!(
            format_number(0.0, width),
            "1",
            "a box cannot offer a size it will not accept"
        );
        let radius = Property::BorderRadius.spec();
        assert_eq!(format_number(-4.0, radius), "0");
    }

    #[test]
    fn a_scrub_lands_on_a_step_rather_than_between_two_values_that_read_the_same() {
        let pixels = NumberSpec::length(None);
        let scrub = scrub_of(Property::X, geometry(10.0, 0.0, 20.0, 20.0));
        assert_eq!(scrub.value_at(100.0, pixels), 10.0, "no movement");
        assert_eq!(scrub.value_at(104.0, pixels), 14.0);
        assert_eq!(
            scrub.value_at(104.4, pixels),
            14.0,
            "a drag settles on a whole pixel, not on wherever the pointer stopped"
        );
        assert_eq!(scrub.value_at(96.0, pixels), 6.0);
    }

    #[test]
    fn a_scrub_is_a_function_of_where_it_started_and_not_of_how_many_moves_it_saw() {
        let pixels = NumberSpec::length(None);
        let scrub = scrub_of(Property::X, geometry(10.0, 0.0, 20.0, 20.0));
        let straight = scrub.value_at(110.0, pixels);
        // The same pointer position reached after a detour must read the same.
        let _detour = [
            scrub.value_at(103.0, pixels),
            scrub.value_at(120.0, pixels),
            scrub.value_at(101.0, pixels),
        ];
        assert_eq!(scrub.value_at(110.0, pixels), straight);
    }

    #[test]
    fn a_scrub_describes_the_whole_geometry_and_leaves_the_other_axis_alone() {
        let scrub = scrub_of(Property::X, geometry(10.0, 30.0, 20.0, 40.0));
        let moved = scrub.geometry_at(120.0);
        assert_eq!(moved, geometry(30.0, 30.0, 20.0, 40.0));
        let scrub = scrub_of(Property::Height, geometry(10.0, 30.0, 20.0, 40.0));
        assert_eq!(scrub.geometry_at(100.0), geometry(10.0, 30.0, 20.0, 40.0));
    }

    #[test]
    fn a_size_never_goes_below_the_size_that_can_still_be_hit() {
        let before = geometry(0.0, 0.0, 20.0, 20.0);
        assert_eq!(
            Property::Width.write(before, -5.0).size.width,
            1.0,
            "a zero-sized box cannot be clicked again, so shrinking one to nothing makes it unrecoverable"
        );
        assert_eq!(
            Property::Height.write(before, 0.0).size.height,
            1.0,
            "the floor holds however the value arrived"
        );
        assert_eq!(
            Property::X.write(before, -5.0).position.x,
            -5.0,
            "a position has no floor: a box may sit off the left edge"
        );
    }

    #[test]
    fn a_property_reads_and_writes_the_same_value_back() {
        let before = geometry(10.0, 20.0, 30.0, 40.0);
        for property in [Property::X, Property::Y, Property::Width, Property::Height] {
            let spec = property.spec();
            let next = property.write(before, spec.stored(99.0));
            assert_eq!(
                property.read_geometry(next),
                99.0,
                "{property:?} lost the value it was given"
            );
        }
    }

    #[test]
    fn a_geometry_property_has_no_style_edit_and_a_paint_one_has_no_geometry() {
        for geometry in [Property::X, Property::Y, Property::Width, Property::Height] {
            assert_eq!(
                geometry.style_edit(1.0),
                None,
                "{geometry:?} is a property of the box, not of its paint"
            );
        }
        assert_eq!(
            Property::BorderRadius.style_edit(4.0),
            Some(model::StyleEdit::BorderRadius(4.0))
        );
        assert_eq!(
            Property::Opacity.style_edit(0.5),
            Some(model::StyleEdit::Opacity(0.5))
        );
        assert_eq!(
            Property::FontSize.style_edit(16.0),
            Some(model::StyleEdit::FontSize(16.0))
        );
        assert!(Property::X.is_geometry() && !Property::Opacity.is_geometry());
        assert!(
            Property::X.is_continuous(),
            "only geometry has an operation that records when the user lets go"
        );
        assert!(!Property::Opacity.is_continuous());
    }

    #[test]
    fn a_geometry_property_names_the_engine_key_it_is_written_with() {
        assert_eq!(
            Property::X.box_property(),
            Some(model::BoxProperty::X),
            "X is a property of the box"
        );
        assert_eq!(
            Property::Width.box_property(),
            Some(model::BoxProperty::Width)
        );
        assert_eq!(
            Property::Opacity.box_property(),
            None,
            "opacity is not a property of the box"
        );
        assert_eq!(model::BoxProperty::X.key(), "x");
        assert_eq!(model::BoxProperty::Height.key(), "height");
    }

    #[test]
    fn control_ids_are_stable_and_do_not_collide() {
        let x = Property::X.control_id(Some(layer()));
        let y = Property::Y.control_id(Some(layer()));
        let other_object = Property::X.control_id(Some(model::EngineObjectId(2)));
        let selection = Property::X.control_id(None);

        assert_ne!(x, y, "two properties cannot share one control");
        assert_ne!(
            x, other_object,
            "one property on two objects cannot share one control"
        );
        assert_ne!(
            x, selection,
            "a per-object field is not the selection's field"
        );
        assert_eq!(
            x,
            Property::X.control_id(Some(layer())),
            "an id derived from the name is the same next frame, which is what keeps element state attached to its own field"
        );
    }

    // ── Typing ──────────────────────────────────────────────────────────────

    fn focus() -> Focus {
        Focus {
            object: Some(layer()),
            property: Property::X,
        }
    }

    #[test]
    fn typing_replaces_the_value_that_was_there() {
        // The convention, and the whole difference between "type a number" and
        // "append to the old one": the text arrives selected.
        let mut edit = NumberEdit::editing(focus(), "120".to_owned());
        assert_eq!(edit.apply_key("5"), EditEffect::Continue);
        assert_eq!(edit.buffer(), "5");
        for key in ["0", ".", "5"] {
            edit.apply_key(key);
        }
        assert_eq!(edit.buffer(), "50.5", "only the first key replaced");
    }

    #[test]
    fn enter_commits_the_typed_text() {
        let mut edit = NumberEdit::editing(focus(), "12".to_owned());
        // The first keystroke replaces the value that was there, so this commits
        // a number the user typed rather than one they did not choose.
        edit.apply_key("6");
        edit.apply_key("4");
        assert_eq!(edit.apply_key("enter"), EditEffect::Commit("64".to_owned()));
        assert!(edit.buffer().is_empty(), "and the buffer is gone");
    }

    #[test]
    fn escape_abandons_a_field_without_committing_anything() {
        let mut edit = NumberEdit::editing(focus(), "12".to_owned());
        edit.apply_key("9");
        assert_eq!(edit.buffer(), "9");
        assert_eq!(edit.apply_key("escape"), EditEffect::Abandon);
        assert!(edit.buffer().is_empty());
    }

    #[test]
    fn backspace_clears_selected_text_and_edits_one_character_otherwise() {
        let mut edit = NumberEdit::editing(focus(), "120".to_owned());
        assert_eq!(edit.apply_key("backspace"), EditEffect::Continue);
        assert_eq!(
            edit.buffer(),
            "",
            "with the value selected, Backspace deletes the selection — the same rule typing follows"
        );
        edit.apply_key("7");
        assert_eq!(edit.buffer(), "7");
        edit.apply_key("backspace");
        assert_eq!(
            edit.buffer(),
            "",
            "and once there is no selection it edits one character"
        );
    }

    #[test]
    fn a_modifier_combination_is_swallowed_rather_than_typed_into_the_field() {
        let mut edit = NumberEdit::editing(focus(), String::new());
        for key in ["cmd-d", "cmd-shift-z", "left", "tab"] {
            assert_eq!(edit.apply_key(key), EditEffect::Continue);
        }
        assert_eq!(edit.buffer(), "", "no shortcut leaked into the value");
    }

    #[test]
    fn nudging_a_typed_value_moves_it_and_leaves_the_field_open() {
        let mut edit = NumberEdit::editing(focus(), "10".to_owned());
        assert!(edit.nudge(1.0));
        assert_eq!(edit.buffer(), "11");
        assert!(edit.nudge(-10.0));
        assert_eq!(edit.buffer(), "1");
    }

    #[test]
    fn nudging_refuses_to_invent_a_value_from_text_that_is_not_one_yet() {
        // An arrow pressed in the middle of typing `-` or `1e` must not silently
        // drop the digits the user entered.
        for buffer in ["-", "1e", ""] {
            let mut edit = NumberEdit::editing(focus(), buffer.to_owned());
            assert!(
                !edit.nudge(1.0),
                "nudging {buffer:?} invented a value out of nothing"
            );
            assert_eq!(edit.buffer(), buffer, "and it left the text alone");
        }
    }

    #[test]
    fn a_nudge_stays_inside_the_property_s_range() {
        let mut edit = NumberEdit::editing(
            Focus {
                object: None,
                property: Property::Opacity,
            },
            "100".to_owned(),
        );
        assert!(edit.nudge(10.0));
        assert_eq!(
            edit.buffer(),
            "100",
            "a proportion cannot be nudged past its maximum"
        );
        assert_eq!(
            edit.buffer().parse::<f32>(),
            Ok(100.0),
            "and the buffer stays a bare number, because that is what it has to parse as"
        );
        assert_eq!(
            format_number(1.0, Property::Opacity.spec()),
            "100%",
            "the unit belongs to the field, not to the text being typed into it"
        );
    }

    // ── Paint ───────────────────────────────────────────────────────────────

    fn fill_of(object: &model::DesignObject) -> Option<model::Color> {
        object.fill
    }

    #[test]
    fn a_paint_reports_whether_and_which_independently() {
        // Uniform: both agree.
        let uniform = vec![
            object(Some(theme::PAPER), None, None, None),
            object(Some(theme::PAPER), None, None, None),
        ];
        let paint = Paint::read(&uniform, fill_of);
        assert_eq!(paint.present, Fold::One(true));
        assert_eq!(paint.color, Fold::One(model::Color::from_rgb(theme::PAPER)));
        assert_eq!(
            paint.label(),
            color_hex(model::Color::from_rgb(theme::PAPER))
        );

        // Absent everywhere: agreement that it is off.
        let absent = vec![
            object(None, None, None, None),
            object(None, None, None, None),
        ];
        let paint = Paint::read(&absent, fill_of);
        assert_eq!(paint.present, Fold::One(false));
        assert_eq!(paint.color, Fold::Unset);
        assert_eq!(paint.label(), UNSET);
    }

    #[test]
    fn a_half_filled_selection_is_mixed_in_both_readings_but_still_has_a_colour_to_offer() {
        let selected = [
            object(Some(theme::PAPER), None, None, None),
            object(None, None, None, None),
        ];
        let paint = Paint::read(&selected, fill_of);
        assert_eq!(paint.present, Fold::Mixed);
        assert_eq!(paint.color, Fold::Mixed);
        assert_eq!(paint.label(), MIXED);
        assert_eq!(
            paint.representative,
            Some(model::Color::from_rgb(theme::PAPER)),
            "switching the paint on needs a colour, and this is the only one the selection has"
        );
    }

    #[test]
    fn a_selection_that_agrees_on_being_filled_can_still_disagree_about_the_colour() {
        // Reading the colour's state off whether the paint is on would call this
        // uniform, which is exactly the mistake the three states exist to stop.
        let selected = [
            object(Some(theme::PAPER), None, None, None),
            object(Some(theme::INK), None, None, None),
        ];
        let paint = Paint::read(&selected, fill_of);
        assert_eq!(paint.present, Fold::One(true));
        assert_eq!(paint.color, Fold::Mixed);
        assert_eq!(
            paint.representative,
            Some(model::Color::from_rgb(theme::PAPER)),
            "and the toggle offers one of them to fill with"
        );
    }

    #[test]
    fn stroke_width_and_width_are_read_from_the_stroke_not_guessed() {
        let selected = [
            object(Some(theme::PAPER), Some((theme::INK, 1.0)), None, None),
            object(None, Some((theme::INK, 4.0)), None, None),
        ];
        assert_eq!(
            selected_value(&selected, Property::StrokeWidth),
            Fold::Mixed,
            "two widths are a disagreement"
        );
        assert_eq!(
            selected_value(&[object(None, None, None, None)], Property::StrokeWidth),
            Fold::Unset,
            "a width with no stroke is not a width of zero"
        );
        let uniform = [
            object(Some(theme::PAPER), Some((theme::INK, 2.0)), None, None),
            object(Some(theme::PAPER), Some((theme::INK, 2.0)), None, None),
        ];
        assert_eq!(
            selected_value(&uniform, Property::StrokeWidth),
            Fold::One(2.0)
        );
        assert_eq!(
            selected_value(&uniform, Property::BorderRadius),
            Fold::One(0.0),
            "a property with a value on every object is never unset"
        );
    }

    #[test]
    fn an_unauthored_font_size_stays_distinguishable_from_a_zero_one() {
        let selected = [
            object(None, None, None, None),
            object(None, None, None, Some(16.0)),
        ];
        assert_eq!(selected_value(&selected, Property::FontSize), Fold::Mixed);
        assert_eq!(
            selected_value(&[object(None, None, None, None)], Property::FontSize),
            Fold::Unset
        );
    }

    // ── Auto layout ─────────────────────────────────────────────────────────

    /// An auto layout, as the model reads one.
    fn layout(gap: f32) -> model::AutoLayout {
        model::AutoLayout {
            mode: model::LayoutMode::Horizontal,
            wrap: false,
            gap,
            cross_gap: 10.0,
            padding: [10.0; 4],
            main_align: model::MainAlign::Min,
            cross_align: model::CrossAlign::Min,
            content_align: model::ContentAlign::Auto,
            grid_columns: 2,
            grid_rows: 2,
            strokes_included: false,
            reverse_z: false,
        }
    }

    /// A frame, with or without an auto layout.
    fn frame_with(layout: Option<model::AutoLayout>) -> model::DesignObject {
        let mut object = object(None, None, None, None);
        object.auto_layout = layout;
        object.frame_like = true;
        object
    }

    #[test]
    fn a_mixed_selection_shows_mixed_rather_than_one_of_the_values() {
        let selected = [
            frame_with(Some(layout(10.0))),
            frame_with(Some(layout(20.0))),
        ];
        let state = LayoutState::read(&selected);
        assert_eq!(state.gap, Fold::Mixed, "two gaps are a disagreement");
        assert_eq!(
            NumberWords::layout().shown(state.gap, Property::Gap.spec()),
            MIXED,
            "and the field says so rather than showing one of the values"
        );
        // The direction the two frames agree about is still shown: a
        // disagreement about the gap is not a disagreement about everything.
        assert_eq!(state.mode, Fold::One(model::LayoutMode::Horizontal));
        assert!(!state.mode.is_mixed());
    }

    #[test]
    fn a_selection_without_an_auto_layout_has_no_gap_to_show() {
        let state = LayoutState::read(&[frame_with(None)]);
        assert_eq!(state.present, Fold::One(false));
        assert_eq!(
            state.gap,
            Fold::Unset,
            "a frame without an auto layout has no gap at all, which is not a gap of zero"
        );
        assert_eq!(
            NumberWords::layout().shown(state.gap, Property::Gap.spec()),
            NOT_SET,
            "and the field says so in the engine's words"
        );
    }

    #[test]
    fn a_gap_the_flow_makes_up_says_auto_rather_than_a_number_nobody_chose() {
        let mut layout = layout(10.0);
        layout.main_align = model::MainAlign::SpaceBetween;
        let state = LayoutState::read(&[frame_with(Some(layout))]);
        assert!(state.auto_gap());
        let words = NumberWords {
            automatic: Some(AUTO),
            ..NumberWords::layout()
        };
        assert_eq!(
            words.shown(state.gap, Property::Gap.spec()),
            AUTO,
            "the free space makes this gap up, so the number in the document is not in use"
        );
    }

    #[test]
    fn a_padding_whose_sides_disagree_is_mixed_rather_than_unset() {
        let mut layout = layout(10.0);
        // Left 10, right 8: the padding is there, and there is no one number
        // for it.
        layout.padding = [4.0, 8.0, 4.0, 10.0];
        let state = LayoutState::read(&[frame_with(Some(layout))]);
        assert_eq!(state.padding_horizontal, Fold::Mixed);
        assert_eq!(
            state.padding_vertical,
            Fold::One(4.0),
            "the sides that do agree are a value"
        );
    }

    #[test]
    fn the_layout_rows_are_only_editable_when_every_layer_has_a_layout() {
        let with = LayoutState::read(&[frame_with(Some(layout(10.0)))]);
        assert_eq!(
            layout_availability(&with, true),
            Availability::Supported,
            "a frame with an auto layout can have its gap changed"
        );

        let without = LayoutState::read(&[frame_with(None)]);
        assert_eq!(
            layout_availability(&without, true),
            Availability::Disabled(NO_AUTO_LAYOUT),
            "a frame without one cannot: there is no layout to put a gap in"
        );

        let mixed = LayoutState::read(&[frame_with(Some(layout(10.0))), frame_with(None)]);
        assert_eq!(
            layout_availability(&mixed, true),
            Availability::Disabled(MIXED_AUTO_LAYOUT),
            "and a selection that disagrees about it cannot either"
        );

        assert_eq!(
            layout_availability(&with, false),
            Availability::Disabled(NO_FRAME),
            "the engine's own rule: an auto layout needs a frame"
        );
    }

    #[test]
    fn an_auto_layout_is_a_number_of_the_engines_own_words() {
        // The engine's spelling is the contract: `node.set` accepts these and
        // nothing else.
        assert_eq!(model::LayoutMode::Vertical.prop_value(), "vertical");
        assert_eq!(model::LayoutMode::Horizontal.prop_value(), "horizontal");
        assert_eq!(model::LayoutMode::Grid.prop_value(), "grid");
        assert_eq!(model::MainAlign::Min.prop_value(), "min");
        assert_eq!(model::MainAlign::SpaceBetween.prop_value(), "spaceBetween");
        assert_eq!(model::MainAlign::SpaceAround.prop_value(), "spaceAround");
        assert_eq!(model::MainAlign::SpaceEvenly.prop_value(), "spaceEvenly");
        assert_eq!(model::CrossAlign::Baseline.prop_value(), "baseline");
        assert_eq!(model::ContentAlign::Auto.prop_value(), "auto");
        assert_eq!(
            model::ContentAlign::SpaceBetween.prop_value(),
            "spaceBetween"
        );
        assert!(
            model::MainAlign::SpaceBetween.is_auto_gap(),
            "the auto gaps are the ones the free space makes up"
        );
        assert!(!model::MainAlign::Center.is_auto_gap());
    }

    // ── The layer name ──────────────────────────────────────────────────────

    #[test]
    fn a_rename_opens_with_the_old_name_selected_so_the_first_key_replaces_it() {
        let mut session = RenameSession::replacing(layer(), "Headline".into());
        assert_eq!(session.apply_key("H"), RenameEffect::Continue);
        assert_eq!(session.buffer, "H", "the old name is replaced, not kept");
        for key in ["e", "a", "d"] {
            assert_eq!(session.apply_key(key), RenameEffect::Continue);
        }
        assert_eq!(session.buffer, "Head");
        assert_eq!(
            session.apply_key("enter"),
            RenameEffect::Commit("Head".into())
        );
    }

    #[test]
    fn typing_after_the_first_character_appends() {
        let mut session = RenameSession::replacing(layer(), "Headline".into());
        session.apply_key("H");
        session.apply_key("i");
        assert_eq!(session.buffer, "Hi", "only the first key replaced");
    }

    #[test]
    fn escape_abandons_a_rename_without_committing_anything() {
        let mut session = RenameSession::replacing(layer(), "Headline".into());
        session.apply_key("X");
        assert_eq!(session.buffer, "X");
        assert_eq!(
            session.apply_key("escape"),
            RenameEffect::Abandon,
            "nothing reaches the document, so the name is untouched"
        );
        assert!(session.buffer.is_empty(), "and the buffer is gone");
    }

    #[test]
    fn enter_commits_even_an_empty_name_because_trimming_is_the_callers_job() {
        let mut session = RenameSession::replacing(layer(), "Headline".into());
        session.apply_key("backspace");
        assert_eq!(
            session.apply_key("enter"),
            RenameEffect::Commit(String::new()),
            "the caller decides an empty name is not a rename"
        );
    }

    #[test]
    fn a_modifier_combination_is_swallowed_rather_than_typed_into_the_name() {
        // Typing `f` must not also switch to the frame tool, and `cmd-d` must not
        // land in a layer name as the letters "cmd-d".
        let mut session = RenameSession::replacing(layer(), String::new());
        for key in ["cmd-d", "cmd-shift-z", "left", "tab"] {
            assert_eq!(session.apply_key(key), RenameEffect::Continue);
        }
        assert_eq!(session.buffer, "", "no shortcut leaked into the name");
    }

    #[test]
    fn a_name_opened_by_clicking_starts_empty_but_still_replaces_first() {
        let mut session = RenameSession::opening(layer());
        assert_eq!(session.buffer, "");
        session.apply_key("B");
        session.apply_key("o");
        assert_eq!(session.buffer, "Bo");
    }

    // ── Which layer a request names ─────────────────────────────────────────

    // ── Which layer a request names ─────────────────────────────────────────

    #[gpui::test]
    fn a_rename_names_the_layer_the_engine_asked_for(cx: &mut gpui::TestAppContext) {
        // The layer a rename names is the engine's own node id. There is one id
        // space: the retired runtime's ids were runtime handles that could not
        // name a layer in the engine's document at all.
        let (root, window, _session, id) = open_panel(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.open_rename(model::EngineObjectId(id), cx);
                assert_eq!(
                    inspector.renaming_node(),
                    Some(model::EngineObjectId(id)),
                    "the rename names the engine's layer"
                );
            })
        });
    }

    // ── The panel and the engine, in a window ───────────────────────────────

    /// A session over a document with one rectangle on it, selected.
    fn session_with_a_selected_rectangle() -> (Rc<RefCell<figcraft_engine::Session>>, u64) {
        let mut doc = figcraft_doc::Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                figcraft_doc::NodeKind::Rectangle,
                "Hero",
                10.0,
                20.0,
                30.0,
                40.0,
            )
            .expect("a rectangle");
        let session = Rc::new(RefCell::new(figcraft_engine::Session::with_document(doc)));
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [id.0] }))
            .expect("the layer is selected");
        (session, id.0)
    }

    /// A session over a document with one text layer on it, selected.
    fn session_with_a_selected_text() -> (Rc<RefCell<figcraft_engine::Session>>, u64) {
        let mut doc = figcraft_doc::Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                figcraft_doc::NodeKind::Text(figcraft_doc::TextData::new("Headline").into()),
                "Text",
                0.0,
                0.0,
                100.0,
                30.0,
            )
            .expect("a text layer");
        let session = Rc::new(RefCell::new(figcraft_engine::Session::with_document(doc)));
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [id.0] }))
            .expect("the layer is selected");
        (session, id.0)
    }

    /// A session over a document with one frame on it, selected, with an auto
    /// layout.
    ///
    /// A frame, because an auto layout belongs to a frame: the layout rows are
    /// only real for one.
    fn session_with_a_selected_frame() -> (Rc<RefCell<figcraft_engine::Session>>, u64) {
        frame_session(true)
    }

    /// A session over a document with one frame on it, selected, with no auto
    /// layout.
    fn session_with_a_selected_bare_frame() -> (Rc<RefCell<figcraft_engine::Session>>, u64) {
        frame_session(false)
    }

    /// A session over a document with one frame on it, selected.
    fn frame_session(with_layout: bool) -> (Rc<RefCell<figcraft_engine::Session>>, u64) {
        let mut doc = figcraft_doc::Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                figcraft_doc::NodeKind::Frame,
                "Row",
                10.0,
                20.0,
                300.0,
                200.0,
            )
            .expect("a frame");
        let session = Rc::new(RefCell::new(figcraft_engine::Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            if with_layout {
                session
                    .execute("layout.add", &serde_json::json!({ "ids": [id.0] }))
                    .expect("the frame gets an auto layout");
            }
            session
                .execute("select.set", &serde_json::json!({ "ids": [id.0] }))
                .expect("the layer is selected");
        }
        (session, id.0)
    }

    /// A root view that shows the Inspector on its own.
    ///
    /// The panel is normally a part of the shell; a test that wants to see what
    /// it draws needs somewhere to draw it.
    struct Panel(Entity<Inspector>);

    impl Render for Panel {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    /// Open a window with the Inspector in it, over a session with one
    /// selected rectangle.
    fn open_panel(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<Panel>,
        &mut gpui::VisualTestContext,
        Rc<RefCell<figcraft_engine::Session>>,
        u64,
    ) {
        let (session, id) = session_with_a_selected_rectangle();
        open_panel_over(cx, session, id)
    }

    /// Open a window with the Inspector in it, over a session with one
    /// selected frame that has an auto layout.
    fn open_panel_with_a_frame(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<Panel>,
        &mut gpui::VisualTestContext,
        Rc<RefCell<figcraft_engine::Session>>,
        u64,
    ) {
        let (session, id) = session_with_a_selected_frame();
        open_panel_over(cx, session, id)
    }

    /// Open a window with the Inspector in it, over the given session.
    fn open_panel_over(
        cx: &mut gpui::TestAppContext,
        session: Rc<RefCell<figcraft_engine::Session>>,
        id: u64,
    ) -> (
        Entity<Panel>,
        &mut gpui::VisualTestContext,
        Rc<RefCell<figcraft_engine::Session>>,
        u64,
    ) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, cx| {
            let engine = cx.new(|cx| EngineCanvas::from_handle(Rc::clone(&session), cx));
            let inspector = cx.new(|_| Inspector::new());
            inspector.update(cx, |inspector, cx| inspector.set_engine_canvas(engine, cx));
            Panel(inspector)
        });
        (root, window, session, id)
    }

    #[gpui::test]
    fn the_panel_shows_the_layer_the_engine_has_selected(cx: &mut gpui::TestAppContext) {
        // The end-to-end claim: the panel reads the *engine's* selection. The
        // element ids carry the engine's node id, so a row that is laid out is a
        // row for the engine's layer and not for something the retired runtime
        // happened to have selected.
        let (root, window, _session, id) = open_panel(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        // The selectors are `&'static str`, so the ids are leaked rather than
        // borrowed: a test that cannot name the element it is looking for
        // cannot say whether it is there.
        let name: &'static str = Box::leak(format!("rename-{id}").into_boxed_str());
        let x: &'static str = Box::leak(format!("inspector-{id}-x").into_boxed_str());
        assert!(
            window.debug_bounds(name).is_some(),
            "the panel should show the layer the engine has selected"
        );
        assert!(
            window.debug_bounds(x).is_some(),
            "and the position fields of that layer"
        );
    }

    #[gpui::test]
    fn the_panel_reads_the_engines_values(cx: &mut gpui::TestAppContext) {
        // The values are the engine's: the rectangle sits at 10,20 and is 30
        // wide, and the panel says so.
        let (root, window, _session, id) = open_panel(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        let selected =
            window.update(|_, cx| inspector.update(cx, |inspector, cx| inspector.selected(cx)));
        assert_eq!(selected.len(), 1, "one layer is selected");
        let object = &selected[0];
        assert_eq!(object.id, model::EngineObjectId(id));
        assert_eq!(object.name, "Hero");
        assert_eq!(object.position.x, 10.0);
        assert_eq!(object.position.y, 20.0);
        assert_eq!(object.size.width, 30.0);
        assert_eq!(object.size.height, 40.0);
    }

    #[gpui::test]
    fn the_typography_family_row_mounts_the_font_picker(cx: &mut gpui::TestAppContext) {
        // The family menu is the ported picker, not a plain list: opening the
        // row draws the picker's search field and its list, and closing the row
        // takes them away again.
        let (session, id) = session_with_a_selected_text();
        let (root, window, _session, _id) = open_panel_over(cx, session, id);
        draw_tall(&root, window);
        assert!(
            window.debug_bounds("font-picker-search").is_none(),
            "the picker is not drawn while the family row is closed"
        );

        click(window, "typography-family-trigger");
        draw_tall(&root, window);
        let opened = window.update(|_, cx| {
            let inspector = root.read_with(cx, |panel, _| panel.0.clone());
            inspector.read_with(cx, |inspector, _| {
                inspector.typography_picker_state.borrow().open
            })
        });
        assert!(opened, "the family row mounts the picker while it is open");
        assert!(
            window.debug_bounds("font-picker-search").is_some(),
            "the family menu is the ported picker's search field"
        );
        assert!(
            window.debug_bounds("font-picker-list").is_some(),
            "and the picker draws its family list"
        );

        click(window, "typography-family-trigger");
        draw_tall(&root, window);
        assert!(
            window.debug_bounds("font-picker-search").is_none(),
            "the picker goes when the family row closes"
        );
    }

    #[gpui::test]
    fn a_number_the_panel_commits_reaches_the_engines_document(cx: &mut gpui::TestAppContext) {
        // The write path, end to end: the panel's own commit, the engine's
        // command, and the engine's document.
        let (root, window, session, id) = open_panel(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.commit_number(
                    Focus {
                        object: Some(model::EngineObjectId(id)),
                        property: Property::X,
                    },
                    55.0,
                    cx,
                )
            })
        });

        let session = session.borrow();
        let doc = session.doc().expect("a document");
        let node = doc.node(model::EngineObjectId(id)).expect("the layer");
        assert_eq!(
            doc.frame_relative(model::EngineObjectId(id)).as_coeffs()[4],
            55.0,
            "the engine's document holds the value the panel committed"
        );
        assert_eq!(node.id, model::EngineObjectId(id));
    }

    #[gpui::test]
    fn a_sizing_choice_reaches_the_engines_document(cx: &mut gpui::TestAppContext) {
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let hug = window
            .debug_bounds("inspector-layout-sizing-w")
            .expect("the W sizing control");
        window.simulate_click(hug.center(), gpui::Modifiers::none());
        window.run_until_parked();
        {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            assert_eq!(
                doc.node(model::EngineObjectId(id))
                    .expect("the layer")
                    .child_layout
                    .sizing_h,
                figcraft_doc::Sizing::Hug,
                "the engine's document holds the sizing the panel committed"
            );
        }
        let link = window
            .debug_bounds("inspector-layout-link")
            .expect("the proportion lock is on the sizing row");
        window.simulate_click(link.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let session = session.borrow();
        let doc = session.doc().expect("a document");
        assert!(
            doc.node(model::EngineObjectId(id))
                .expect("the layer")
                .constrain_proportions,
            "the lock reached the engine"
        );
    }

    #[gpui::test]
    fn a_limit_typed_into_the_layout_section_reaches_the_engine(cx: &mut gpui::TestAppContext) {
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        draw(&root, window);
        // The limits menu adds the first limit; its field then shows.
        click(window, "inspector-layout-limits");
        draw(&root, window);
        click(window, "inspector-menu-0");
        draw(&root, window);
        let selector: &'static str =
            Box::leak(format!("inspector-{id}-min-width").into_boxed_str());
        type_into(&root, window, selector, &["1", "2", "0", "enter"]);
        let session = session.borrow();
        let doc = session.doc().expect("a document");
        assert_eq!(
            doc.node(model::EngineObjectId(id))
                .expect("the layer")
                .child_layout
                .min_w,
            Some(120.0),
            "the engine's document holds the limit the panel committed"
        );
    }

    /// Draw the panel in its window and settle.
    fn draw(root: &Entity<Panel>, window: &mut gpui::VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Draw the panel in a window tall enough for the Typography section to be
    /// on screen, so a click reaches it.
    ///
    /// The window is resized as well as the drawn root: a window's viewport is
    /// what clips hit testing, so drawing tall into a short window would show
    /// the row and still not let the click through.
    fn draw_tall(root: &Entity<Panel>, window: &mut gpui::VisualTestContext) {
        let tall = size(px(300.0), px(2400.0));
        window.simulate_resize(tall);
        window.draw(point(px(0.0), px(0.0)), tall, |_, _| {
            root.clone().into_any_element()
        });
        window.run_until_parked();
    }

    /// Click the element `selector`.
    fn click(window: &mut gpui::VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the panel shows {selector}"));
        window.simulate_click(bounds.center(), gpui::Modifiers::none());
        window.run_until_parked();
    }

    /// Double-click the field `selector` and type `keys` into it.
    fn type_into(
        root: &Entity<Panel>,
        window: &mut gpui::VisualTestContext,
        selector: &'static str,
        keys: &[&str],
    ) {
        let field = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the panel shows {selector}"));
        let at = field.center();
        window.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        window.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
        });
        window.run_until_parked();
        for key in keys {
            window.update(|_, cx| {
                root.read_with(cx, |panel, _| panel.0.clone())
                    .update(cx, |inspector, cx| {
                        inspector.handle_key(key, gpui::Modifiers::none(), cx);
                    });
            });
        }
        window.run_until_parked();
    }

    #[gpui::test]
    fn a_grids_settings_and_tracks_reach_the_engine(cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        session
            .borrow_mut()
            .execute(
                "node.set",
                &serde_json::json!({"ids": [id], "props": {"layout": "grid"}}),
            )
            .expect("the frame is a grid");
        let (root, window, session, id) = open_panel_over(cx, session, id);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        // The settings row writes the layout's own flags: a click turns one over.
        let strokes_before = {
            let session = session.borrow();
            session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .strokes_included
        };
        // The settings live in a popover now: open it from its chip.
        click(window, "inspector-layout-settings");
        draw(&root, window);
        // The strokes setting is a labelled row with a menu, not a chip: open
        // the menu and pick the state that flips the current one.
        click(window, "inspector-layout-strokes");
        draw(&root, window);
        click(
            window,
            if strokes_before {
                "inspector-menu-1"
            } else {
                "inspector-menu-0"
            },
        );
        {
            let session = session.borrow();
            let strokes_after = session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .strokes_included;
            assert_eq!(
                strokes_after, !strokes_before,
                "the strokes setting reached the engine"
            );
        }
        // Close the popover again: its layer would take the next press.
        click(window, "popover-close");
        draw(&root, window);
        // A track's sizing chip cycles it and the engine takes the track edit.
        let chip = window
            .debug_bounds("inspector-track-columns-0")
            .expect("the first column track");
        window.simulate_click(chip.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        // The chip opens the sizings: pick Hug.
        let hug = window
            .debug_bounds("inspector-menu-1")
            .expect("the menu offers Hug");
        window.simulate_click(hug.center(), gpui::Modifiers::none());
        window.run_until_parked();
        {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            let tracks = &doc
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("the frame has a layout")
                .column_tracks;
            assert_eq!(
                tracks.first().map(|track| track.sizing),
                Some(figcraft_doc::Sizing::Hug),
                "the track sizing reached the engine"
            );
        }
    }

    #[gpui::test]
    fn a_grids_child_gets_its_cell_controls_and_writes_them(cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        session
            .borrow_mut()
            .execute(
                "node.set",
                &serde_json::json!({"ids": [id], "props": {"layout": "grid"}}),
            )
            .expect("the frame is a grid");
        let (root, window, session, id) = open_panel_over(cx, session, id);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        // The settings row writes the layout's own flags: a click turns one over.
        let strokes_before = {
            let session = session.borrow();
            session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .strokes_included
        };
        // The settings live in a popover now: open it from its chip.
        click(window, "inspector-layout-settings");
        draw(&root, window);
        // The strokes setting is a labelled row with a menu, not a chip: open
        // the menu and pick the state that flips the current one.
        click(window, "inspector-layout-strokes");
        draw(&root, window);
        click(
            window,
            if strokes_before {
                "inspector-menu-1"
            } else {
                "inspector-menu-0"
            },
        );
        {
            let session = session.borrow();
            let strokes_after = session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .strokes_included;
            assert_eq!(
                strokes_after, !strokes_before,
                "the strokes setting reached the engine"
            );
        }
        // Close the popover again: its layer would take the next press.
        click(window, "popover-close");
        draw(&root, window);
        // The cell controls are the child's: the grid is its parent.
        let child = session
            .borrow_mut()
            .execute(
                "node.create",
                &serde_json::json!({
                    "type": "rectangle",
                    "parent": id,
                    "x": 10.0,
                    "y": 10.0,
                    "width": 40.0,
                    "height": 30.0,
                }),
            )
            .expect("a child")["id"]
            .as_u64()
            .expect("an id");
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [child] }))
            .expect("the child is selected");
        let id = child;
        draw(&root, window);
        let selector: &'static str =
            Box::leak(format!("inspector-{id}-grid-column-span").into_boxed_str());
        let field = window
            .debug_bounds(selector)
            .expect("the grid shows the column span");
        let at = field.center();
        window.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        window.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
        });
        window.run_until_parked();
        for key in ["2", "enter"] {
            window.update(|_, cx| {
                root.read_with(cx, |panel, _| panel.0.clone())
                    .update(cx, |inspector, cx| {
                        inspector.handle_key(key, gpui::Modifiers::none(), cx);
                    });
            });
        }
        window.run_until_parked();
        {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            assert_eq!(
                doc.node(model::EngineObjectId(id))
                    .expect("the layer")
                    .child_layout
                    .grid_column_span,
                2,
                "the engine's document holds the span the panel committed"
            );
        }
        // The alignment chip takes the next setting: Auto, then Min.
        let align = window
            .debug_bounds("inspector-grid-align-h")
            .expect("the grid shows the horizontal alignment");
        window.simulate_click(align.center(), gpui::Modifiers::none());
        window.run_until_parked();
        {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            assert_eq!(
                doc.node(model::EngineObjectId(id))
                    .expect("the layer")
                    .child_layout
                    .grid_align_h,
                Some(figcraft_doc::CellAlign::Min),
                "the alignment reached the engine"
            );
        }
        // The reset returns both anchors to automatic placement.
        let auto = window
            .debug_bounds("inspector-grid-auto")
            .expect("the automatic placement reset");
        window.simulate_click(auto.center(), gpui::Modifiers::none());
        window.run_until_parked();
        {
            let session = session.borrow();
            let node = session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer");
            assert_eq!(
                node.child_layout.grid_column, None,
                "auto clears the column"
            );
            assert_eq!(node.child_layout.grid_row, None, "and the row");
        }
        // A cell anchor: 2 in the field is the engine's 0-based index 1.
        let selector: &'static str =
            Box::leak(format!("inspector-{id}-grid-column").into_boxed_str());
        type_into(&root, window, selector, &["2", "enter"]);
        {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            assert_eq!(
                doc.node(model::EngineObjectId(id))
                    .expect("the layer")
                    .child_layout
                    .grid_column,
                Some(1),
                "the anchor reached the engine"
            );
        }
    }

    #[gpui::test]
    fn a_grid_gap_typed_in_the_layout_section_reaches_the_engine(cx: &mut gpui::TestAppContext) {
        // A grid has two gaps and two fields: the column gap writes the
        // layout's gap, the row gap its cross gap, and neither writes the
        // other's value.
        let (session, id) = session_with_a_selected_frame();
        session
            .borrow_mut()
            .execute(
                "node.set",
                &serde_json::json!({"ids": [id], "props": {"layout": "grid"}}),
            )
            .expect("the frame is a grid");
        let (root, window, session, id) = open_panel_over(cx, session, id);
        // The panel is taller than a window in grid mode, and a click outside
        // the viewport is clipped: resize the window to the drawn height first.
        let tall = size(px(300.0), px(4000.0));
        window.simulate_resize(tall);
        window.draw(point(px(0.0), px(0.0)), tall, |_, _| {
            root.clone().into_any_element()
        });
        window.run_until_parked();
        assert!(
            window.debug_bounds("inspector-selection-gap").is_some(),
            "the grid shows the column gap field"
        );
        assert!(
            window
                .debug_bounds("inspector-selection-cross-gap")
                .is_some(),
            "and the row gap field"
        );
        let before = {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            doc.node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .clone()
                .expect("a layout")
        };
        type_into(
            &root,
            window,
            "inspector-selection-cross-gap",
            &["2", "4", "enter"],
        );
        let session = session.borrow();
        let doc = session.doc().expect("a document");
        let layout = doc
            .node(model::EngineObjectId(id))
            .expect("the layer")
            .layout
            .clone()
            .expect("a layout");
        assert_eq!(
            layout.cross_gap, 24.0,
            "the row gap field wrote the row gap"
        );
        assert_eq!(layout.gap, before.gap, "and left the column gap alone");
    }

    #[gpui::test]
    fn a_highlighted_paint_row_copies_and_pastes(cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        let fill = serde_json::to_value(figcraft_doc::color::Paint::solid(
            figcraft_doc::color::Color::BLACK,
        ))
        .expect("a paint");
        session
            .borrow_mut()
            .execute(
                "node.set",
                &serde_json::json!({ "ids": [id], "props": { "fills": [fill] } }),
            )
            .expect("the frame gets a fill");
        let (root, window, session, _id) = open_panel_over(cx, session, id);
        draw(&root, window);
        let row = window
            .debug_bounds("paint-fill-0")
            .expect("the frame has a fill row");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let command = gpui::Modifiers {
            platform: true,
            ..gpui::Modifiers::none()
        };
        let mut copied = false;
        window.update(|_, cx| {
            root.read_with(cx, |panel, _| panel.0.clone())
                .update(cx, |inspector, cx| {
                    copied = inspector.handle_key("c", command, cx);
                });
        });
        assert!(copied, "the chord reached the highlighted row");
        {
            let session = session.borrow();
            assert!(
                session.clipboard.paint.is_some(),
                "the engine clipboard holds the paint"
            );
        }
        let mut pasted = false;
        window.update(|_, cx| {
            root.read_with(cx, |panel, _| panel.0.clone())
                .update(cx, |inspector, cx| {
                    pasted = inspector.handle_key("v", command, cx);
                });
        });
        assert!(pasted, "the paste ran on the selection");
    }

    #[gpui::test]
    fn a_markdown_document_shows_its_source_section(cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        {
            let mut session = session.borrow_mut();
            let ds = session.ds_mut().expect("a document");
            let mut doc = (*ds.doc).clone();
            doc.get_mut(figcraft_doc::NodeId(id))
                .expect("the frame")
                .markdown = Some(figcraft_doc::Shared::from("# Title".to_owned()));
            ds.doc = std::sync::Arc::new(doc);
        }
        let (root, window, _session, _id) = open_panel_over(cx, session, id);
        draw(&root, window);
        assert!(
            window.debug_bounds("markdown-field").is_some(),
            "the selected document's Markdown source is drawn"
        );
    }

    #[gpui::test]
    fn a_mind_node_shows_its_outline(cx: &mut gpui::TestAppContext) {
        let (session, _id) = session_with_a_selected_frame();
        let node = {
            let mut session = session.borrow_mut();
            session
                .execute("file.newBoard", &serde_json::json!({"name": "Mind"}))
                .expect("a board document");
            let answer = session
                .execute("board.mindMap", &serde_json::json!({"x": 0.0, "y": 0.0}))
                .expect("the engine makes a mind map");
            let node = answer["id"].as_u64().expect("the new node's id");
            session
                .execute("select.set", &serde_json::json!({"ids": [node]}))
                .expect("the mind node is selected");
            node
        };
        let (root, window, _session, _id) = open_panel_over(cx, session, node);
        draw(&root, window);
        assert!(
            window.debug_bounds("mind-outline-add").is_some(),
            "the mind node's outline is drawn"
        );
    }

    #[gpui::test]
    fn the_variables_window_opens_and_closes(cx: &mut gpui::TestAppContext) {
        let (root, window, _session, _id) = open_panel(cx);
        // The section is far down the panel, below what a window shows, so the
        // opener is set directly; the window it opens and its close are drawn.
        window.update(|_, cx| {
            root.read_with(cx, |panel, _| panel.0.clone())
                .update(cx, |inspector, cx| {
                    inspector.variables_dialog =
                        Some(Rc::new(RefCell::new(VariablesDialogState::default())));
                    cx.notify();
                });
        });
        let shown = size(px(1200.0), px(900.0));
        window.draw(point(px(0.0), px(0.0)), shown, |_, _| {
            root.clone().into_any_element()
        });
        window.run_until_parked();
        assert!(
            window.debug_bounds("variables-dialog").is_some(),
            "the Variables window opens"
        );
        click(window, "variables-dialog-close");
        window.draw(point(px(0.0), px(0.0)), shown, |_, _| {
            root.clone().into_any_element()
        });
        window.run_until_parked();
        assert!(
            window.debug_bounds("variables-dialog").is_none(),
            "and closes"
        );
    }

    #[gpui::test]
    fn the_frame_tool_shows_the_frame_presets(cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        session
            .borrow_mut()
            .execute("tool.set", &serde_json::json!({"tool": "frame"}))
            .expect("the frame tool is chosen");
        let (root, window, _session, _id) = open_panel_over(cx, session, id);
        draw(&root, window);
        assert!(
            window.debug_bounds("frame-new-from-selection").is_some(),
            "the Frame tool's panel draws"
        );
    }

    #[gpui::test]
    fn a_nested_submenu_opens_from_the_tree(cx: &mut gpui::TestAppContext) {
        let (root, window, _session, _id) = open_panel(cx);
        window.update(|_, cx| {
            root.read_with(cx, |panel, _| panel.0.clone())
                .update(cx, |inspector, cx| {
                    inspector.menu = Some(Menu::new().submenu(
                        "Outer",
                        Menu::new().submenu(
                            "Inner",
                            Menu::new().item(
                                "Leaf",
                                MenuCommand::new("select.all", serde_json::json!({})),
                            ),
                        ),
                    ));
                    let mut state = inspector.menu_state.borrow_mut();
                    state.open("inspector-menu", MenuRect::new(10.0, 10.0, 100.0, 20.0));
                    state.tree_mut().set_open("", Some("inspector-menu-0"));
                    state
                        .tree_mut()
                        .set_open("inspector-menu-0", Some("inspector-menu-0-0"));
                    drop(state);
                    cx.notify();
                });
        });
        draw(&root, window);
        assert!(
            window.debug_bounds("inspector-menu-0-submenu").is_some(),
            "the first flyout draws"
        );
        assert!(
            window.debug_bounds("inspector-menu-0-0-submenu").is_some(),
            "and the one under it"
        );
    }

    #[gpui::test]
    fn the_layout_rows_fit_inside_the_panel(cx: &mut gpui::TestAppContext) {
        // The panel is 264 points wide and the layout rows are the widest
        // thing in it. A row that runs off the edge is a row the user cannot
        // read: the value is cut in half, and the control that was supposed to
        // say "Not set" says "Not se" instead.
        let (root, window, _session, _id) = open_panel_with_a_frame(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        // The panel's own padding, so the rows are measured against the space
        // they are actually given.
        let edge = px(264.0 - 14.0);
        for selector in [
            "inspector-layout-direction-0",
            "inspector-layout-direction-1",
            "inspector-layout-direction-2",
            "inspector-layout-wrap-0",
            "inspector-layout-gap-mode",
            "inspector-layout-align-1-1",
            "inspector-selection-gap",
            "inspector-selection-padding-h",
            "inspector-selection-padding-v",
        ] {
            let bounds = window
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("the panel draws {selector}"));
            assert!(
                bounds.right() <= edge,
                "{selector} runs off the panel: {bounds:?}"
            );
        }
    }

    #[gpui::test]
    fn a_layout_row_that_cannot_be_used_does_not_change_the_document(
        cx: &mut gpui::TestAppContext,
    ) {
        // A frame with no auto layout: the layout rows are dimmed, and a
        // dimmed row that still writes is a row that lies about being dimmed.
        let (session, id) = session_with_a_selected_bare_frame();
        let (root, window, _session, _id) = open_panel_over(cx, session, id);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        let cell = window
            .debug_bounds("inspector-layout-align-1-1")
            .expect("the panel draws the alignment picker");
        window.simulate_click(cell.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let session = _session.borrow();
        let doc = session.doc().expect("a document");
        let node = doc.node(model::EngineObjectId(id)).expect("the frame");
        assert_eq!(
            node.layout, None,
            "a dimmed alignment cell wrote an auto layout into a frame that has none"
        );
    }

    #[test]
    fn the_sizing_options_are_gated_by_what_the_layer_can_do() {
        use figcraft_doc::Sizing;
        assert_eq!(
            model::sizing_options(false, false, false),
            vec![Sizing::Fixed],
            "a plain layer with no layout parent can only be fixed"
        );
        assert_eq!(
            model::sizing_options(true, false, true),
            vec![Sizing::Fixed, Sizing::Hug, Sizing::Fill]
        );
        assert_eq!(
            model::sizing_options(false, true, false),
            vec![Sizing::Fixed, Sizing::Hug],
            "text can hug"
        );
        // The cycle stays inside what is offered.
        assert_eq!(
            model::next_sizing(Some(Sizing::Fixed), &[Sizing::Fixed]),
            Sizing::Fixed
        );
        assert_eq!(
            model::next_sizing(Some(Sizing::Hug), &[Sizing::Fixed, Sizing::Hug]),
            Sizing::Fixed,
            "the last wraps to the first"
        );
        assert_eq!(
            model::next_sizing(Some(Sizing::Fill), &[Sizing::Fixed, Sizing::Hug]),
            Sizing::Fixed,
            "an option not offered falls to the first"
        );
    }

    #[gpui::test]
    fn the_selection_spacing_reaches_the_engine(cx: &mut gpui::TestAppContext) {
        // The row is the selection's, not a layout's: two layers side by side
        // get a spacing field, and typing in it runs the engine's command.
        let (root, window, session, _id) = open_panel(cx);
        let (left, right) = {
            let mut session = session.borrow_mut();
            let page = session.page().expect("a page");
            let make = |session: &mut figcraft_engine::Session, x: f64| {
                session
                    .execute(
                        "node.create",
                        &serde_json::json!({
                            "type": "rectangle",
                            "parent": page,
                            "x": x,
                            "y": 0.0,
                            "width": 40.0,
                            "height": 40.0,
                        }),
                    )
                    .expect("a rectangle")["id"]
                    .as_u64()
                    .expect("an id")
            };
            let left = make(&mut session, 0.0);
            let right = make(&mut session, 100.0);
            session
                .execute("select.set", &serde_json::json!({ "ids": [left, right] }))
                .expect("both are selected");
            (left, right)
        };
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(6000.0)));
            window.bounds_changed(cx);
        });
        draw_tall(&root, window);
        let chip = window
            .debug_bounds("inspector-spacing-horizontal")
            .expect("the spacing row draws its horizontal field");
        window.simulate_click(chip.center(), gpui::Modifiers::none());
        window.run_until_parked();
        for key in ["2", "4", "enter"] {
            window.update(|_, cx| {
                root.read_with(cx, |panel, _| panel.0.clone())
                    .update(cx, |inspector, cx| {
                        inspector.handle_key(key, gpui::Modifiers::none(), cx);
                    });
            });
        }
        window.run_until_parked();
        let spacing = {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            figcraft_engine::selection_spacing::selection_spacing(
                doc,
                &[model::EngineObjectId(left), model::EngineObjectId(right)],
            )
            .horizontal
            .and_then(|axis| axis.value)
        };
        assert_eq!(spacing, Some(24.0), "the typed spacing reached the engine");
    }

    #[gpui::test]
    fn the_scale_draft_and_the_window_draft_reach_the_gate(cx: &mut gpui::TestAppContext) {
        let (root, window, _session, _id) = open_panel(cx);
        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        let (cancelled, still_open) = window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.scale_state.borrow_mut().factor =
                    Some(crate::inspector::draft::TextDraft::selected("2"));
                let cancelled = inspector.cancel_in_flight(cx);
                (cancelled, inspector.scale_state.borrow().factor.is_some())
            })
        });
        assert!(cancelled, "the scale draft is a rung of the ladder");
        assert!(!still_open, "and it is given up");
        // The Variables window's own drafts count as text fields too.
        let open = window.update(|_, cx| {
            inspector.update(cx, |inspector, _| {
                inspector.variables_dialog =
                    Some(Rc::new(RefCell::new(VariablesDialogState::default())));
                let closed = inspector.variables_draft_open();
                inspector
                    .variables_dialog
                    .as_ref()
                    .expect("just set")
                    .borrow_mut()
                    .panel
                    .borrow_mut()
                    .draft = Some(crate::engine::panel_variables::VariableDraft::default());
                (closed, inspector.variables_draft_open())
            })
        });
        assert_eq!(open, (false, true), "a draft in the window is a text field");
    }

    #[gpui::test]
    fn the_padding_command_writes(_cx: &mut gpui::TestAppContext) {
        let (session, id) = session_with_a_selected_frame();
        session
            .borrow_mut()
            .execute("layout.add", &serde_json::json!({}))
            .expect("a layout");
        let (command, params) = model::layout_command(
            &model::LayoutEdit::PaddingHorizontal(20.0),
            &[figcraft_doc::NodeId(id)],
        );
        session
            .borrow_mut()
            .execute(&command, &params)
            .expect("the command runs");
        let padding = {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            doc.node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .padding[1]
        };
        assert_eq!(padding, 20.0, "the command writes the padding: {command}");
    }

    #[gpui::test]
    fn a_stale_highlight_supplies_no_paste_index(cx: &mut gpui::TestAppContext) {
        // The paste index comes from the highlighted row only while it belongs
        // to the selection shown.
        let (root, window, session, _id) = open_panel(cx);
        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        let (doc_uid, selection) = {
            let session = session.borrow();
            let ds = session.ds().expect("a document");
            (ds.uid, ds.selection.clone())
        };
        let highlight = |ids: Vec<figcraft_doc::NodeId>| Highlight {
            kind: PropertyKind::Fill,
            index: 0,
            ids,
            doc: doc_uid,
            rect: None,
        };
        window.update(|_, cx| {
            inspector.update(cx, |inspector, _| {
                inspector.property_row = Some(highlight(selection));
            });
        });
        let kept = window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.current_property_row(cx).is_some()
            })
        });
        assert!(kept, "the row belongs to the selection shown");
        window.update(|_, cx| {
            inspector.update(cx, |inspector, _| {
                inspector.property_row = Some(highlight(Vec::new()));
            });
        });
        let stale = window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.current_property_row(cx).is_some()
            })
        });
        assert!(!stale, "a row from another selection reads as none");
    }

    #[gpui::test]
    fn a_relative_padding_writes(cx: &mut gpui::TestAppContext) {
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        // A non-zero start: `+10` from 20 is 30 only if the edit reads the
        // field's value (the absolute fallback would write 10).
        let (command, params) = model::layout_command(
            &model::LayoutEdit::PaddingHorizontal(20.0),
            &[figcraft_doc::NodeId(id)],
        );
        session
            .borrow_mut()
            .execute(&command, &params)
            .expect("the padding is set");
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(6000.0)));
            window.bounds_changed(cx);
        });
        draw(&root, window);
        let padding = || {
            let session = session.borrow();
            session
                .doc()
                .expect("a document")
                .node(model::EngineObjectId(id))
                .expect("the layer")
                .layout
                .as_ref()
                .expect("a layout")
                .padding[1]
        };
        let before = padding();
        // Open the field.
        let field = window
            .debug_bounds("inspector-selection-padding-h")
            .expect("the panel shows the padding field");
        let at = field.center();
        window.simulate_event(gpui::MouseDownEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
            first_mouse: false,
        });
        window.simulate_event(gpui::MouseUpEvent {
            position: at,
            modifiers: gpui::Modifiers::none(),
            button: gpui::MouseButton::Left,
            click_count: 2,
        });
        window.run_until_parked();
        let press = |key: &str, window: &mut gpui::VisualTestContext, root: &Entity<Panel>| {
            window.update(|_, cx| {
                root.read_with(cx, |panel, _| panel.0.clone())
                    .update(cx, |inspector, cx| {
                        inspector.handle_key(key, gpui::Modifiers::none(), cx)
                    })
            })
        };
        let state = |window: &mut gpui::VisualTestContext, root: &Entity<Panel>| {
            window.update(|_, cx| {
                root.read_with(cx, |panel, _| panel.0.clone())
                    .update(cx, |inspector, _| {
                        inspector
                            .edit
                            .as_ref()
                            .map(|edit| (edit.focus.property, edit.buffer().to_owned()))
                    })
            })
        };
        let opened = state(window, &root);
        assert!(
            matches!(opened, Some((Property::PaddingHorizontal, _))),
            "the press opened the padding field: {opened:?}"
        );
        for (key, buffer) in [("+", "+"), ("1", "+1"), ("0", "+10")] {
            assert!(press(key, window, &root), "{key} is the field's");
            let typed = state(window, &root).map(|(_, buffer)| buffer);
            assert_eq!(typed.as_deref(), Some(buffer), "after {key}");
        }
        assert!(press("enter", window, &root), "enter is the field's");
        assert_eq!(state(window, &root), None, "the field closed");
        assert_eq!(before, 20.0, "the field starts from the seeded padding");
        assert_eq!(
            padding(),
            30.0,
            "the relative edit wrote from the shown value"
        );
    }

    #[test]
    fn a_mixed_size_offers_no_limit() {
        // Both sizes known: all four are offered.
        assert_eq!(
            Inspector::limit_items(Some(10.0), Some(20.0), [false; 4]).len(),
            4
        );
        // A mixed width has no number to seed a limit with.
        let items = Inspector::limit_items(None, Some(20.0), [false; 4]);
        assert_eq!(items.len(), 2);
        assert!(items
            .iter()
            .all(|(_, props)| props.get("minWidth").is_none() && props.get("maxWidth").is_none()));
        // A limit already there is not offered again.
        assert_eq!(
            Inspector::limit_items(Some(10.0), Some(20.0), [true, true, false, true]).len(),
            1
        );
    }

    #[test]
    fn a_padding_is_a_layout_edit() {
        use crate::engine::inspector_model::LayoutEdit;
        assert!(
            Property::PaddingHorizontal.style_edit(20.0).is_none(),
            "a padding is not a style edit"
        );
        assert!(matches!(
            Property::PaddingHorizontal.layout_edit(20.0),
            Some(LayoutEdit::PaddingHorizontal(value)) if value == 20.0
        ));
    }

    #[test]
    fn a_relative_text_parses_as_a_relative_edit() {
        use crate::engine::widget_field_math::{self, Percent, Typed};
        let parsed = widget_field_math::parse("+10", Percent::Relative);
        assert!(
            matches!(parsed, Some(Typed::Rel(_))),
            "+10 is a relative edit: {parsed:?}"
        );
    }

    #[gpui::test]
    fn a_dimmed_preset_chip_does_nothing(cx: &mut gpui::TestAppContext) {
        // The chip is dimmed without a stroke, and being dimmed must mean inert.
        let (root, window, session, id) = open_panel(cx);
        let width = |session: &Rc<RefCell<figcraft_engine::Session>>| {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            doc.node(model::EngineObjectId(id))
                .expect("the layer")
                .stroke
                .weight
        };
        let before = width(&session);
        // The presets are low in the panel: the window is made tall enough to
        // reach and click them.
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(20_000.0)));
            window.bounds_changed(cx);
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(20_000.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("fill-color-trigger").is_some(),
            "the appearance section draws"
        );
        let chip = window
            .debug_bounds("preset-stroke-width-4")
            .expect("the width presets draw");
        window.simulate_click(chip.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert_eq!(width(&session), before, "a dimmed chip commits nothing");
    }

    #[gpui::test]
    fn a_rename_and_a_field_go_with_their_surface(cx: &mut gpui::TestAppContext) {
        let (root, window, session, id) = open_panel(cx);
        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        // A rename on the selected layer, and a field open on it.
        window.update(|_, cx| {
            inspector.update(cx, |inspector, _| {
                inspector.rename = Some(RenameSession {
                    id: model::EngineObjectId(id),
                    buffer: "Card".to_owned(),
                    select_all: true,
                });
                inspector.edit = Some(NumberEdit::editing(
                    Focus {
                        object: Some(model::EngineObjectId(id)),
                        property: Property::X,
                    },
                    "10".to_owned(),
                ));
            });
        });
        // Another selection: the rename no longer has a layer.
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [] }))
            .expect("the selection clears");
        draw(&root, window);
        let renamed =
            window.update(|_, cx| inspector.update(cx, |inspector, _| inspector.rename.is_some()));
        assert!(!renamed, "the rename went with its layer");
        // Another tab: the open field goes with the old one.
        window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| inspector.open_tab(1, cx));
        });
        let edited =
            window.update(|_, cx| inspector.update(cx, |inspector, _| inspector.edit.is_some()));
        assert!(!edited, "the field was given up on the tab switch");
    }

    #[gpui::test]
    fn a_group_can_get_an_auto_layout(cx: &mut gpui::TestAppContext) {
        // The engine converts a single group in place, so the button is offered
        // for it as the reference offers it.
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(6000.0)));
            window.bounds_changed(cx);
        });
        let group = session
            .borrow_mut()
            .execute("object.group", &serde_json::json!({ "ids": [id] }))
            .expect("a group")["id"]
            .as_u64()
            .expect("an id");
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [group] }))
            .expect("the group is selected");
        draw_tall(&root, window);
        assert!(
            window.debug_bounds("inspector-layout-add").is_some(),
            "a group is offered an auto layout"
        );
        click(window, "inspector-layout-add");
        let has_layout = {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            doc.node(model::EngineObjectId(group))
                .expect("the group")
                .layout
                .is_some()
        };
        assert!(has_layout, "the engine gave the group a layout");
    }

    #[gpui::test]
    fn a_layer_in_a_grid_gets_its_cell_controls(cx: &mut gpui::TestAppContext) {
        // The cell controls are the grid's children's: a layer inside a grid
        // frame has the span and alignment rows.
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(6000.0)));
            window.bounds_changed(cx);
        });
        draw_tall(&root, window);
        session
            .borrow_mut()
            .execute("layout.add", &serde_json::json!({}))
            .expect("the frame gets a layout");
        session
            .borrow_mut()
            .execute(
                "node.set",
                &serde_json::json!({ "ids": [id], "props": { "layout": "grid" } }),
            )
            .expect("the frame is a grid");
        let child = session
            .borrow_mut()
            .execute(
                "node.create",
                &serde_json::json!({
                    "type": "rectangle",
                    "parent": id,
                    "x": 10.0,
                    "y": 10.0,
                    "width": 40.0,
                    "height": 30.0,
                }),
            )
            .expect("a child")["id"]
            .as_u64()
            .expect("an id");
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [child] }))
            .expect("the child is selected");
        draw_tall(&root, window);
        let selector: &'static str =
            Box::leak(format!("inspector-{child}-grid-column-span").into_boxed_str());
        assert!(
            window.debug_bounds(selector).is_some(),
            "the child of a grid shows its column span"
        );
    }

    #[gpui::test]
    fn a_layer_in_a_layout_frame_gets_its_sizing_row(cx: &mut gpui::TestAppContext) {
        // Sizing is the parent layout's business: a layer inside an auto layout
        // frame has the row even without a layout of its own.
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        // The panel is taller than a window: the click has to land in it.
        window.update(|window, cx| {
            window.resize(size(px(300.0), px(6000.0)));
            window.bounds_changed(cx);
        });
        draw_tall(&root, window);
        session
            .borrow_mut()
            .execute("layout.add", &serde_json::json!({}))
            .expect("the frame gets a layout");
        let child = {
            let mut session = session.borrow_mut();
            let out = session
                .execute(
                    "node.create",
                    &serde_json::json!({
                        "type": "rectangle",
                        "parent": id,
                        "x": 10.0,
                        "y": 10.0,
                        "width": 40.0,
                        "height": 30.0,
                    }),
                )
                .expect("a child");
            out["id"].as_u64().expect("an id")
        };
        session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [child] }))
            .expect("the child is selected");
        draw_tall(&root, window);
        assert!(
            window.debug_bounds("inspector-layout-sizing-w").is_some(),
            "the child of a layout frame has the sizing row"
        );
        // The click's command path is the frame layout's own, tested elsewhere.
    }

    #[gpui::test]
    fn a_clip_click_reaches_the_engines_document(cx: &mut gpui::TestAppContext) {
        // The clip row is a frame fact and its click is one `node.set`: the
        // document's own clip flips.
        let (root, window, session, id) = open_panel_with_a_frame(cx);
        draw_tall(&root, window);
        let clip = || {
            let session = session.borrow();
            let doc = session.doc().expect("a document");
            doc.node(model::EngineObjectId(id)).expect("the layer").clip
        };
        let before = clip();
        click(window, "inspector-layout-clip");
        assert_eq!(clip(), !before, "the clip row reached the engine");
    }

    #[gpui::test]
    fn a_style_the_panel_commits_reaches_the_engines_document(cx: &mut gpui::TestAppContext) {
        // The same, for the paint: a style change is one operation across the
        // selection, and it lands in the engine's document.
        let (root, window, session, id) = open_panel(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        let inspector = window.update(|_, cx| root.read_with(cx, |panel, _| panel.0.clone()));
        window.update(|_, cx| {
            inspector.update(cx, |inspector, cx| {
                inspector.commit_style(model::StyleEdit::Opacity(0.5), cx)
            })
        });

        let session = session.borrow();
        let doc = session.doc().expect("a document");
        let node = doc.node(model::EngineObjectId(id)).expect("the layer");
        assert_eq!(node.opacity, 0.5, "the engine's document holds the opacity");
    }
}
