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
use serde_json::{Map, Value as JsonValue};

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;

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
