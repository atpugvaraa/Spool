//! The paints panel: the fill and stroke rows the Inspector shows.
//!
//! Ported from figcraft's `ui-egui/src/panels/right/paints.rs`: one row per
//! paint in the selection's fill (or stroke) list, with the paint's swatch and
//! name, its opacity, its visibility and the button that removes it; a `+` on
//! the section that adds one; and the paint's colour control behind the swatch.
//!
//! # What this module owns
//!
//! 1. **The model.** [`PaintListModel`] reads the engine's [`Document`] and
//!    folds the selection's lists into the rows the panel shows. A selection
//!    either agrees on a list (which may be empty), disagrees about it
//!    ("Mixed"), or has nothing to read ("Not set").
//! 2. **The commands.** [`PaintAction`] turns a change into the engine's own
//!    command spelling: `fill.add`, `fill.set`, `fill.remove` and `fill.move`,
//!    and the `stroke.*` twins.
//! 3. **The panel state.** [`PaintsState`] holds which row is open and what is
//!    being typed. It is presentation only and never reaches the document.
//! 4. **The drawing.** [`section`] draws the rows and asks the host to run the
//!    changes.
//!
//! # Which rows a selection shows
//!
//! figcraft shows the list every selected layer agrees on, the last paint
//! first (the last paint is on top). A selection that disagrees shows no rows
//! at all and a note instead: the `+` then replaces every layer's list with
//! the one paint they share, so there is a list to edit again. An empty list
//! is an answer, not a disagreement: it shows no rows, and the `+` adds to it.
//!
//! # The engine is the authority
//!
//! Nothing here mutates the document. Every change is a command id and its
//! parameters, built once and executed by the surface that owns the engine.

use figcraft_doc::color::{BlendMode, Color as EngineColor, Paint, PaintKind};
use figcraft_doc::{Document, Node, NodeId};
use figcraft_engine::cmd::lists::{moved_index, removed_index};
use gpui::{div, prelude::*, px, rgb, rgba, AnyElement, Context, Hsla, SharedString};
use serde_json::{Map, Value as JsonValue};
use std::cell::RefCell;
use std::rc::Rc;

use crate::engine::ui;
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The slot
// ═══════════════════════════════════════════════════════════════════════════

/// Which paint list a row belongs to.
///
/// The fill list and the stroke list are the same shape and different
/// commands, so the slot is the one place that decides which spelling a row
/// speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PaintSlot {
    /// The layer's fills.
    Fill,
    /// The layer's strokes.
    Stroke,
}

impl PaintSlot {
    /// The label the section shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Fill => "Fill",
            Self::Stroke => "Stroke",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
        }
    }

    /// The engine's command that adds one paint.
    pub fn add_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.add",
            Self::Stroke => "stroke.add",
        }
    }

    /// The engine's command that removes one paint.
    pub fn remove_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.remove",
            Self::Stroke => "stroke.remove",
        }
    }

    /// The engine's command that sets one paint.
    pub fn set_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.set",
            Self::Stroke => "stroke.set",
        }
    }

    /// The engine's command that moves one paint.
    pub fn move_command(self) -> &'static str {
        match self {
            Self::Fill => "fill.move",
            Self::Stroke => "stroke.move",
        }
    }

    /// The paint list of one layer.
    pub fn paints(self, node: &Node) -> &[Paint] {
        match self {
            Self::Fill => &node.fills,
            Self::Stroke => &node.strokes,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// What a selection's paint list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintListState {
    /// Every selected layer agrees, and none of them has a paint.
    Empty,
    /// Every selected layer agrees on a non-empty list.
    Paints,
    /// The layers disagree about their paints.
    Mixed,
    /// There is no layer to read.
    Unset,
}

/// One paint of the selection's list, as a row.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintRow {
    /// The paint's index in the engine's list (bottom first).
    pub index: usize,
    /// The paint's short name: its hex, the gradient's kind, or "Image".
    pub label: String,
    /// The solid colour, for the swatch; `None` for a gradient, image or
    /// pattern, which the row names instead.
    pub color: Option<EngineColor>,
    /// The paint's opacity, in per cent, as the field shows it.
    pub opacity: f64,
    /// The paint's blend mode.
    pub blend: BlendMode,
    /// Whether the paint is drawn.
    pub visible: bool,
    /// Whether the exporters draw it.
    pub show_in_export: bool,
}

impl PaintRow {
    /// One paint's row.
    fn read(index: usize, paint: &Paint) -> Self {
        Self {
            index,
            label: paint.label(),
            color: match &paint.kind {
                PaintKind::Solid { color } => Some(*color),
                PaintKind::Gradient(_) | PaintKind::Image(_) | PaintKind::Pattern(_) => None,
            },
            // The engine holds a fraction; the field shows a percentage.
            opacity: (f64::from(paint.opacity) * 100.0).round(),
            blend: paint.blend,
            visible: paint.visible,
            show_in_export: paint.show_in_export,
        }
    }
}

/// The paints of a selection: the fill or stroke list, folded across the
/// layers.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintListModel {
    /// The list being read.
    pub slot: PaintSlot,
    /// The layers a change applies to.
    pub ids: Vec<NodeId>,
    /// The list every selected layer agrees on, or a disagreement / absence.
    pub list: Fold<Vec<Paint>>,
    /// The rows, topmost first: the last paint is on top, as the engine
    /// stacks it.
    pub rows: Vec<PaintRow>,
    /// The row highlighted for copy and paste, when it is one of this list's.
    pub highlight: Option<usize>,
}

