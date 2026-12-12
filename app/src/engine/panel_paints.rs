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
use gpui::{Context, Hsla, SharedString, div, prelude::*, px, rgb, rgba};
use serde_json::{Map, Value as JsonValue};
use std::cell::RefCell;
use std::rc::Rc;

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
    pub fn paints<'a>(self, node: &'a Node) -> &'a [Paint] {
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
// Where an index goes
// ═══════════════════════════════════════════════════════════════════════════

/// Where a list index ends up when the item at `from` moves to `to`.
///
/// The engine moves an item by removing it and inserting it at `to`, so the
/// items between the two indices shift one towards the hole.
pub fn moved_index(index: usize, from: usize, to: usize) -> usize {
    if index == from {
        to
    } else if from < index && index <= to {
        index - 1
    } else if to <= index && index < from {
        index + 1
    } else {
        index
    }
}

/// Where a list index ends up when the item at `removed` is removed.
///
/// `None` when the index is the item removed: it has no row any more.
pub fn removed_index(index: usize, removed: usize) -> Option<usize> {
    if index == removed {
        None
    } else if index > removed {
        Some(index - 1)
    } else {
        Some(index)
    }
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
                .text_color(rgb(theme::TEXT_SECONDARY))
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
    let drafting = state
        .borrow()
        .draft
        .as_ref()
        .filter(|draft| draft.index == index)
        .map(|draft| draft.text.clone());
    let opacity_text = drafting.unwrap_or_else(|| format!("{}%", row.opacity));

    let mut element = div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(28.0))
        .id(SharedString::from(format!(
            "paint-{}-{}",
            slot.slug(),
            index
        )));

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
            .border_color(rgb(theme::BORDER))
            .bg(swatch.unwrap_or_else(|| rgb(theme::SURFACE_RAISED).into()))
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
            .text_color(rgb(theme::TEXT))
            .child(row.label.clone()),
    );

    // The opacity, in per cent: a click starts typing a new one.
    let opacity_selector = format!("paint-{}-{}-opacity", slot.slug(), index);
    let editing = state.clone();
    element = element.child(
        div()
            .id(SharedString::from(opacity_selector.clone()))
            .debug_selector(move || opacity_selector.clone())
            .w(px(44.0))
            .px(px(5.0))
            .py(px(3.0))
            .rounded_sm()
            .bg(rgb(theme::WINDOW))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::TEXT_SECONDARY))
            .cursor_text()
            .child(opacity_text)
            .on_click(cx.listener(move |_host, _, _, cx| {
                editing.borrow_mut().begin_opacity(index, opacity);
                cx.notify();
            })),
    );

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
            if state.open == Some(index) {
                state.close();
            } else {
                state.open = state.open.and_then(|open| removed_index(open, index));
            }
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
        .text_color(rgb(theme::TEXT_MUTED))
        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
        .cursor_pointer()
        .child(glyph)
}

/// A note under the rows.
fn note(text: &'static str) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text)
}

/// The engine's colour, as the panel draws it.
fn gpui_color(color: EngineColor) -> Hsla {
    let [r, g, b, a] = color.to_rgba8();
    rgba(u32::from_be_bytes([r, g, b, a])).into()
}