impl PaintListModel {
    /// The paints of a selection.
    ///
    /// A layer the document does not hold is skipped rather than read as an
    /// empty list, so a stale id cannot turn a one-layer selection into a
    /// disagreement.
    pub fn read(doc: &Document, ids: &[NodeId], slot: PaintSlot) -> Self {
        let readings = ids
            .iter()
            .filter_map(|id| doc.node(*id))
            .map(|node| Some(slot.paints(node).to_vec()));
        let list: Fold<Vec<Paint>> = readings.collect();
        let rows = match &list {
            Fold::One(paints) => paints
                .iter()
                .enumerate()
                .rev()
                .map(|(index, paint)| PaintRow::read(index, paint))
                .collect(),
            Fold::Mixed | Fold::Unset => Vec::new(),
        };
        Self {
            slot,
            ids: ids.to_vec(),
            list,
            rows,
            highlight: None,
        }
    }

    /// What the selection's list is.
    pub fn state(&self) -> PaintListState {
        match &self.list {
            Fold::One(paints) if paints.is_empty() => PaintListState::Empty,
            Fold::One(_) => PaintListState::Paints,
            Fold::Mixed => PaintListState::Mixed,
            Fold::Unset => PaintListState::Unset,
        }
    }

    /// Whether the section shows no rows at all.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Whether adding a paint replaces every layer's list.
    ///
    /// On a mixed selection the `+` replaces every layer's paints, so the one
    /// paint they then share is edited across them all; on an agreed list it
    /// adds on top.
    pub fn add_replaces(&self) -> bool {
        !matches!(&self.list, Fold::One(_))
    }

    /// The index the paint a `+` adds takes.
    ///
    /// The end of the list, or zero on a mixed one, where the list is replaced.
    pub fn next_index(&self) -> usize {
        match &self.list {
            Fold::One(paints) => paints.len(),
            Fold::Mixed | Fold::Unset => 0,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// A change the panel asks the engine for.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintAction {
    /// Add one paint on top of every selected layer's list.
    Add {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// Whether the new paint replaces every layer's list.
        replace: bool,
    },
    /// Remove one paint.
    Remove {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
    },
    /// Move one paint to another index.
    Move {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The index the paint leaves.
        from: usize,
        /// The index it has after the move.
        to: usize,
    },
    /// Set one paint's solid colour.
    SetColor {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
        /// The colour to set.
        color: EngineColor,
    },
    /// Set one paint's opacity.
    SetOpacity {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
        /// The opacity, in per cent.
        opacity: f64,
    },
    /// Show or hide one paint.
    SetVisible {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
        /// Whether the paint is drawn.
        visible: bool,
    },
    /// Keep one fill out of exports, or put it back.
    SetExport {
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The fill's index in the list.
        index: usize,
        /// Whether the exporters draw it.
        show_in_export: bool,
    },
    /// Blend one paint with what is behind it.
    SetBlend {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
        /// The blend mode to set.
        blend: BlendMode,
    },
}

impl PaintAction {
    /// The paint list this action edits.
    pub fn slot(&self) -> PaintSlot {
        match self {
            Self::Add { slot, .. }
            | Self::Remove { slot, .. }
            | Self::Move { slot, .. }
            | Self::SetColor { slot, .. }
            | Self::SetOpacity { slot, .. }
            | Self::SetVisible { slot, .. }
            | Self::SetBlend { slot, .. } => *slot,
            // Only a fill's paint carries an export setting.
            Self::SetExport { .. } => PaintSlot::Fill,
        }
    }

    /// The engine command this action is, spelled the way the engine spells
    /// it.
    ///
    /// The parameter names are the engine's own (`index`, `opacity`,
    /// `visible`, `showInExport`, `blend`, `from`, `to`), read out of the
    /// engine's command specs rather than guessed.
    pub fn command(&self) -> (String, JsonValue) {
        let mut params = Map::new();
        let command = match self {
            Self::Add { slot, ids, replace } => {
                params.insert("ids".to_owned(), ids_json(ids));
                if *replace {
                    params.insert("replace".to_owned(), JsonValue::Bool(true));
                }
                slot.add_command()
            }
            Self::Remove { slot, ids, index } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                slot.remove_command()
            }
            Self::Move {
                slot,
                ids,
                from,
                to,
            } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("from".to_owned(), JsonValue::from(*from as u64));
                params.insert("to".to_owned(), JsonValue::from(*to as u64));
                slot.move_command()
            }
            Self::SetColor {
                slot,
                ids,
                index,
                color,
            } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                params.insert("color".to_owned(), JsonValue::String(color.to_css_hex()));
                slot.set_command()
            }
            Self::SetOpacity {
                slot,
                ids,
                index,
                opacity,
            } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                // The field is a percentage; the engine holds a fraction.
                params.insert(
                    "opacity".to_owned(),
                    JsonValue::from((opacity / 100.0).clamp(0.0, 1.0)),
                );
                slot.set_command()
            }
            Self::SetVisible {
                slot,
                ids,
                index,
                visible,
            } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                params.insert("visible".to_owned(), JsonValue::Bool(*visible));
                slot.set_command()
            }
            Self::SetExport {
                ids,
                index,
                show_in_export,
            } => {
                // Only a fill's paint carries an export setting: the engine's
                // `stroke.set` has no `showInExport`.
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                params.insert("showInExport".to_owned(), JsonValue::Bool(*show_in_export));
                PaintSlot::Fill.set_command()
            }
            Self::SetBlend {
                slot,
                ids,
                index,
                blend,
            } => {
                params.insert("ids".to_owned(), ids_json(ids));
                params.insert("index".to_owned(), JsonValue::from(*index as u64));
                // The engine reads a blend mode by its label.
                params.insert(
                    "blend".to_owned(),
                    JsonValue::String(blend.label().to_owned()),
                );
                slot.set_command()
            }
        };
        (command.to_owned(), JsonValue::Object(params))
    }
}

/// The engine's spelling of a selection.
fn ids_json(ids: &[NodeId]) -> JsonValue {
    JsonValue::Array(ids.iter().map(|id| JsonValue::from(id.0)).collect())
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// An opacity field being typed into.
///
/// A buffer, not a second copy of the paint: the value becomes real only when
/// Enter hands it to the engine as one semantic operation. The text arrives
/// selected, so the first keystroke replaces it rather than appending to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaintDraft {
    /// The row's index in the paint list.
    pub index: usize,
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the next keystroke replaces it.
    pub select_all: bool,
}

/// The panel's own state. Presentation only: never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaintsState {
    /// The row whose colour control is open, if one is.
    pub open: Option<usize>,
    /// The opacity field being typed into, if one is.
    pub draft: Option<PaintDraft>,
}

impl PaintsState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// A paint was removed at `removed`: the open row and the draft follow the list.
    ///
    /// The row flags stay with their rows (`panel_list_drag`'s rule), and the flag of the
    /// removed row goes with it.
    pub fn removed(&mut self, removed: usize) {
        self.open = self.open.and_then(|open| removed_index(open, removed));
        if let Some(mut draft) = self.draft.take() {
            if let Some(index) = removed_index(draft.index, removed) {
                draft.index = index;
                self.draft = Some(draft);
            }
        }
    }

    /// A paint moved from `from` to `to`: the open row and the draft follow it.
    pub fn moved(&mut self, from: usize, to: usize) {
        self.open = self.open.map(|open| moved_index(open, from, to));
        if let Some(draft) = &mut self.draft {
            draft.index = moved_index(draft.index, from, to);
        }
    }

    /// Open one row's colour control, or close it if it is already open.
    ///
    /// One row at a time: two open controls would be two places to change the
    /// same paint, and only one of them would be the one the user is looking
    /// at.
    pub fn toggle(&mut self, index: usize) {
        if self.open == Some(index) {
            self.close();
        } else {
            self.open = Some(index);
            self.draft = None;
        }
    }

    /// Close the colour control and give up whatever was being typed.
    pub fn close(&mut self) {
        self.open = None;
        self.draft = None;
    }

    /// Begin typing one row's opacity.
    pub fn begin_opacity(&mut self, index: usize, opacity: f64) {
        self.draft = Some(PaintDraft {
            index,
            text: format_opacity(opacity),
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

    /// Handle one keystroke in the opacity field.
    ///
    /// The buffer and the selection are [`TextDraft`]'s grammar; Enter and
    /// Escape keep the field's own meaning: Enter commits the number, Escape
    /// abandons without touching the document.
    pub fn handle_key(
        &mut self,
        key: &str,
        slot: PaintSlot,
        ids: &[NodeId],
    ) -> Option<PaintAction> {
        let draft = self.draft.as_mut()?;
        match TextDraft::edit(&mut draft.text, &mut draft.select_all, key) {
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                let opacity = number(&draft.text)?;
                Some(PaintAction::SetOpacity {
                    slot,
                    ids: ids.to_vec(),
                    index: draft.index,
                    opacity: opacity.clamp(0.0, 100.0),
                })
            }
            KeyOutcome::Cancel => {
                self.draft = None;
                None
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }
}

/// An opacity as the field shows it: a whole percentage, or one decimal.
fn format_opacity(opacity: f64) -> String {
    format!("{}", (opacity * 10.0).round() / 10.0)
}

/// A number a field can hold.
///
/// `None` when the text is not a number, so a field that cannot be read
/// commits nothing rather than committing a default.
fn number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// The surface that runs the paints panel's changes.
///
/// The Inspector is the one that implements it: the panel asks, and the
/// surface that owns the engine runs the command and owns the colour picker.
pub trait PaintsHost: Sized + 'static {
    /// Run one paint change through the engine.
    fn run_paint_action(&mut self, action: PaintAction, cx: &mut Context<Self>);

    /// Open or close the colour picker for a paint list.
    ///
    /// The picker belongs to the Inspector (it edits a layer's paint
    /// property, not a copy this panel keeps), so the panel asks and the
    /// Inspector toggles it.
    fn toggle_paint_picker(&mut self, slot: PaintSlot, cx: &mut Context<Self>);

    /// Highlight row `index` of `slot`'s list, of the selection `ids`, for copy and paste.
    fn highlight_paint(
        &mut self,
        slot: PaintSlot,
        index: usize,
        ids: &[NodeId],
        cx: &mut Context<Self>,
    );
}

/// The paints panel: the section header with its add button, then one row per
/// paint, or the note that says why there are none.
pub fn section<T: PaintsHost>(
    model: &PaintListModel,
    state: Rc<RefCell<PaintsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .id(SharedString::from(format!("paints-{}", model.slot.slug())));
    column = column.child(header(model, state.clone(), cx));
    if model.add_replaces() {
        column = column.child(note("Click + to replace mixed content"));
    }
    for row in &model.rows {
        column = column.child(paint_row(model, row, state.clone(), cx));
    }
    column
}

/// The section's title and its add button.
fn header<T: PaintsHost>(
    model: &PaintListModel,
    state: Rc<RefCell<PaintsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let slot = model.slot;
    let ids = model.ids.clone();
    let replace = model.add_replaces();
    let next = model.next_index();
    let selector = format!("paints-{}-add", slot.slug());
    let opening = state;
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(slot.label()),
        )
        .child(
            small_button(selector, "＋").on_click(cx.listener(move |host, _, _, cx| {
                host.run_paint_action(
                    PaintAction::Add {
                        slot,
                        ids: ids.clone(),
                        replace,
                    },
                    cx,
                );
                // The new paint is on top, and its picker opens: the paint a
                // `+` just made is the one the user wants to colour.
                opening.borrow_mut().open = Some(next);
                host.toggle_paint_picker(slot, cx);
            })),
        )
}

/// One paint's row: its swatch and name, its opacity, its visibility and the
/// button that removes it.
fn paint_row<T: PaintsHost>(
    model: &PaintListModel,
    row: &PaintRow,
    state: Rc<RefCell<PaintsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let slot = model.slot;
    let ids = model.ids.clone();
    let index = row.index;
    let visible = row.visible;
    let opacity = row.opacity;
    let swatch = row.color.map(|color| {
        // The swatch shows the paint as it is painted: the colour with the
        // paint's own opacity folded in.
        gpui_color(color.with_alpha(color.a * (row.opacity as f32 / 100.0)))
    });
    let open = state
        .borrow()
        .draft
        .clone()
        .filter(|draft| draft.index == index);

    let mut element = div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(28.0))
        .id(SharedString::from(format!(
            "paint-{}-{}",
            slot.slug(),
            index
        )))
        // A test looks a row up by its list and index. A no-op in a release build.
        .debug_selector(move || format!("paint-{}-{}", slot.slug(), index));
    if model.highlight == Some(index) {
        element = element.bg(rgb(theme::tokens_now().selected_row));
    }
    // A click on the row highlights it: the background around the controls,
    // as the reference's row target does.
    let row_ids = ids.clone();
    element = element.on_click(cx.listener(move |host, _, _, cx| {
        host.highlight_paint(slot, index, &row_ids, cx);
    }));

    // The swatch: the colour control. It opens the Inspector's picker for
    // this paint list.
    let swatch_selector = format!("paint-{}-{}-swatch", slot.slug(), index);
    let opening = state.clone();
    element = element.child(
        div()
            .id(SharedString::from(swatch_selector.clone()))
            .debug_selector(move || swatch_selector.clone())
            .w(px(20.0))
            .h(px(20.0))
            .rounded_sm()
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .bg(swatch.unwrap_or_else(|| rgb(theme::tokens_now().field).into()))
            .cursor_pointer()
            .on_click(cx.listener(move |host, _, _, cx| {
                opening.borrow_mut().toggle(index);
                host.toggle_paint_picker(slot, cx);
            })),
    );

    // The paint's name: its hex, the gradient's kind, or "Image".
    element = element.child(
        div()
            .flex_1()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text))
            .child(row.label.clone()),
    );

    // The opacity, in per cent: a click starts typing a new one.
    let opacity_selector = format!("paint-{}-{}-opacity", slot.slug(), index);
    let opacity_control: AnyElement = match open {
        Some(open) => {
            let (typed, entered, escaped) =
                (Rc::clone(&state), Rc::clone(&state), Rc::clone(&state));
            let action_ids = ids.clone();
            div()
                .w(px(44.0))
                .child(
                    ui::text_field(
                        opacity_selector.clone(),
                        &open.text,
                        "",
                        move |_: &mut T, text, cx| {
                            if let Some(draft) = typed.borrow_mut().draft.as_mut() {
                                draft.text = text.to_owned();
                                draft.select_all = false;
                            }
                            cx.notify();
                        },
                        cx,
                    )
                    .on_enter(move |host: &mut T, cx| {
                        let action = entered.borrow_mut().handle_key("enter", slot, &action_ids);
                        if let Some(action) = action {
                            host.run_paint_action(action, cx);
                        }
                        cx.notify();
                    })
                    .on_escape(move |_: &mut T, cx| {
                        escaped.borrow_mut().cancel();
                        cx.notify();
                    })
                    .autofocus(),
                )
                .into_any_element()
        }
        None => {
            let editing = state.clone();
            div()
                .id(SharedString::from(opacity_selector.clone()))
                .debug_selector(move || opacity_selector.clone())
                .w(px(44.0))
                .px(px(5.0))
                .py(px(3.0))
                .rounded_sm()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_text()
                .child(format!("{}%", row.opacity))
                .on_click(cx.listener(move |_host, _, _, cx| {
                    editing.borrow_mut().begin_opacity(index, opacity);
                    cx.notify();
                }))
                .into_any_element()
        }
    };
    element = element.child(opacity_control);

    // The eye: whether the paint is drawn.
    let eye_selector = format!("paint-{}-{}-visibility", slot.slug(), index);
    let ids_for_eye = ids.clone();
    element = element.child(
        small_button(eye_selector, if visible { "◉" } else { "○" }).on_click(cx.listener(
            move |host, _, _, cx| {
                host.run_paint_action(
                    PaintAction::SetVisible {
                        slot,
                        ids: ids_for_eye.clone(),
                        index,
                        visible: !visible,
                    },
                    cx,
                );
            },
        )),
    );

    // The minus: remove the paint, and keep the open row on its paint.
    let remove_selector = format!("paint-{}-{}-remove", slot.slug(), index);
    let closing = state;
    element.child(small_button(remove_selector, "×").on_click(cx.listener(
        move |host, _, _, cx| {
            host.run_paint_action(
                PaintAction::Remove {
                    slot,
                    ids: ids.clone(),
                    index,
                },
                cx,
            );
            let mut state = closing.borrow_mut();
            state.removed(index);
            drop(state);
            cx.notify();
        },
    )))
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

/// A note under the rows.
fn note(text: &'static str) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text)
}

/// The engine's colour, as the panel draws it.
fn gpui_color(color: EngineColor) -> Hsla {
    let [r, g, b, a] = color.to_rgba8();
    rgba(u32::from_be_bytes([r, g, b, a])).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;
    use gpui::{
        point, size, Entity, IntoElement, Modifiers, Render, TestAppContext, VisualTestContext,
        Window,
    };

    /// A document with one rectangle painted with two fills.
    fn document_with_two_fills() -> (Document, NodeId) {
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
        doc.get_mut(id).expect("the layer").fills = vec![
            Paint::solid(EngineColor::from_rgb8_const(0x33, 0x66, 0x99)),
            Paint::solid(EngineColor::from_rgb8_const(0x99, 0x66, 0x33)),
        ];
        (doc, id)
    }

    // ── The rows ────────────────────────────────────────────────────────────

    #[test]
    fn a_row_flag_follows_its_row_when_the_list_changes() {
        let mut state = PaintsState::new();
        state.open = Some(2);
        state.removed(0);
        assert_eq!(state.open, Some(1), "the open row moves up");
        state.open = Some(1);
        state.removed(1);
        assert_eq!(state.open, None, "the open row went with its paint");
        state.open = Some(0);
        state.moved(0, 3);
        assert_eq!(state.open, Some(3), "the open row follows the move");

        let mut state = PaintsState::new();
        state.draft = Some(PaintDraft {
            index: 2,
            text: "50".to_owned(),
            select_all: true,
        });
        state.removed(0);
        assert_eq!(state.draft.as_ref().map(|draft| draft.index), Some(1));
        state.moved(1, 3);
        assert_eq!(state.draft.as_ref().map(|draft| draft.index), Some(3));
    }

    #[test]
    fn the_rows_are_the_list_topmost_first() {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        assert_eq!(model.state(), PaintListState::Paints);
        assert_eq!(model.rows.len(), 2, "one row per paint");
        assert_eq!(model.rows[0].index, 1, "the last paint is on top");
        assert_eq!(model.rows[1].index, 0);
        assert_eq!(model.rows[0].label, "996633");
    }

    #[test]
    fn a_row_reads_the_paints_own_fields() {
        let (mut doc, id) = document_with_two_fills();
        let mut paint = Paint::solid(EngineColor::from_rgb8_const(0x11, 0x22, 0x33));
        paint.opacity = 0.5;
        paint.visible = false;
        paint.blend = BlendMode::Multiply;
        paint.show_in_export = false;
        doc.get_mut(id).expect("the layer").fills = vec![paint];
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let row = &model.rows[0];
        assert_eq!(row.label, "112233");
        assert_eq!(
            row.color,
            Some(EngineColor::from_rgb8_const(0x11, 0x22, 0x33))
        );
        assert_eq!(row.opacity, 50.0, "the engine's fraction is a percentage");
        assert_eq!(row.blend, BlendMode::Multiply);
        assert!(!row.visible);
        assert!(!row.show_in_export);
    }

    #[test]
    fn a_paint_without_a_solid_colour_is_named_instead() {
        let (mut doc, id) = document_with_two_fills();
        doc.get_mut(id).expect("the layer").fills = vec![Paint::pattern(7)];
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        assert_eq!(model.rows[0].color, None);
        assert_eq!(model.rows[0].label, "Pattern");
    }

    #[test]
    fn a_selection_that_agrees_has_one_list() {
        let (mut doc, id) = document_with_two_fills();
        let page = doc.page_of(id).expect("the page");
        let other = doc
            .create(page, NodeKind::Rectangle, "Other", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(other).expect("the layer").fills =
            doc.node(id).expect("the layer").fills.clone();
        let model = PaintListModel::read(&doc, &[id, other], PaintSlot::Fill);
        assert_eq!(model.state(), PaintListState::Paints);
        assert_eq!(model.rows.len(), 2);
        assert!(!model.add_replaces());
    }

    #[test]
    fn a_selection_that_disagrees_reads_as_mixed() {
        let (mut doc, id) = document_with_two_fills();
        let page = doc.page_of(id).expect("the page");
        let other = doc
            .create(page, NodeKind::Rectangle, "Other", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(other).expect("the layer").fills =
            vec![Paint::solid(EngineColor::from_rgb8_const(0x00, 0x00, 0x00))];
        let model = PaintListModel::read(&doc, &[id, other], PaintSlot::Fill);
        assert_eq!(model.state(), PaintListState::Mixed);
        assert!(model.rows.is_empty(), "a disagreement shows no rows");
        assert!(
            model.add_replaces(),
            "the + replaces every layer's list so there is one list again"
        );
        assert_eq!(model.next_index(), 0);
    }

    #[test]
    fn an_empty_list_is_an_answer_and_not_a_disagreement() {
        let (mut doc, id) = document_with_two_fills();
        doc.get_mut(id).expect("the layer").fills = Vec::new();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        assert_eq!(model.state(), PaintListState::Empty);
        assert!(model.rows.is_empty());
        assert!(
            !model.add_replaces(),
            "the + adds to the empty list rather than replacing it"
        );
        assert_eq!(model.next_index(), 0);
    }

    #[test]
    fn no_layer_reads_as_unset() {
        let doc = Document::new("test");
        let model = PaintListModel::read(&doc, &[NodeId(9)], PaintSlot::Fill);
        assert_eq!(model.state(), PaintListState::Unset);
        assert!(model.rows.is_empty());
        assert!(model.add_replaces());
    }

    #[test]
    fn a_stale_id_is_skipped_rather_than_read_as_empty() {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id, NodeId(999)], PaintSlot::Fill);
        assert_eq!(
            model.state(),
            PaintListState::Paints,
            "a missing layer is not a disagreement"
        );
        assert_eq!(model.rows.len(), 2);
    }

    #[test]
    fn the_stroke_slot_reads_the_stroke_list() {
        let (mut doc, id) = document_with_two_fills();
        doc.get_mut(id).expect("the layer").strokes =
            vec![Paint::solid(EngineColor::from_rgb8_const(0xAA, 0xBB, 0xCC))];
        let fills = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let strokes = PaintListModel::read(&doc, &[id], PaintSlot::Stroke);
        assert_eq!(fills.rows.len(), 2);
        assert_eq!(strokes.rows.len(), 1);
        assert_eq!(strokes.rows[0].label, "AABBCC");
    }

    // ── The commands ────────────────────────────────────────────────────────

    #[test]
    fn adding_a_paint_names_the_engines_command() {
        let (command, params) = PaintAction::Add {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(3)],
            replace: false,
        }
        .command();
        assert_eq!(command, "fill.add");
        assert_eq!(params["ids"], serde_json::json!([3]));
        assert!(
            params.get("replace").is_none(),
            "an added paint keeps the list"
        );

        let (command, params) = PaintAction::Add {
            slot: PaintSlot::Stroke,
            ids: vec![NodeId(3)],
            replace: true,
        }
        .command();
        assert_eq!(command, "stroke.add");
        assert_eq!(params["replace"], serde_json::json!(true));
    }

    #[test]
    fn removing_and_moving_name_their_command_and_indices() {
        let (command, params) = PaintAction::Remove {
            slot: PaintSlot::Stroke,
            ids: vec![NodeId(1)],
            index: 2,
        }
        .command();
        assert_eq!(command, "stroke.remove");
        assert_eq!(params["index"], serde_json::json!(2));

        let (command, params) = PaintAction::Move {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(1)],
            from: 0,
            to: 3,
        }
        .command();
        assert_eq!(command, "fill.move");
        assert_eq!(params["from"], serde_json::json!(0));
        assert_eq!(params["to"], serde_json::json!(3));
    }

    #[test]
    fn setting_a_colour_sends_the_engines_hex() {
        let (command, params) = PaintAction::SetColor {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(1)],
            index: 0,
            color: EngineColor::from_rgb8_const(0x33, 0x66, 0x99),
        }
        .command();
        assert_eq!(command, "fill.set");
        assert_eq!(params["index"], serde_json::json!(0));
        assert_eq!(params["color"], serde_json::json!("#336699"));

        let (_, params) = PaintAction::SetColor {
            slot: PaintSlot::Stroke,
            ids: vec![NodeId(1)],
            index: 1,
            color: EngineColor::new(1.0, 0.0, 0.0, 0.5),
        }
        .command();
        assert_eq!(
            params["color"],
            serde_json::json!("#FF000080"),
            "an alpha is the engine's #RRGGBBAA"
        );
    }

    #[test]
    fn the_opacity_field_is_a_percentage_and_the_engine_takes_a_fraction() {
        let (_, params) = PaintAction::SetOpacity {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(1)],
            index: 0,
            opacity: 50.0,
        }
        .command();
        assert_eq!(params["opacity"], serde_json::json!(0.5));

        let (_, params) = PaintAction::SetOpacity {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(1)],
            index: 0,
            opacity: 150.0,
        }
        .command();
        assert_eq!(params["opacity"], serde_json::json!(1.0), "clamped");
    }

    #[test]
    fn visibility_and_export_are_booleans_on_the_set_command() {
        let (command, params) = PaintAction::SetVisible {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(1)],
            index: 2,
            visible: false,
        }
        .command();
        assert_eq!(command, "fill.set");
        assert_eq!(params["visible"], serde_json::json!(false));

        let (command, params) = PaintAction::SetExport {
            ids: vec![NodeId(1)],
            index: 0,
            show_in_export: false,
        }
        .command();
        assert_eq!(command, "fill.set", "only a fill carries an export setting");
        assert_eq!(params["showInExport"], serde_json::json!(false));
    }

    #[test]
    fn a_blend_mode_is_sent_by_its_label_and_read_back() {
        for blend in BlendMode::ALL {
            let (command, params) = PaintAction::SetBlend {
                slot: PaintSlot::Fill,
                ids: vec![NodeId(1)],
                index: 0,
                blend,
            }
            .command();
            assert_eq!(command, "fill.set");
            let label = params["blend"].as_str().expect("a label");
            assert_eq!(
                BlendMode::from_name(label),
                Some(blend),
                "the engine reads back the label the panel sends"
            );
        }
    }

    // ── The engine accepts them ────────────────────────────────────────────

    #[test]
    fn the_engine_adds_moves_and_removes_the_paint() {
        let (doc, id) = document_with_two_fills();
        let mut session = figcraft_engine::Session::with_document(doc);
        let ids = vec![id];

        let (command, params) = PaintAction::Add {
            slot: PaintSlot::Fill,
            ids: ids.clone(),
            replace: false,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine adds a fill");
        let added = session
            .doc()
            .expect("a document")
            .node(id)
            .expect("the layer")
            .fills[2]
            .kind
            .clone();
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .fills
                .len(),
            3
        );

        let (command, params) = PaintAction::Move {
            slot: PaintSlot::Fill,
            ids: ids.clone(),
            from: 2,
            to: 0,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine moves the fill");
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .fills[0]
                .kind,
            added,
            "the moved paint is the one that was on top"
        );

        let (command, params) = PaintAction::Remove {
            slot: PaintSlot::Fill,
            ids,
            index: 0,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine removes the fill");
        assert_eq!(
            session
                .doc()
                .expect("a document")
                .node(id)
                .expect("the layer")
                .fills
                .len(),
            2
        );
    }

    #[test]
    fn the_engine_sets_the_colour_opacity_and_visibility() {
        let (doc, id) = document_with_two_fills();
        let mut session = figcraft_engine::Session::with_document(doc);
        let ids = vec![id];

        let (command, params) = PaintAction::SetColor {
            slot: PaintSlot::Fill,
            ids: ids.clone(),
            index: 0,
            color: EngineColor::from_rgb8_const(0x11, 0x22, 0x33),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine sets the colour");
        let (command, params) = PaintAction::SetOpacity {
            slot: PaintSlot::Fill,
            ids: ids.clone(),
            index: 0,
            opacity: 50.0,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine sets the opacity");
        let (command, params) = PaintAction::SetVisible {
            slot: PaintSlot::Fill,
            ids,
            index: 0,
            visible: false,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the engine hides the fill");

        let node = session
            .doc()
            .expect("a document")
            .node(id)
            .expect("the layer");
        let paint = &node.fills[0];
        assert_eq!(
            paint.solid_color().map(|c| c.to_hex()).as_deref(),
            Some("112233")
        );
        assert!((paint.opacity - 0.5).abs() < 0.01, "{}", paint.opacity);
        assert!(!paint.visible);
    }

    // ── Where an index goes ────────────────────────────────────────────────

    #[test]
    fn moving_an_item_shifts_the_ones_between() {
        // Moving 0 to 3: the items after it move down one.
        assert_eq!(moved_index(1, 0, 3), 0);
        assert_eq!(moved_index(2, 0, 3), 1);
        assert_eq!(moved_index(3, 0, 3), 2);
        assert_eq!(moved_index(0, 0, 3), 3);
        // Moving 3 to 0: the items before it move up one.
        assert_eq!(moved_index(0, 3, 0), 1);
        assert_eq!(moved_index(2, 3, 0), 3);
        assert_eq!(moved_index(3, 3, 0), 0);
        // Outside the range: unchanged.
        assert_eq!(moved_index(4, 0, 3), 4);
    }

    #[test]
    fn removing_an_item_closes_the_gap() {
        assert_eq!(removed_index(0, 1), Some(0));
        assert_eq!(removed_index(1, 1), None, "the removed row has no index");
        assert_eq!(removed_index(2, 1), Some(1));
    }

    // ── The state ──────────────────────────────────────────────────────────

    #[test]
    fn a_row_toggles_open_and_closed() {
        let mut state = PaintsState::new();
        state.toggle(1);
        assert_eq!(state.open, Some(1));
        state.toggle(2);
        assert_eq!(state.open, Some(2), "one row at a time");
        state.toggle(2);
        assert_eq!(state.open, None);
    }

    #[test]
    fn a_typed_opacity_is_one_change() {
        let mut state = PaintsState::new();
        state.begin_opacity(1, 50.0);
        assert_eq!(
            state.draft.as_ref().map(|draft| draft.text.as_str()),
            Some("50"),
            "the field starts on the paint's own value, selected"
        );
        // The first key replaces the selection.
        state.handle_key("7", PaintSlot::Fill, &[NodeId(1)]);
        state.handle_key("5", PaintSlot::Fill, &[NodeId(1)]);
        assert_eq!(
            state.draft.as_ref().map(|draft| draft.text.as_str()),
            Some("75")
        );
        let action = state
            .handle_key("enter", PaintSlot::Fill, &[NodeId(1)])
            .expect("Enter commits the number");
        match action {
            PaintAction::SetOpacity {
                index,
                opacity,
                ids,
                ..
            } => {
                assert_eq!(index, 1);
                assert_eq!(opacity, 75.0);
                assert_eq!(ids, vec![NodeId(1)]);
            }
            other => panic!("unexpected action: {other:?}"),
        }
        assert!(state.draft.is_none(), "the draft is done");
    }

    #[test]
    fn escape_abandons_the_opacity_without_a_change() {
        let mut state = PaintsState::new();
        state.begin_opacity(0, 100.0);
        assert_eq!(
            state.handle_key("escape", PaintSlot::Fill, &[NodeId(1)]),
            None
        );
        assert!(state.draft.is_none());
        assert!(!state.is_busy());
    }

    #[test]
    fn a_field_that_is_not_a_number_commits_nothing() {
        let mut state = PaintsState::new();
        state.begin_opacity(0, 100.0);
        state.handle_key("-", PaintSlot::Fill, &[NodeId(1)]);
        state.handle_key("x", PaintSlot::Fill, &[NodeId(1)]);
        assert_eq!(
            state.handle_key("enter", PaintSlot::Fill, &[NodeId(1)]),
            None
        );
    }

    // ── The panel, in a real window ────────────────────────────────────────

    /// A host that records what the panel asked for.
    struct TestHost {
        model: PaintListModel,
        state: Rc<RefCell<PaintsState>>,
        commands: Vec<(String, JsonValue)>,
        pickers: Vec<PaintSlot>,
        highlighted: Vec<(PaintSlot, usize)>,
    }

    impl TestHost {
        fn new(model: PaintListModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(PaintsState::new())),
                commands: Vec::new(),
                pickers: Vec::new(),
                highlighted: Vec::new(),
            }
        }
    }

    impl PaintsHost for TestHost {
        fn run_paint_action(&mut self, action: PaintAction, cx: &mut Context<Self>) {
            self.commands.push(action.command());
            cx.notify();
        }

        fn toggle_paint_picker(&mut self, slot: PaintSlot, cx: &mut Context<Self>) {
            self.pickers.push(slot);
            cx.notify();
        }

        fn highlight_paint(
            &mut self,
            slot: PaintSlot,
            index: usize,
            _ids: &[NodeId],
            cx: &mut Context<Self>,
        ) {
            self.highlighted.push((slot, index));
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
        model: PaintListModel,
    ) -> (Entity<TestHost>, &mut VisualTestContext) {
        let (host, window) = crate::engine::ui::test_window(cx, move |_, _| TestHost::new(model));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(280.0), px(400.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        (host, window)
    }

    #[gpui::test]
    fn the_paints_panel_lays_out_its_rows(cx: &mut TestAppContext) {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let (_host, window) = draw_panel(cx, model);
        for selector in [
            "paints-fill-add",
            "paint-fill-0-swatch",
            "paint-fill-1-swatch",
            "paint-fill-0-opacity",
            "paint-fill-0-visibility",
            "paint-fill-0-remove",
        ] {
            assert!(
                window.debug_bounds(selector).is_some(),
                "{selector} is laid out"
            );
        }
    }

    #[gpui::test]
    fn a_mixed_selection_draws_the_note_and_no_rows(cx: &mut TestAppContext) {
        let (mut doc, id) = document_with_two_fills();
        let page = doc.page_of(id).expect("the page");
        let other = doc
            .create(page, NodeKind::Rectangle, "Other", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(other).expect("the layer").fills =
            vec![Paint::solid(EngineColor::from_rgb8_const(0x00, 0x00, 0x00))];
        let model = PaintListModel::read(&doc, &[id, other], PaintSlot::Fill);
        let (_host, window) = draw_panel(cx, model);
        assert!(window.debug_bounds("paints-fill-add").is_some());
        assert!(
            window.debug_bounds("paint-fill-0-swatch").is_none(),
            "a disagreement shows no rows"
        );
    }

    #[gpui::test]
    fn clicking_add_runs_the_add_command_and_opens_the_picker(cx: &mut TestAppContext) {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let (host, window) = draw_panel(cx, model);
        let add = window
            .debug_bounds("paints-fill-add")
            .expect("the add button is laid out");
        window.simulate_click(add.center(), Modifiers::none());
        window.run_until_parked();
        let (commands, pickers, open) = window.update(|_, cx| {
            host.read_with(cx, |host, _| {
                (
                    host.commands.clone(),
                    host.pickers.clone(),
                    host.state.borrow().open,
                )
            })
        });
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "fill.add");
        assert_eq!(pickers, vec![PaintSlot::Fill]);
        assert_eq!(open, Some(2), "the new paint is on top and open");
    }

    #[gpui::test]
    fn clicking_the_eye_hides_the_paint(cx: &mut TestAppContext) {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let (host, window) = draw_panel(cx, model);
        let eye = window
            .debug_bounds("paint-fill-1-visibility")
            .expect("the eye is laid out");
        window.simulate_click(eye.center(), Modifiers::none());
        window.run_until_parked();
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "fill.set");
        assert_eq!(commands[0].1["index"], serde_json::json!(1));
        assert_eq!(commands[0].1["visible"], serde_json::json!(false));
    }

    #[gpui::test]
    fn clicking_remove_runs_the_remove_command(cx: &mut TestAppContext) {
        let (doc, id) = document_with_two_fills();
        let model = PaintListModel::read(&doc, &[id], PaintSlot::Fill);
        let (host, window) = draw_panel(cx, model);
        let remove = window
            .debug_bounds("paint-fill-0-remove")
            .expect("the remove button is laid out");
        window.simulate_click(remove.center(), Modifiers::none());
        window.run_until_parked();
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        assert_eq!(commands.len(), 1);
        assert_eq!(commands[0].0, "fill.remove");
        assert_eq!(commands[0].1["index"], serde_json::json!(0));
    }
}
