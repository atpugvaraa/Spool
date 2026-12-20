//! The Variables section: figcraft's variables editor, ported to GPUI.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`VariablesModel`] reads the engine's [`Document`] and turns
//!    the document's variable collections, their modes and their variables, and
//!    the selected layers' variable bindings and modes, into what the panel
//!    shows. [`VariablesAction`] turns a change into the engine's own command.
//! 2. **The panel.** [`variables_section`] draws that model and asks the engine
//!    for the changes the user makes.
//!
//! # The reference
//!
//! figcraft's variables editor — `crates/ui-egui/src/variables_panel.rs` — is
//! the specification. Its collections, its variables, its modes, its rows, its
//! labels, its actions, its empty state and its enable/disable behaviour are
//! mirrored here. The engine's own model is the arbiter:
//! [`figcraft_doc::Collection`], [`figcraft_doc::Variable`] and
//! [`figcraft_doc::VariableValue`] say what a variable is, and the engine's
//! commands say what a change is.
//!
//! # The source boundary
//!
//! **Spool's source can express a variable.** A variable is an Owner B fact —
//! the design-tool fact HTML and CSS cannot state — and `lamine.yaml` v2 has
//! the place for it:
//!
//! | what | where in `lamine.yaml` |
//! |---|---|
//! | a variable | the document-level `variables:` list |
//! | a collection and its modes | the document-level `collections:` list |
//! | a layer's binding | the node record's `bound:` map (`fills/0/color` → id) |
//! | a layer's mode for a collection | the node record's `var_modes:` map |
//!
//! The compile path reads all four into the engine's document
//! (`spool_source::reader`), so a project that carries them opens with its
//! variables, its modes and its bindings intact.
//!
//! **The save path does not write them back yet.** It writes the editor's own
//! version 1 metadata, which has no variables section, and it leaves a version 2
//! file alone rather than re-encoding it. So a variable made or edited here
//! stays in the editor's document. That is said where the change is made, rather
//! than left for the user to find out by saving — the same note the Styles
//! section carries for shared styles.
//!
//! # Where this differs from figcraft, and why
//!
//! - **One column, not a window.** figcraft opens the editor as an 880×480
//!   window with a sidebar and a table. Spool's Inspector is a narrow column of
//!   sections, so the collections are a list at the top and the table follows.
//! - **The value cell names its mode.** figcraft's table has one column per
//!   mode; a narrow column cannot hold columns, so each value says which mode
//!   it is the value in. The modes themselves are a strip above the variables,
//!   where the header row's mode names were.
//! - **The layers' own variables are here too.** figcraft keeps the bindings in
//!   its right panel and the editor is document-only. Spool's Inspector is about
//!   the selected layers, so the section also shows what the selection binds
//!   and which mode it is in — with the Inspector's three states, folded per
//!   property.
//! - **The edit button is always shown.** figcraft reveals it on hover; a
//!   hover-only control cannot be reached without a pointer.
//! - **A typed field commits on Enter.** figcraft commits a typed name and
//!   description when the browser closes; Spool's Inspector commits every typed
//!   field on Enter and abandons it on Escape, like every other field.
//!
//! # Commands, not mutations
//!
//! Every change leaves through the engine's command surface:
//! `variable.createCollection`, `variable.renameCollection`,
//! `variable.deleteCollection`, `variable.addMode`, `variable.renameMode`,
//! `variable.removeMode`, `variable.moveMode`, `variable.create`,
//! `variable.set`, `variable.update`, `variable.duplicate`, `variable.delete`,
//! `variable.resetOverride`, `variable.bind`, `variable.setMode` and
//! `command.batch` for a group's rename and delete. Nothing here writes to a
//! [`Document`] directly, so an edit made from this panel, from the CLI and
//! from an agent are the same edit and land in the same history.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use figcraft_doc::color::Color;
use figcraft_doc::proto::Easing;
use figcraft_doc::{Document, Node, NodeId, Variable, VariableType, VariableValue};
use figcraft_engine::cmd::variables::{tidy_name, NAME_MAX};

use super::panel_colorpicker::ColorTarget;
use gpui::{
    canvas, div, prelude::*, px, rgb, rgba, AnyElement, Context, Div, FocusHandle, SharedString,
    Subscription, Window,
};
use serde_json::{json, Value};

use super::panel_list_drag::{
    drop_slot, insertion_line, InsertionLine, ListDrag, ListMove, ListOrder, Pointer, PointerState,
    RowExtent,
};
use super::widget_combo_menu::ComboMenu;
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// The word for a property the selected layers disagree about.
///
/// The Inspector's own word, and figcraft's: a value and a nothing would leave
/// a panel free to invent a third thing at every row that faced a
/// disagreement.
pub const MIXED: &str = "Mixed";

/// The word for a property nobody has set.
///
/// figcraft's word, not Spool's: a property that is not there is "Not set",
/// which says that there is nothing to read rather than that the answer is
/// zero.
pub const NOT_SET: &str = "Not set";

/// The word for a layer that follows its parent for a collection's mode.
///
/// The engine's own word (`variable.setMode {mode: null}` is Auto), and the
/// Inspector's: the gap is made up by the parent, so the row says so rather
/// than saying nothing is set.
pub const AUTO: &str = "Auto";

/// figcraft's own sentence, word for word, for a document with no collections.
///
/// The variables editor explains itself here rather than showing an empty
/// table: a panel that only said "no variables" would not say what a variable
/// is for.
pub const NO_COLLECTIONS: &str = "Variables store reusable values (colours, numbers, strings, \
                                  booleans) with modes such as Light and Dark.";

/// figcraft's own words, word for word, for a search that finds nothing.
pub const NO_MATCHING_VARIABLES: &str = "No matching variables";

/// What the save path does with a variable today.
///
/// The metadata can carry one — `lamine.yaml` has a `variables:` list, a
/// `collections:` list and a `bound:` map on every node record — and the
/// compile path reads all of them. The save path does not write them back: it
/// writes the editor's own version 1 metadata, and it leaves a version 2 file
/// alone rather than re-encoding it. Said where the change is made, rather
/// than left for the user to find out by saving.
const SAVE_PATH_NOTE: &str =
    "Variables are not written back to lamine.yaml yet, so a variable made or edited here stays \
     in the editor's document.";

/// The word for a variable that is not there any more.
///
/// figcraft's word: a binding to a variable that has gone is not "Not set" —
/// the layer does bind to something, and that something cannot be found.
pub const MISSING_VARIABLE: &str = "Missing variable";

/// The variable types, in the order figcraft offers them.
///
/// The engine's own four, in the engine's own order: colour, number, string,
/// boolean.
pub const VARIABLE_TYPES: [VariableType; 4] = [
    VariableType::Color,
    VariableType::Number,
    VariableType::String,
    VariableType::Boolean,
];

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One mode of a collection.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableMode {
    /// The engine's id for the mode.
    pub id: String,
    /// The mode's name: "Light", "Dark".
    pub name: String,
}

/// One variable.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableEntry {
    /// The engine's id for the variable.
    pub id: String,
    /// The variable's name, groups and all: "color/brand/blue".
    pub name: String,
    /// The collection the variable is in.
    pub collection: String,
    /// What the variable holds.
    pub kind: VariableType,
    /// The variable's value in each mode of its collection, by the mode's id.
    ///
    /// The engine's own value, so the panel cannot spell a value the engine
    /// does not have.
    pub values: BTreeMap<String, VariableValue>,
    /// The value each mode resolves to, following an alias.
    ///
    /// The engine's own resolution: an alias points at another variable, and
    /// the value the layer shows is the one that variable holds.
    pub resolved: BTreeMap<String, VariableValue>,
    /// The variable's description.
    pub description: String,
    /// The properties pickers offer the variable for.
    ///
    /// `None` is every supported property, an empty list is none of them.
    pub scopes: Option<Vec<String>>,
    /// Whether the variable is left out when the file is published.
    pub hidden_from_publishing: bool,
    /// The variable it inherits, in an extended collection.
    pub extends: Option<String>,
    /// The modes whose value it overrides.
    pub overrides: BTreeSet<String>,
    /// The name code uses for the variable per platform.
    pub code_syntax: BTreeMap<String, String>,
}

impl VariableEntry {
    /// The last part of the variable's name ("color/brand/blue" → "blue").
    ///
    /// The short name, the way figcraft's table shows it under its group's
    /// header.
    pub fn leaf(&self) -> &str {
        self.name.rsplit('/').next().unwrap_or(&self.name)
    }

    /// The group the variable is in ("color/brand/blue" → "color/brand").
    pub fn group(&self) -> &str {
        group_of(&self.name)
    }

    /// The variable's value in one mode, if it has one.
    pub fn value_in(&self, mode: &str) -> Option<&VariableValue> {
        self.values.get(mode)
    }

    /// Whether the variable inherits another one.
    ///
    /// An inherited variable is named and deleted in the collection it
    /// extends, so the panel does not offer to do either.
    pub fn inherited(&self) -> bool {
        self.extends.is_some()
    }

    /// Whether the variable overrides the inherited value in one mode.
    pub fn overridden(&self, mode: &str) -> bool {
        self.overrides.contains(mode)
    }
}

/// One collection.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableCollection {
    /// The engine's id for the collection.
    pub id: String,
    /// The collection's name.
    pub name: String,
    /// The collection's modes, in the engine's order. The first is the default.
    pub modes: Vec<VariableMode>,
    /// The collection it extends, by name.
    pub extends: Option<String>,
    /// The collection's variables, in the engine's order.
    pub variables: Vec<VariableEntry>,
}

impl VariableCollection {
    /// The collection's default mode: the first one.
    pub fn default_mode(&self) -> Option<&VariableMode> {
        self.modes.first()
    }

    /// The mode with this id.
    pub fn mode(&self, id: &str) -> Option<&VariableMode> {
        self.modes.iter().find(|mode| mode.id == id)
    }

    /// Whether the collection's modes can be changed here.
    ///
    /// An extended collection has the modes of the collection it extends, and
    /// the engine refuses a mode edit on one.
    pub fn modes_editable(&self) -> bool {
        self.extends.is_none()
    }
}

/// One group of variables: a name's path.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableGroup {
    /// The group's path: "color/brand".
    pub path: String,
    /// The group's label, as the panel shows it: the last part of the path.
    pub label: String,
    /// How deep the group sits, for the indent.
    pub depth: usize,
    /// How many variables are in the group.
    pub count: usize,
}

/// How a table row was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickMode {
    /// Nothing held: only this row.
    Plain,
    /// Shift: the rows from the anchor to this one, in place of the selection.
    Range,
    /// Shift with Cmd/Ctrl: the same range, added to the selection.
    RangeAdd,
    /// Cmd/Ctrl: this row on or off.
    Toggle,
}

impl ClickMode {
    /// The mode of a click with `modifiers`.
    pub fn of(modifiers: gpui::Modifiers) -> Self {
        let command = modifiers.platform || modifiers.control;
        match (modifiers.shift, command) {
            (true, true) => Self::RangeAdd,
            (true, false) => Self::Range,
            (false, true) => Self::Toggle,
            (false, false) => Self::Plain,
        }
    }
}

/// The order the variable table is in within its groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sort {
    /// The mode ordered by; `None` orders by name.
    pub mode: Option<String>,
    /// The other way round.
    pub descending: bool,
}

impl Sort {
    /// The sort a header click sets: that column, ascending, or reversed when it
    /// already is the sort - the reference's `Sort::clicked`.
    pub fn clicked(sort: Option<&Sort>, mode: Option<&str>) -> Sort {
        Sort {
            mode: mode.map(str::to_owned),
            descending: sort.is_some_and(|sort| sort.mode.as_deref() == mode && !sort.descending),
        }
    }

    /// By name, A to Z.
    pub const NAME: Sort = Sort {
        mode: None,
        descending: false,
    };

    /// The word the control shows, naming the mode from `collection`.
    pub fn label(&self, collection: &VariableCollection) -> String {
        let name = match &self.mode {
            None => "Name".to_owned(),
            Some(mode) => collection
                .mode(mode)
                .map(|mode| mode.name.clone())
                .unwrap_or_else(|| mode.clone()),
        };
        if self.descending {
            format!("{name} ↓")
        } else {
            format!("{name} ↑")
        }
    }

    /// The same order the other way round.
    pub fn reversed(&self) -> Sort {
        Sort {
            mode: self.mode.clone(),
            descending: !self.descending,
        }
    }
}

/// How two values (resolved, in one mode) order: by type as the create menu lists them, then
/// numbers by value, text naturally, false before true and colours by hex code; a value that
/// doesn't resolve comes after the rest.
pub fn value_cmp(a: Option<&VariableValue>, b: Option<&VariableValue>) -> std::cmp::Ordering {
    let rank = |value: Option<&VariableValue>| match value {
        Some(VariableValue::Color(_)) => 0,
        Some(VariableValue::Number(_)) => 1,
        Some(VariableValue::String(_)) => 2,
        Some(VariableValue::Boolean(_)) => 3,
        _ => 4,
    };
    match (a, b) {
        (Some(VariableValue::Number(x)), Some(VariableValue::Number(y))) => x.total_cmp(y),
        (Some(VariableValue::String(x)), Some(VariableValue::String(y))) => natural_cmp(x, y),
        (Some(VariableValue::Boolean(x)), Some(VariableValue::Boolean(y))) => x.cmp(y),
        (Some(VariableValue::Color(x)), Some(VariableValue::Color(y))) => {
            x.to_hex().cmp(&y.to_hex())
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

/// Text order with digit runs read as numbers: "a2" comes before "a10".
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut a, mut b) = (a, b);
    loop {
        // The run without its leading zeros: its length and its text decide
        // which number it is, however long it is. A nested function, so the
        // run's lifetime is the text's.
        fn digits(text: &str) -> (usize, &str) {
            let end = text
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(text.len());
            (end, text[..end].trim_start_matches('0'))
        }
        let number = |text: &str| text.starts_with(|c: char| c.is_ascii_digit());
        if number(a) && number(b) {
            let ((end_a, a_run), (end_b, b_run)) = (digits(a), digits(b));
            // A longer run is a larger number; equal lengths compare as text.
            // This never overflows, where parsing to u128 did.
            let order = a_run.len().cmp(&b_run.len()).then_with(|| a_run.cmp(b_run));
            if order != std::cmp::Ordering::Equal {
                return order;
            }
            a = &a[end_a..];
            b = &b[end_b..];
        } else {
            let (a_char, b_char) = (a.chars().next(), b.chars().next());
            match (a_char, b_char) {
                (Some(a_char), Some(b_char)) if a_char == b_char => {
                    a = &a[a_char.len_utf8()..];
                    b = &b[b_char.len_utf8()..];
                }
                (a_char, b_char) => return a_char.cmp(&b_char),
            }
        }
    }
}

/// The mode a collection is set to on the selection.
#[derive(Clone, Debug, PartialEq)]
pub enum ModeChoice {
    /// The layer follows its parent.
    Auto,
    /// The layer is set to this mode.
    Mode(String),
}

impl ModeChoice {
    /// The mode's name, as the panel shows it.
    pub fn label(&self, model: &VariablesModel) -> String {
        match self {
            Self::Auto => AUTO.to_owned(),
            Self::Mode(id) => model.mode_name(id).unwrap_or_else(|| id.clone()),
        }
    }
}

/// One field the selection binds a variable to.
#[derive(Clone, Debug, PartialEq)]
pub struct BoundVariable {
    /// The engine's own field name: "fills/0/color", "width".
    pub field: String,
    /// The variable bound to it, across the selection.
    pub value: Fold<String>,
}

/// The mode one collection is set to on the selection.
#[derive(Clone, Debug, PartialEq)]
pub struct CollectionMode {
    /// The collection's id.
    pub collection: String,
    /// The mode the selection is in, across the selection.
    pub value: Fold<ModeChoice>,
}

/// One field a variable can be bound to.
#[derive(Clone, Debug, PartialEq)]
pub struct BindableField {
    /// The engine's own field name.
    pub field: String,
    /// The kinds of variable the field takes, by the engine's own rules.
    pub kinds: Vec<VariableType>,
}

impl BindableField {
    /// Whether a variable of this kind can be bound to the field.
    pub fn takes(&self, kind: VariableType) -> bool {
        self.kinds.contains(&kind)
    }
}

/// What the Variables section shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariablesModel {
    /// The layers the model was read for.
    pub ids: Vec<NodeId>,
    /// The document's own collections, in the engine's order.
    pub collections: Vec<VariableCollection>,
    /// The fields the selection binds, and what it binds them to.
    pub bindings: Vec<BoundVariable>,
    /// The mode each collection is set to on the selection.
    pub modes: Vec<CollectionMode>,
    /// The fields a variable can be bound to on the selection.
    pub fields: Vec<BindableField>,
    /// The document's variables themselves: what the engine's alias check reads.
    pub variables: figcraft_doc::Variables,
}

impl VariablesModel {
    /// The collections, the variables and the selected layers' own variables.
    ///
    /// A layer the document does not hold is skipped rather than shown as an
    /// empty one, and a selection with nothing selected binds nothing.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Self {
        let nodes: Vec<&Node> = selection.iter().filter_map(|id| doc.node(*id)).collect();
        let collections = read_collections(doc);
        let bindings = read_bindings(&nodes);
        let modes = read_modes(&collections, &nodes);
        let fields = read_fields(doc, &nodes);
        Self {
            ids: selection.to_vec(),
            collections,
            bindings,
            modes,
            fields,
            variables: doc.variables.clone(),
        }
    }

    /// One collection, by its id.
    pub fn collection(&self, id: &str) -> Option<&VariableCollection> {
        self.collections
            .iter()
            .find(|collection| collection.id == id)
    }

    /// One variable, by its id.
    pub fn variable(&self, id: &str) -> Option<&VariableEntry> {
        self.collections
            .iter()
            .flat_map(|collection| collection.variables.iter())
            .find(|variable| variable.id == id)
    }

    /// A mode's name, by its id.
    pub fn mode_name(&self, id: &str) -> Option<String> {
        self.collections
            .iter()
            .flat_map(|collection| collection.modes.iter())
            .find(|mode| mode.id == id)
            .map(|mode| mode.name.clone())
    }

    /// The binding on one field, if the selection has one.
    pub fn binding(&self, field: &str) -> Option<&BoundVariable> {
        self.bindings.iter().find(|binding| binding.field == field)
    }

    /// The mode one collection is set to on the selection.
    pub fn collection_mode(&self, collection: &str) -> Option<&CollectionMode> {
        self.modes.iter().find(|mode| mode.collection == collection)
    }

    /// Whether every one of `ids` is hidden from publishing: `Some(true)` all, `Some(false)`
    /// none, `None` mixed.
    pub fn bulk_hidden(&self, ids: &[String]) -> Option<bool> {
        let mut values = ids
            .iter()
            .filter_map(|id| self.variable(id))
            .map(|variable| variable.hidden_from_publishing);
        let first = values.next()?;
        values.all(|value| value == first).then_some(first)
    }

    /// Whether every one of `ids` has `scope`: `Some(true)` all, `Some(false)` none, `None`
    /// mixed. A variable with no scope list supports every property of its kind.
    pub fn bulk_scope(&self, ids: &[String], scope: &str) -> Option<bool> {
        let has = |variable: &VariableEntry| match &variable.scopes {
            None => figcraft_doc::scopes_for(variable.kind)
                .iter()
                .any(|(id, _)| *id == scope),
            Some(list) => list.iter().any(|id| id == scope),
        };
        let mut values = ids.iter().filter_map(|id| self.variable(id)).map(has);
        let first = values.next()?;
        values.all(|value| value == first).then_some(first)
    }

    /// The batch that hides or shows `ids`: one undo step.
    pub fn hidden_steps(ids: &[String], hidden: bool) -> Vec<(String, Value)> {
        ids.iter()
            .map(|id| {
                (
                    "variable.update".to_owned(),
                    json!({ "variable": id, "hiddenFromPublishing": hidden }),
                )
            })
            .collect()
    }

    /// The batch that adds (`on`) or removes `scope` for `ids`: one undo step.
    pub fn scope_toggle_steps(
        &self,
        ids: &[String],
        scope: &str,
        on: bool,
    ) -> Vec<(String, Value)> {
        ids.iter()
            .filter_map(|id| {
                let variable = self.variable(id)?;
                let mut list: Vec<String> = variable.scopes.clone().unwrap_or_else(|| {
                    figcraft_doc::scopes_for(variable.kind)
                        .iter()
                        .map(|(id, _)| (*id).to_owned())
                        .collect()
                });
                if on {
                    if !list.iter().any(|id| id == scope) {
                        list.push(scope.to_owned());
                    }
                } else {
                    list.retain(|id| id != scope);
                }
                Some((
                    "variable.update".to_owned(),
                    json!({ "variable": id, "scopes": list }),
                ))
            })
            .collect()
    }

    /// What a drop `moved` in the shown `order` asks for: the variable that moved, and the one
    /// it goes before (`None`: the end).
    pub fn moved_action(order: &[String], moved: ListMove) -> Option<VariablesAction> {
        let variable = order.get(moved.from)?.clone();
        // The row after it once it is out of the list is the one it goes before.
        let before = order
            .get(if moved.to >= moved.from {
                moved.to + 1
            } else {
                moved.to
            })
            .cloned();
        Some(VariablesAction::MoveVariable { variable, before })
    }

    /// The group a "Move to new group" of `ids` makes, and the steps that move them:
    /// a fresh name under the group they are in, as the reference names it.
    pub fn new_group(&self, ids: &[String]) -> Option<(String, Vec<(String, Value)>)> {
        let parent = ids
            .first()
            .and_then(|id| self.variable(id))?
            .group()
            .to_owned();
        let path = |name: &str| {
            if parent.is_empty() {
                name.to_owned()
            } else {
                format!("{parent}/{name}")
            }
        };
        // A name nothing under it has yet.
        let taken = |candidate: &str| {
            let full = path(candidate);
            self.collections
                .iter()
                .flat_map(|collection| collection.variables.iter())
                .any(|variable| {
                    variable.name == full
                        || variable
                            .name
                            .strip_prefix(&full)
                            .is_some_and(|rest| rest.starts_with('/'))
                })
        };
        let mut name = "New group".to_owned();
        let mut n = 2;
        while taken(&name) {
            name = format!("New group {n}");
            n += 1;
        }
        let group = path(&name);
        let steps = self.move_steps(ids, Some(&group));
        (!steps.is_empty()).then_some((group, steps))
    }

    /// The move a collection drag's drop means: the collection taken out and put before
    /// the row at the slot, as [`Self::moved_action`] reads a variable's.
    pub fn moved_collection(order: &[String], moved: ListMove) -> Option<VariablesAction> {
        let collection = order.get(moved.from)?.clone();
        let before = order
            .get(if moved.to >= moved.from {
                moved.to + 1
            } else {
                moved.to
            })
            .cloned();
        Some(VariablesAction::MoveCollection { collection, before })
    }

    /// The batch that sets the scopes of `ids` to `scopes` (`None`: every supported property,
    /// `Some(&[])`: hidden from pickers): one undo step.
    pub fn scope_steps(&self, ids: &[String], scopes: Option<&[&str]>) -> Vec<(String, Value)> {
        ids.iter()
            .map(|id| {
                (
                    "variable.update".to_owned(),
                    json!({
                        "variable": id,
                        "scopes": match scopes {
                            None => Value::Null,
                            Some(list) => json!(list),
                        },
                    }),
                )
            })
            .collect()
    }

    /// The scopes at least one of `ids` can take: the engine's list for each kind, in order.
    pub fn bulk_scopes(&self, ids: &[String]) -> Vec<(&'static str, &'static str)> {
        let mut out: Vec<(&'static str, &'static str)> = Vec::new();
        for id in ids {
            let Some(variable) = self.variable(id) else {
                continue;
            };
            for scope in figcraft_doc::scopes_for(variable.kind) {
                if !out.contains(scope) {
                    out.push(*scope);
                }
            }
        }
        out
    }

    /// The scopes every selected variable's kind has: the ones the bulk details can change
    /// together. The reference's own intersection; [`Self::bulk_scopes`] stays the union the
    /// row menu lists.
    pub fn common_scopes(&self, ids: &[String]) -> Vec<(&'static str, &'static str)> {
        let mut out: Option<Vec<(&'static str, &'static str)>> = None;
        for id in ids {
            let Some(variable) = self.variable(id) else {
                continue;
            };
            let scopes = figcraft_doc::scopes_for(variable.kind);
            out = Some(match out {
                None => scopes.to_vec(),
                Some(current) => current
                    .into_iter()
                    .filter(|scope| scopes.contains(scope))
                    .collect(),
            });
        }
        out.unwrap_or_default()
    }

    /// Whether every selected variable offers all its supported properties: `Some(true)` all,
    /// `Some(false)` none, `None` a mix.
    pub fn bulk_all_supported(&self, ids: &[String]) -> Option<bool> {
        let list: Vec<bool> = ids
            .iter()
            .filter_map(|id| self.variable(id))
            .map(|variable| variable.scopes.is_none())
            .collect();
        if list.is_empty() {
            None
        } else if list.iter().all(|all| *all) {
            Some(true)
        } else if list.iter().any(|all| *all) {
            None
        } else {
            Some(false)
        }
    }

    /// The batch that deletes `ids`: one undo step.
    pub fn delete_steps(ids: &[String]) -> Vec<(String, Value)> {
        ids.iter()
            .map(|id| ("variable.delete".to_owned(), json!({"variable": id})))
            .collect()
    }

    /// The batch that moves `ids` into `group` (`None`: out of any group), each keeping its
    /// leaf name: the steps that change a name, for one undo step.
    pub fn move_steps(&self, ids: &[String], group: Option<&str>) -> Vec<(String, Value)> {
        ids.iter()
            .filter_map(|id| {
                let variable = self.variable(id)?;
                let short = variable.leaf();
                let name =
                    group.map_or_else(|| short.to_owned(), |group| format!("{group}/{short}"));
                (name != variable.name).then(|| {
                    (
                        "variable.update".to_owned(),
                        json!({"variable": id, "name": name}),
                    )
                })
            })
            .collect()
    }

    /// The variables of one collection, in the engine's order.
    pub fn variables_in(&self, collection: &str) -> Vec<&VariableEntry> {
        self.collection(collection)
            .map(|collection| collection.variables.iter().collect())
            .unwrap_or_default()
    }

    /// The variables of one kind, in the engine's order.
    ///
    /// What an alias can point at: an alias names a variable of the same type.
    pub fn variables_of_kind(&self, kind: VariableType) -> Vec<&VariableEntry> {
        self.collections
            .iter()
            .flat_map(|collection| collection.variables.iter())
            .filter(|variable| variable.kind == kind)
            .collect()
    }

    /// The groups of one collection, with their counts.
    ///
    /// Every group path in the collection's names with its ancestors
    /// ("a/b/c" → "a", "a/b"), sorted, and the count of the variables under
    /// each. figcraft's own grouping, from its own `groups`.
    pub fn groups(&self, collection: &str) -> Vec<VariableGroup> {
        let variables = self.variables_in(collection);
        let names: Vec<&str> = variables
            .iter()
            .map(|variable| variable.name.as_str())
            .collect();
        let mut paths: Vec<String> = Vec::new();
        for name in &names {
            let mut path = group_of(name);
            while !path.is_empty() {
                if !paths.iter().any(|existing| existing == path) {
                    paths.push(path.to_owned());
                }
                path = group_of(path);
            }
        }
        paths.sort();
        paths
            .into_iter()
            .map(|path| {
                let depth = path.matches('/').count();
                let count = names
                    .iter()
                    .filter(|name| name.starts_with(&format!("{path}/")))
                    .count();
                VariableGroup {
                    label: path.rsplit('/').next().unwrap_or(&path).to_owned(),
                    path,
                    depth,
                    count,
                }
            })
            .collect()
    }

    /// The variables of one collection the table shows.
    ///
    /// The group filter and the search, in figcraft's order: the group's
    /// variables first, then the ones whose name holds the query in lower case.
    /// The list is sorted by group, so the groups come out in one run.
    pub fn visible_variables(
        &self,
        collection: &str,
        group: Option<&str>,
        query: &str,
    ) -> Vec<&VariableEntry> {
        let query = query.trim().to_lowercase();
        let mut list: Vec<&VariableEntry> = self
            .variables_in(collection)
            .into_iter()
            .filter(|variable| match group {
                Some(group) => variable.name.starts_with(&format!("{group}/")),
                None => true,
            })
            .filter(|variable| query.is_empty() || variable.name.to_lowercase().contains(&query))
            .collect();
        list.sort_by(|a, b| a.group().cmp(b.group()));
        list
    }

    /// The rows as `sort` orders them, within each group: by name, natural so "2" comes before
    /// "10", the other way round when descending. `None` keeps the stored order.
    pub fn sort_rows(list: &mut [&VariableEntry], sort: Option<&Sort>) {
        let Some(sort) = sort else {
            return;
        };
        let flip = |ordering: std::cmp::Ordering| {
            if sort.descending {
                ordering.reverse()
            } else {
                ordering
            }
        };
        list.sort_by(|a, b| {
            a.group().cmp(b.group()).then_with(|| {
                flip(match &sort.mode {
                    None => natural_cmp(a.leaf(), b.leaf()),
                    Some(mode) => value_cmp(a.resolved.get(mode), b.resolved.get(mode)),
                })
            })
        });
    }

    /// The name a new collection gets: the first "Collection" no collection
    /// already answers to.
    pub fn next_collection_name(&self) -> String {
        unique_name("Collection", |name| {
            self.collections
                .iter()
                .any(|collection| collection.name == name)
        })
    }

    /// The name a new variable of this kind gets.
    ///
    /// The kind's own name, the way figcraft names it: a new colour variable is
    /// "Color", a new number variable is "Number".
    pub fn next_variable_name(&self, collection: &str, kind: VariableType) -> String {
        let base = kind_label(kind);
        unique_name(base, |name| {
            self.variables_in(collection)
                .iter()
                .any(|variable| variable.name == name)
        })
    }

    /// The name a new mode gets: the first "Mode" no mode already answers to.
    pub fn next_mode_name(&self, collection: &str) -> String {
        let Some(collection) = self.collection(collection) else {
            return "Mode".to_owned();
        };
        unique_name("Mode", |name| {
            collection.modes.iter().any(|mode| mode.name == name)
        })
    }
}

/// The document's own collections, with their variables.
fn read_collections(doc: &Document) -> Vec<VariableCollection> {
    doc.variables
        .collections
        .iter()
        // A copy of a library's collection is the library's, and figcraft shows
        // it in the library's own list rather than in this file's.
        .filter(|collection| doc.libraries.collection_import(&collection.id).is_none())
        .map(|collection| VariableCollection {
            id: collection.id.clone(),
            name: collection.name.clone(),
            modes: collection
                .modes
                .iter()
                .map(|mode| VariableMode {
                    id: mode.id.clone(),
                    name: mode.name.clone(),
                })
                .collect(),
            extends: collection
                .extends
                .as_ref()
                .and_then(|parent| doc.variables.collection(parent))
                .map(|parent| parent.name.clone()),
            variables: doc
                .variables
                .variables
                .iter()
                .filter(|variable| variable.collection == collection.id)
                .filter(|variable| doc.libraries.variable_import(&variable.id).is_none())
                .map(|variable| read_variable(doc, variable))
                .collect(),
        })
        .collect()
}

/// One variable, as the panel shows it.
fn read_variable(doc: &Document, variable: &Variable) -> VariableEntry {
    let mut resolved = BTreeMap::new();
    for mode in variable.values.keys() {
        let modes = BTreeMap::from([(variable.collection.clone(), mode.clone())]);
        let value = doc
            .variables
            .resolve(&variable.id, &modes)
            .or_else(|| variable.values.get(mode).cloned());
        if let Some(value) = value {
            resolved.insert(mode.clone(), value);
        }
    }
    VariableEntry {
        id: variable.id.clone(),
        name: variable.name.clone(),
        collection: variable.collection.clone(),
        kind: variable.kind,
        values: variable.values.clone(),
        resolved,
        description: variable.description.clone(),
        scopes: variable.scopes.clone(),
        hidden_from_publishing: variable.hidden_from_publishing,
        extends: variable.extends.clone(),
        overrides: variable.overrides.clone(),
        code_syntax: variable.code_syntax.clone(),
    }
}

/// The fields the selection binds, folded per field.
fn read_bindings(nodes: &[&Node]) -> Vec<BoundVariable> {
    let mut fields: BTreeSet<&str> = BTreeSet::new();
    for node in nodes {
        fields.extend(node.bound.keys().map(String::as_str));
    }
    fields
        .into_iter()
        .map(|field| BoundVariable {
            field: field.to_owned(),
            value: Fold::from_iter(nodes.iter().map(|node| node.bound.get(field).cloned())),
        })
        .collect()
}

/// The mode each collection is set to on the selection.
fn read_modes(collections: &[VariableCollection], nodes: &[&Node]) -> Vec<CollectionMode> {
    collections
        .iter()
        // A collection with one mode offers no choice: as the reference's mode picker,
        // this lists only the ones with several.
        .filter(|collection| collection.modes.len() > 1)
        .map(|collection| CollectionMode {
            collection: collection.id.clone(),
            value: Fold::from_values(nodes.iter().map(|node| {
                node.var_modes
                    .get(&collection.id)
                    .map(|mode| ModeChoice::Mode(mode.clone()))
                    .unwrap_or(ModeChoice::Auto)
            })),
        })
        .collect()
}

/// The fields a variable can be bound to on the selection.
///
/// The engine's own rules: `field_takes` says whether a property takes a
/// variable of a kind, and the list fields are the ones the selection
/// actually has. A kind is offered only when *every* selected layer takes it,
/// because the engine refuses a bind that one of them does not accept.
fn read_fields(doc: &Document, nodes: &[&Node]) -> Vec<BindableField> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(node) = nodes.first() {
        candidates.extend(scalar_fields());
        candidates.extend(list_fields(node));
    }
    candidates
        .into_iter()
        .map(|field| BindableField {
            kinds: VARIABLE_TYPES
                .into_iter()
                .filter(|kind| {
                    nodes.iter().all(|node| {
                        figcraft_engine::cmd::variables::field_takes(doc, node.id, &field, *kind)
                    })
                })
                .collect(),
            field,
        })
        .filter(|field| !field.kinds.is_empty())
        .collect()
}

/// The properties the engine's own rules name a variable for.
fn scalar_fields() -> Vec<String> {
    [
        "width",
        "height",
        "opacity",
        "cornerRadius",
        "gap",
        "paddingHorizontal",
        "characters",
        "visible",
        "fontSize",
        "fontWeight",
        "lineHeight",
        "letterSpacing",
        "fontFamily",
        "fontStyle",
        "paragraphSpacing",
        "paragraphIndent",
    ]
    .iter()
    .map(|field| (*field).to_owned())
    .collect()
}

/// The list fields the layer has, in the engine's own spelling.
///
/// The engine's lists are stored bottom first, so `fills/0/color` is the
/// bottom fill: the index here is the engine's index, not the panel's.
fn list_fields(node: &Node) -> Vec<String> {
    let mut fields = Vec::new();
    for (index, paint) in node.fills.iter().enumerate() {
        fields.extend(paint_fields("fills", index, paint));
    }
    for (index, paint) in node.strokes.iter().enumerate() {
        fields.extend(paint_fields("strokes", index, paint));
    }
    for (index, effect) in node.effects.iter().enumerate() {
        match effect.kind {
            figcraft_doc::EffectKind::DropShadow(_) | figcraft_doc::EffectKind::InnerShadow(_) => {
                fields.push(format!("effects/{index}/color"));
                fields.push(format!("effects/{index}/offsetX"));
                fields.push(format!("effects/{index}/offsetY"));
                fields.push(format!("effects/{index}/radius"));
                fields.push(format!("effects/{index}/spread"));
            }
            figcraft_doc::EffectKind::LayerBlur(_)
            | figcraft_doc::EffectKind::BackgroundBlur(_) => {
                fields.push(format!("effects/{index}/radius"));
                fields.push(format!("effects/{index}/startRadius"));
            }
            _ => {}
        }
    }
    for (index, _grid) in node.grids.iter().enumerate() {
        fields.push(format!("layoutGrids/{index}/size"));
        fields.push(format!("layoutGrids/{index}/count"));
        fields.push(format!("layoutGrids/{index}/gutter"));
        fields.push(format!("layoutGrids/{index}/offset"));
    }
    fields
}

/// The binding fields one paint has.
fn paint_fields(prefix: &str, index: usize, paint: &figcraft_doc::color::Paint) -> Vec<String> {
    match &paint.kind {
        figcraft_doc::color::PaintKind::Solid { .. } => {
            vec![format!("{prefix}/{index}/color")]
        }
        figcraft_doc::color::PaintKind::Gradient(gradient) => gradient
            .stops
            .iter()
            .enumerate()
            .map(|(stop, _)| format!("{prefix}/{index}/stops/{stop}/color"))
            .collect(),
        _ => Vec::new(),
    }
}

/// The group part of a variable's name ("color/brand" → "color"; "" when
/// ungrouped).
fn group_of(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(group, _)| group)
}

/// The first of `base`, `base 2`, `base 3`… that `taken` does not hold.
pub(crate) fn unique_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    // No bound: the candidates are endless and distinct, so a finite set of
    // taken names always leaves one - a cap would quietly hand back a taken name.
    let mut number = 1;
    loop {
        let name = if number == 1 {
            base.to_owned()
        } else {
            format!("{base} {number}")
        };
        if !taken(&name) {
            return name;
        }
        number += 1;
    }
}

/// The `variable.move` params moving `variable` up or down among its group's rows in the
/// displayed `order`, or `None` when it is at an end of them.
///
/// Down puts it right after the next row: before whatever follows that row in the collection,
/// else last.
pub fn step_move(
    order: &[String],
    collection: &VariableCollection,
    variable: &str,
    down: bool,
) -> Option<Value> {
    let entry = |id: &str| collection.variables.iter().find(|entry| entry.id == id);
    let group = entry(variable)?.group().to_owned();
    let rows: Vec<&str> = order
        .iter()
        .map(String::as_str)
        .filter(|id| entry(id).is_some_and(|entry| entry.group() == group))
        .collect();
    let index = rows.iter().position(|id| *id == variable)?;
    if !down {
        let before = rows.get(index.checked_sub(1)?)?;
        return Some(json!({ "variables": [variable], "before": before }));
    }
    let next = rows.get(index + 1)?;
    let after = collection
        .variables
        .iter()
        .position(|entry| entry.id == *next)
        .and_then(|at| collection.variables.get(at + 1))
        .map(|entry| &entry.id);
    Some(json!({ "variables": [variable], "before": after }))
}

/// Whether `name` is longer than a variable's name can be: `variable.update` would cut it, so a
/// drop refuses it instead.
fn too_long(name: &str) -> bool {
    name.chars().count() > NAME_MAX
}

/// Where dropping group `group` onto `onto` (a group path, `""` for the top level) takes it:
/// the group's new path and each moved variable's (id, new name), or `None` when the drop
/// changes nothing or cannot be made.
pub fn group_drop(
    members: &[&VariableEntry],
    group: &str,
    onto: &str,
) -> Option<(String, Vec<(String, String)>)> {
    fn group_of(name: &str) -> &str {
        name.rsplit_once('/').map_or("", |(group, _)| group)
    }
    if onto == group || onto.starts_with(&format!("{group}/")) || group_of(group) == onto {
        return None;
    }
    // As the names are kept: ` b ` and `b` are then one place, whose groups the name must not join.
    let path = |name: &str| tidy_name(&format!("{onto}/{name}"));
    let leaf = tidy_name(group.rsplit('/').next().unwrap_or(group));
    if leaf.is_empty() || path(&leaf) == group {
        return None;
    }
    let leaf = unique_name(&leaf, |name| {
        [format!("{onto}/{name}"), path(name)].iter().any(|full| {
            let inside = format!("{full}/");
            members
                .iter()
                .any(|variable| variable.name == *full || variable.name.starts_with(&inside))
        })
    });
    let to = path(&leaf);
    let prefix = format!("{group}/");
    let mut moved: Vec<(&VariableEntry, &str)> = members
        .iter()
        .filter_map(|variable| Some((*variable, variable.name.strip_prefix(&prefix)?)))
        .collect();
    if moved.is_empty() || moved.iter().any(|(variable, _)| variable.inherited()) {
        return None;
    }
    // Renamed deepest first: a variable moving into the group's own new path never takes a
    // name another moved variable still holds.
    moved.sort_by_key(|(_, rest)| std::cmp::Reverse(rest.len()));
    let mut moves: Vec<(String, String)> = Vec::new();
    for (variable, rest) in moved {
        let name = tidy_name(&format!("{to}/{rest}"));
        // Each variable stays in its subgroup, as `variable.update` keeps the name (each part
        // trimmed): `A/g/sub/` moved onto `B` would be `B/g/sub`, in `B/g` and out of `sub`.
        if group_of(&name) != tidy_name(&format!("{to}/{}", group_of(rest))) || too_long(&name) {
            return None;
        }
        moves.push((variable.id.clone(), name));
    }
    let distinct = moves
        .iter()
        .map(|(_, name)| name)
        .collect::<std::collections::HashSet<_>>()
        .len()
        == moves.len();
    distinct.then_some((to, moves))
}

pub fn duplicated_path(group: &str, groups: &[String], member_names: &[&str]) -> String {
    let (parent, leaf) = group.rsplit_once('/').map_or(("", group), |(p, l)| (p, l));
    let leaf = unique_name(leaf, |name| {
        let full = if parent.is_empty() {
            name.to_owned()
        } else {
            format!("{parent}/{name}")
        };
        full == group
            || groups.contains(&full)
            || member_names
                .iter()
                .any(|name| name.starts_with(&format!("{full}/")))
    });
    if parent.is_empty() {
        leaf
    } else {
        format!("{parent}/{leaf}")
    }
}

/// A variable type's name, as the panel shows it and as a new variable is
/// named.
///
/// The engine's own spelling for the command (`color`, `number`, `string`,
/// `boolean`) and figcraft's own label for the menu ("Color", "Number",
/// "String", "Boolean").
pub fn kind_label(kind: VariableType) -> &'static str {
    match kind {
        VariableType::Color => "Color",
        VariableType::Number => "Number",
        VariableType::String => "String",
        VariableType::Boolean => "Boolean",
        VariableType::Easing => "Easing",
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// A change the Variables section can ask for.
///
/// One variant per thing the section can change, so a change the engine has no
/// command for cannot be written down as though it had one.
#[derive(Clone, Debug, PartialEq)]
pub enum VariablesAction {
    /// Create a collection with one mode.
    CreateCollection {
        /// The collection's name.
        name: String,
    },
    /// Change a collection's name.
    RenameCollection {
        /// The collection.
        collection: String,
        /// Its new name.
        name: String,
    },
    /// Delete a collection, with the variables in it.
    DeleteCollection {
        /// The collection.
        collection: String,
    },
    /// Extend a collection: a collection that follows its edits.
    ExtendCollection {
        /// The collection.
        collection: String,
    },
    /// Move a collection before another (or to the end).
    MoveCollection {
        /// The collection.
        collection: String,
        /// The collection it goes before; `None` for the end.
        before: Option<String>,
    },
    /// Sort a group's variables by name.
    SortVariables {
        /// The collection.
        collection: String,
        /// The group's path (`""` for the top level).
        group: String,
        /// Z to A.
        descending: bool,
    },
    /// Sort this file's collections by name.
    SortCollections {
        /// Z to A.
        descending: bool,
    },
    /// Several changes as one undo step.
    Batch {
        /// What history calls it.
        label: String,
        /// The engine commands, in order.
        steps: Vec<(String, Value)>,
    },
    /// Move a variable up or down among its group.
    MoveVariable {
        /// The variable.
        variable: String,
        /// The variable it goes before; `None` for the end.
        before: Option<String>,
    },
    /// Move a group onto another (or the top level): each variable renamed, in one batch.
    MoveGroup {
        /// The group's path.
        group: String,
        /// Its new path.
        to: String,
        /// Each variable's id and new name.
        moves: Vec<(String, String)>,
    },
    /// Duplicate a group: its variables copied under a free name beside it.
    DuplicateGroup {
        /// The group's path.
        group: String,
        /// The new path.
        copy: String,
        /// Its variables: id and name.
        members: Vec<(String, String)>,
    },
    /// Add a mode to a collection.
    AddMode {
        /// The collection.
        collection: String,
        /// The mode's name.
        name: String,
        /// The mode the new one copies, when it copies one.
        from: Option<String>,
    },
    /// Change a mode's name.
    RenameMode {
        /// The collection the mode is in.
        collection: String,
        /// The mode.
        mode: String,
        /// Its new name.
        name: String,
    },
    /// Delete a mode.
    RemoveMode {
        /// The collection the mode is in.
        collection: String,
        /// The mode.
        mode: String,
    },
    /// Move a mode to another column.
    MoveMode {
        /// The collection the mode is in.
        collection: String,
        /// The mode.
        mode: String,
        /// The column it goes to. Zero is the default mode.
        to: usize,
    },
    /// Create a variable.
    CreateVariable {
        /// The collection it goes in.
        collection: String,
        /// Its name.
        name: String,
        /// What it holds.
        kind: VariableType,
        /// Its value in the default mode.
        value: VariableValue,
    },
    /// Set a variable's value in one mode.
    SetValue {
        /// The variable.
        variable: String,
        /// The mode, by its id. `None` is the collection's default mode.
        mode: Option<String>,
        /// The value.
        value: VariableValue,
    },
    /// Delete a variable.
    DeleteVariable {
        /// The variable.
        variable: String,
    },
    /// Duplicate a variable.
    DuplicateVariable {
        /// The variable.
        variable: String,
    },
    /// Change a variable's name.
    RenameVariable {
        /// The variable.
        variable: String,
        /// Its new name.
        name: String,
    },
    /// Change a variable's description.
    DescribeVariable {
        /// The variable.
        variable: String,
        /// Its new description.
        description: String,
    },
    /// Change the properties pickers offer a variable for.
    SetScopes {
        /// The variable.
        variable: String,
        /// The scope ids. `None` is every supported property.
        scopes: Option<Vec<String>>,
    },
    /// Leave a variable out of a published library, or not.
    SetHiddenFromPublishing {
        /// The variable.
        variable: String,
        /// Whether it is left out.
        hidden: bool,
    },
    /// Change the name code uses for a variable on one platform.
    SetCodeSyntax {
        /// The variable.
        variable: String,
        /// The platform: "WEB", "iOS" or "ANDROID".
        platform: String,
        /// The name code uses. Empty clears it.
        name: String,
    },
    /// Drop an override, so the value follows the inherited one again.
    ResetOverride {
        /// The variable.
        variable: String,
        /// The mode, by its id. `None` is every overridden mode.
        mode: Option<String>,
    },
    /// Bind a variable to a field of the selection, or unbind it.
    Bind {
        /// The layers to bind it on.
        ids: Vec<NodeId>,
        /// The engine's own field name.
        field: String,
        /// The variable's id. `None` unbinds.
        variable: Option<String>,
    },
    /// Set the mode a collection is in on the selection.
    SetMode {
        /// The layers to set it on.
        ids: Vec<NodeId>,
        /// The collection.
        collection: String,
        /// The mode, by its id. `None` is Auto.
        mode: Option<String>,
    },
    /// Rename a group: every variable under it moves with it.
    RenameGroup {
        /// The collection the group is in.
        collection: String,
        /// The group's path.
        group: String,
        /// The variables under it, with the names they get.
        renames: Vec<(String, String)>,
    },
    /// Delete a group: every variable under it goes.
    DeleteGroup {
        /// The collection the group is in.
        collection: String,
        /// The group's path.
        group: String,
        /// The variables under it.
        variables: Vec<String>,
    },
}

impl VariablesAction {
    /// The engine's command id and parameters for this change.
    ///
    /// The engine's own spellings, so a change made from the panel is the
    /// same change the CLI, the keymap and an agent would make.
    pub fn command(&self) -> (String, Value) {
        match self {
            Self::CreateCollection { name } => (
                "variable.createCollection".to_owned(),
                json!({ "name": name, "modes": ["Mode 1"] }),
            ),
            Self::RenameCollection { collection, name } => (
                "variable.renameCollection".to_owned(),
                json!({ "collection": collection, "name": name }),
            ),
            Self::DeleteCollection { collection } => (
                "variable.deleteCollection".to_owned(),
                json!({ "collection": collection }),
            ),
            Self::ExtendCollection { collection } => (
                "variable.extendCollection".to_owned(),
                json!({ "collection": collection }),
            ),
            Self::MoveCollection { collection, before } => {
                let mut params = json!({ "collection": collection });
                if let Some(before) = before {
                    params["before"] = json!(before);
                }
                ("variable.moveCollection".to_owned(), params)
            }
            Self::SortVariables {
                collection,
                group,
                descending,
            } => (
                "variable.sort".to_owned(),
                json!({ "collection": collection, "group": group, "descending": descending }),
            ),
            Self::SortCollections { descending } => (
                "variable.sortCollections".to_owned(),
                json!({ "descending": descending }),
            ),
            Self::MoveVariable { variable, before } => {
                let mut params = json!({ "variables": [variable] });
                if let Some(before) = before {
                    params["before"] = json!(before);
                }
                ("variable.move".to_owned(), params)
            }
            Self::Batch { label, steps } => (
                "command.batch".to_owned(),
                json!({
                    "label": label,
                    "commands": steps
                        .iter()
                        .map(|(id, params)| json!({"command": id, "params": params}))
                        .collect::<Vec<_>>(),
                }),
            ),
            Self::MoveGroup {
                group: _,
                to: _,
                moves,
            } => {
                let steps: Vec<Value> = moves
                    .iter()
                    .map(|(id, name)| {
                        json!({"command": "variable.update", "params": {"variable": id, "name": name}})
                    })
                    .collect();
                (
                    "command.batch".to_owned(),
                    json!({"label": "Move group", "commands": steps}),
                )
            }
            Self::DuplicateGroup {
                group,
                copy,
                members,
            } => {
                let prefix = format!("{group}/");
                let mut steps = Vec::new();
                for (index, (id, name)) in members.iter().enumerate() {
                    let tag = format!("copy{index}");
                    steps.push(json!({
                        "command": "variable.duplicate",
                        "params": {"variable": id},
                        "as": tag.clone(),
                    }));
                    let rest = name.strip_prefix(&prefix).unwrap_or(name);
                    steps.push(json!({
                        "command": "variable.update",
                        "params": {"variable": {"$ref": tag}, "name": format!("{copy}/{rest}")},
                    }));
                }
                (
                    "command.batch".to_owned(),
                    json!({"label": "Duplicate group", "commands": steps}),
                )
            }
            Self::AddMode {
                collection,
                name,
                from,
            } => {
                let mut params = json!({ "collection": collection, "name": name });
                if let Some(from) = from {
                    params["from"] = json!(from);
                }
                ("variable.addMode".to_owned(), params)
            }
            Self::RenameMode {
                collection,
                mode,
                name,
            } => (
                "variable.renameMode".to_owned(),
                json!({ "collection": collection, "mode": mode, "name": name }),
            ),
            Self::RemoveMode { collection, mode } => (
                "variable.removeMode".to_owned(),
                json!({ "collection": collection, "mode": mode }),
            ),
            Self::MoveMode {
                collection,
                mode,
                to,
            } => (
                "variable.moveMode".to_owned(),
                json!({ "collection": collection, "mode": mode, "to": to }),
            ),
            Self::CreateVariable {
                collection,
                name,
                kind,
                value,
            } => (
                "variable.create".to_owned(),
                json!({
                    "collection": collection,
                    "name": name,
                    "type": kind.id(),
                    "value": value_json(value),
                }),
            ),
            Self::SetValue {
                variable,
                mode,
                value,
            } => {
                let mut params = json!({ "variable": variable, "value": value_json(value) });
                if let Some(mode) = mode {
                    params["mode"] = json!(mode);
                }
                ("variable.set".to_owned(), params)
            }
            Self::DeleteVariable { variable } => (
                "variable.delete".to_owned(),
                json!({ "variable": variable }),
            ),
            Self::DuplicateVariable { variable } => (
                "variable.duplicate".to_owned(),
                json!({ "variable": variable }),
            ),
            Self::RenameVariable { variable, name } => (
                "variable.update".to_owned(),
                json!({ "variable": variable, "name": name }),
            ),
            Self::DescribeVariable {
                variable,
                description,
            } => (
                "variable.update".to_owned(),
                json!({ "variable": variable, "description": description }),
            ),
            Self::SetScopes { variable, scopes } => {
                let mut params = json!({ "variable": variable });
                match scopes {
                    Some(scopes) => params["scopes"] = json!(scopes),
                    None => params["scopes"] = Value::Null,
                }
                ("variable.update".to_owned(), params)
            }
            Self::SetHiddenFromPublishing { variable, hidden } => (
                "variable.update".to_owned(),
                json!({ "variable": variable, "hiddenFromPublishing": hidden }),
            ),
            Self::SetCodeSyntax {
                variable,
                platform,
                name,
            } => (
                "variable.update".to_owned(),
                json!({ "variable": variable, "codeSyntax": { platform.clone(): name } }),
            ),
            Self::ResetOverride { variable, mode } => {
                let mut params = json!({ "variable": variable });
                if let Some(mode) = mode {
                    params["mode"] = json!(mode);
                }
                ("variable.resetOverride".to_owned(), params)
            }
            Self::Bind {
                ids,
                field,
                variable,
            } => {
                let mut params = json!({ "field": field });
                if !ids.is_empty() {
                    params["ids"] = json!(ids.iter().map(|id| id.0).collect::<Vec<_>>());
                }
                match variable {
                    Some(variable) => params["variable"] = json!(variable),
                    None => params["variable"] = Value::Null,
                }
                ("variable.bind".to_owned(), params)
            }
            Self::SetMode {
                ids,
                collection,
                mode,
            } => {
                let mut params = json!({ "collection": collection });
                if !ids.is_empty() {
                    params["ids"] = json!(ids.iter().map(|id| id.0).collect::<Vec<_>>());
                }
                match mode {
                    Some(mode) => params["mode"] = json!(mode),
                    None => params["mode"] = Value::Null,
                }
                ("variable.setMode".to_owned(), params)
            }
            Self::RenameGroup {
                collection,
                group,
                renames,
            } => {
                let commands: Vec<Value> = renames
                    .iter()
                    .map(|(variable, name)| {
                        json!({
                            "command": "variable.update",
                            "params": { "variable": variable, "name": name },
                        })
                    })
                    .collect();
                (
                    "command.batch".to_owned(),
                    json!({
                        "label": format!("Rename group {group}"),
                        "collection": collection,
                        "commands": commands,
                    }),
                )
            }
            Self::DeleteGroup {
                collection,
                group,
                variables,
            } => {
                let commands: Vec<Value> = variables
                    .iter()
                    .map(|variable| {
                        json!({
                            "command": "variable.delete",
                            "params": { "variable": variable },
                        })
                    })
                    .collect();
                (
                    "command.batch".to_owned(),
                    json!({
                        "label": format!("Delete group {group}"),
                        "collection": collection,
                        "commands": commands,
                    }),
                )
            }
        }
    }
}

/// A value, as a `variable.set` value.
///
/// The engine's own spellings: a colour is a CSS hex, an alias names the
/// variable it points at.
/// The engine's JSON for a variable value: what the `variable.*` commands take.
pub fn value_json(value: &VariableValue) -> Value {
    match value {
        VariableValue::Color(color) => json!(color.to_css_hex()),
        VariableValue::Number(number) => json!(number),
        VariableValue::String(text) => json!(text),
        VariableValue::Boolean(flag) => json!(flag),
        VariableValue::Easing(easing) => json!(easing),
        VariableValue::Alias(target) => json!({ "alias": target }),
        // A calculation is not a value the command takes: the panel shows it
        // read-only (figcraft's editor sends nothing for it either).
        VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => Value::Null,
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// Which field is being typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableField {
    /// The table's search field.
    Search,
    /// A collection's name.
    CollectionName,
    /// A mode's name.
    ModeName,
    /// A variable's name.
    VariableName,
    /// A variable's description.
    VariableDescription,
    /// The name code uses for a variable on one platform.
    CodeSyntax,
    /// A variable's value in one mode.
    Value,
    /// A group's name.
    GroupName,
    /// The variable picker's search field.
    PickerSearch,
    /// The path a Variables file is imported from.
    ///
    /// The panel owns no file access: the window that hosts it reads the file
    /// and runs the engine's import.
    ImportPath,
}

/// A value being typed into a field.
///
/// A buffer, not a second copy of the variable: the value becomes real only
/// when Enter hands it to the engine as one semantic operation.
#[derive(Clone, Debug, PartialEq)]
pub struct VariableDraft {
    /// Which field.
    pub field: VariableField,
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the first keystroke replaces it.
    pub select_all: bool,
    /// The collection the field belongs to.
    pub collection: Option<String>,
    /// The mode the field belongs to.
    pub mode: Option<String>,
    /// The variable the field belongs to.
    pub variable: Option<String>,
    /// What the field holds, when its kind is needed to read it back.
    pub kind: Option<VariableType>,
    /// The value the field held when it was opened.
    ///
    /// A colour keeps its alpha when it is typed over: six digits change the
    /// colour, eight change the alpha too.
    pub current: Option<VariableValue>,
    /// The group a variable's name field keeps while it edits the last part.
    ///
    /// A row shows a grouped variable's last part under its group's header, so
    /// the field edits that and the group stays: `None` when the text is the
    /// whole name.
    pub group: Option<String>,
    /// The variables a group rename moves, with the names they get.
    pub renames: Vec<(String, String)>,
    /// The variables a group delete removes.
    pub removals: Vec<String>,
}

impl Default for VariableDraft {
    fn default() -> Self {
        Self {
            field: VariableField::Search,
            text: String::new(),
            select_all: true,
            collection: None,
            mode: None,
            variable: None,
            kind: None,
            current: None,
            group: None,
            renames: Vec::new(),
            removals: Vec::new(),
        }
    }
}

/// Which menu of the panel is open.
///
/// One menu at a time: a second one opening closes the first, which is what a
/// menu that opens another does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VariablesMenu {
    /// The actions on a collection.
    Collection(String),
    /// The actions on a mode.
    Mode {
        /// The collection the mode is in.
        collection: String,
        /// The mode.
        mode: String,
    },
    /// The actions on a variable.
    Variable(String),
    /// The kinds of variable a new one can be.
    CreateVariable,
    /// The variables a value can become an alias of.
    Alias {
        /// The variable whose value is edited.
        variable: String,
        /// The mode it is edited in.
        mode: String,
    },
    /// The actions on a group.
    Group {
        /// The collection the group is in.
        collection: String,
        /// The group's path.
        group: String,
    },
    /// The fields a variable can be bound to.
    BindField,
    /// The variables that fit a field.
    BindVariable(String),
    /// The modes a collection can be set to on the selection.
    SetMode(String),
    /// The table's order.
    Sort,
    /// The easings a value can be: the variable and its mode.
    Easing {
        /// The variable whose value is edited.
        variable: String,
        /// The mode it is edited in.
        mode: String,
    },
    /// The alpha of a colour value: the variable and its mode.
    Alpha {
        /// The variable whose value is edited.
        variable: String,
        /// The mode it is edited in.
        mode: String,
    },
}

/// A number cell being scrubbed sideways: the value it started from and how far
/// it has been pulled, in steps.
#[derive(Clone, Debug)]
pub struct Scrub {
    /// The variable and mode the cell edits.
    pub variable: String,
    pub mode: String,
    /// Where the pointer was, for the next delta.
    pub last_x: f32,
    /// The value the scrub started from.
    pub from: f64,
    /// How many `step`s the pointer has pulled.
    pub steps: f64,
    /// Where the pointer was when the scrub began: its height above is the speed.
    pub start_y: f32,
}

/// How far the pointer must rise or fall for the scrub to change speed.
pub const SCRUB_BAND: f64 = 100.0;

/// The scrub's speed for a pointer `rise` points above where it began: twice as fast
/// above a band, half a band below, a quarter below two - the reference's rates. (It
/// says so in a toast there; Spool has no toast for it yet.)
pub fn scrub_speed(rise: f64) -> f64 {
    if rise > SCRUB_BAND {
        2.0
    } else if rise < -2.0 * SCRUB_BAND {
        0.25
    } else if rise < -SCRUB_BAND {
        0.5
    } else {
        1.0
    }
}

impl Scrub {
    /// The value as it stands: the start plus whole steps.
    pub fn value(&self) -> f64 {
        self.from + self.steps.round()
    }
}

/// The direction Alt+Up/Down steps a variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// Alt+Up: one place earlier among its group's rows.
    Up,
    /// Alt+Down: one place later among its group's rows.
    Down,
}

impl Step {
    /// The step `key` with `modifiers` asks for.
    ///
    /// Alt alone, as the reference's `consume_key` reads it: an arrow with the
    /// command, control or shift modifier is the editor's, not the table's.
    fn of(key: &str, modifiers: gpui::Modifiers) -> Option<Self> {
        if !modifiers.alt || modifiers.shift || modifiers.platform || modifiers.control {
            return None;
        }
        match key {
            "up" => Some(Self::Up),
            "down" => Some(Self::Down),
            _ => None,
        }
    }

    /// Whether the step is down, as `step_move` reads it.
    fn down(self) -> bool {
        self == Self::Down
    }
}

/// The panel's own state.
///
/// Presentation only: never in the document.
#[derive(Debug, Default)]
pub struct VariablesPanelState {
    /// The collection the table shows.
    pub collection: Option<String>,
    /// The search text the table is filtered by.
    pub query: String,
    /// The group the table is filtered by.
    pub group: Option<String>,
    /// The variable whose details are open.
    pub details: Option<String>,
    /// Which menu is open, if any.
    pub menu: Option<VariablesMenu>,
    /// The field being typed into, if any.
    pub draft: Option<VariableDraft>,
    /// The order the table is in, if not the stored one.
    pub sort: Option<Sort>,
    /// The sort before a mode header's double click, put back when its rename starts.
    pub sort_before: Option<Sort>,
    /// The variables selected in the table.
    pub selected: Vec<String>,
    /// The row a Shift click extends from.
    pub anchor: Option<String>,
    /// The variable rows the table showed, in order: Alt+Up/Down steps the
    /// selected one through them.
    pub shown: Vec<String>,
    /// The collection those rows are of, as the table read it: a step reads each
    /// row's group and the stored order after it, as the row menu's move does.
    pub shown_collection: Option<VariableCollection>,
    /// The variables the bulk details editor is open on.
    pub bulk_edit: Option<Vec<String>>,
    /// The bulk details' tab: 0 the details, 1 the scopes.
    pub bulk_tab: usize,
    /// The number cell being scrubbed, if one is.
    pub scrub: Option<Scrub>,
    /// A scrub just ended on a cell: its click is that release, not an open draft.
    pub scrub_consumed: bool,
    /// The colour picker shared with the surface drawing the section, when one is: a
    /// swatch opens it for its variable.
    pub color_state: Option<Rc<RefCell<crate::engine::panel_colorpicker::ColorPickerState>>>,
    /// The row drag, kept across frames.
    pub drag: Option<ListDrag>,
    /// The pointer as the table last saw it.
    pub drag_at: Option<gpui::Point<gpui::Pixels>>,
    /// The rows recorded by the last frame: shown index and bounds.
    pub drag_rows: Vec<RowExtent>,
    /// The collection rows' drag, kept across frames.
    pub collection_drag: Option<ListDrag>,
    /// The pointer as the collection list last saw it.
    pub collection_drag_at: Option<gpui::Point<gpui::Pixels>>,
    /// The collection rows recorded by the last frame: shown index and bounds.
    pub collection_drag_rows: Vec<RowExtent>,
    /// The group rows' drag, kept across frames.
    pub group_drag: Option<ListDrag>,
    /// The pointer as the group list last saw it.
    pub group_drag_at: Option<gpui::Point<gpui::Pixels>>,
    /// The group rows recorded by the last frame: shown index and bounds.
    pub group_drag_rows: Vec<RowExtent>,
    /// What the variable picker is narrowed by.
    pub picker_query: String,
    /// Whether a menu was open when the current press began: a click then
    /// closes it, while the click that opens one does not.
    pub menu_at_press: bool,
    /// The keyboard focus the in-place rename field takes.
    pub focus: Option<FocusHandle>,
    /// The subscription that commits a rename when its field loses focus.
    blur: Option<Subscription>,
}

impl VariablesPanelState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// The text the table is filtered by right now.
    ///
    /// While the search field is open the table follows what has been typed,
    /// which is how figcraft's search behaves: the list narrows as the query
    /// is written, not when it is committed.
    pub fn filter(&self) -> &str {
        match self.draft.as_ref() {
            Some(draft) if draft.field == VariableField::Search => &draft.text,
            _ => &self.query,
        }
    }

    /// A click on variable `id` of the rows `order`: plain selects only it, Shift extends from
    /// the anchor through the rows (added to the selection with Cmd/Ctrl), Cmd/Ctrl toggles it -
    /// the reference's `select_clicked`.
    pub fn select_clicked(&mut self, order: &[String], id: &str, mode: ClickMode) {
        let position = |wanted: &str| order.iter().position(|row| row == wanted);
        let anchor = self
            .anchor
            .as_deref()
            .filter(|anchor| self.selected.iter().any(|row| row == anchor))
            .and_then(position);
        if matches!(mode, ClickMode::Range | ClickMode::RangeAdd) {
            if let (Some(anchor), Some(to)) = (anchor, position(id)) {
                let (low, high) = (anchor.min(to), anchor.max(to));
                let mut selected = if mode == ClickMode::RangeAdd {
                    std::mem::take(&mut self.selected)
                } else {
                    Vec::new()
                };
                for row in order.get(low..=high).unwrap_or_default() {
                    if !selected.contains(row) {
                        selected.push(row.clone());
                    }
                }
                self.selected = selected;
                return;
            }
        }
        // Toggle, or a range click with no anchor to extend from: one row on or off.
        if mode != ClickMode::Plain {
            match self.selected.iter().position(|row| row == id) {
                Some(index) => {
                    self.selected.remove(index);
                }
                None => self.selected.push(id.to_owned()),
            }
            self.anchor = Some(id.to_owned());
            return;
        }
        self.selected = vec![id.to_owned()];
        self.anchor = Some(id.to_owned());
    }

    /// Whether a text field is open and being typed into.
    ///
    /// Read-only. The editor's Escape ladder reads this to decide which rung
    /// is on top, and only then asks the section to act on it. It reports the
    /// draft only: [`Self::cancel`] gives up an open menu or the selection
    /// too, but those are not text fields, and the keyboard gate that asks
    /// this is asking about text.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some()
    }

    /// Give up whatever the section was part-way through.
    ///
    /// Returns whether anything was given up, so the ladder knows the key was
    /// consumed.
    pub fn cancel(&mut self) -> bool {
        if self.draft.take().is_some() {
            return true;
        }
        if self.menu.take().is_some() {
            return true;
        }
        if !self.selected.is_empty() {
            self.selected.clear();
            self.anchor = None;
            return true;
        }
        false
    }

    /// Clear what the shown collection no longer has: a group that is gone (deleted,
    /// renamed or undone away) and a sort by a mode it does not have (picked in another
    /// collection). The reference does both before drawing the table.
    pub fn settle(&mut self, groups: &[String], modes: &[String]) {
        if self
            .group
            .as_ref()
            .is_some_and(|group| !groups.contains(group))
        {
            self.group = None;
        }
        if self
            .sort
            .as_ref()
            .is_some_and(|sort| sort.mode.as_ref().is_some_and(|mode| !modes.contains(mode)))
        {
            self.sort = None;
        }
    }

    /// Open `draft`, committing whatever was open first.
    ///
    /// A field that is left commits, as the reference's inline fields do when
    /// they lose focus; the returned change is the committed one, if any.
    pub fn open(&mut self, draft: VariableDraft) -> Option<VariablesAction> {
        let previous = self.draft.replace(draft);
        previous.and_then(|previous| self.commit_draft(previous))
    }

    /// Commit whatever draft is open: what it means, if it means anything.
    pub fn commit_open(&mut self) -> Option<VariablesAction> {
        let draft = self.draft.take()?;
        self.commit_draft(draft)
    }

    /// Handle one keystroke.
    ///
    /// Returns the change the key asks for, if the key was the section's own.
    /// With no field open, Alt+Up/Down moves the one selected variable one place
    /// in its group, as the row menu's Move up and Move down do. The buffer and
    /// the selection are [`TextDraft`]'s grammar; Enter and Escape keep the
    /// section's own meaning. Escape is not claimed: it belongs to the editor's
    /// ladder, which walks down from the topmost thing, and this draft is one of
    /// the rungs the ladder knows about.
    pub fn handle_key(&mut self, key: &str, modifiers: gpui::Modifiers) -> Option<VariablesAction> {
        if self.draft.is_none() {
            if let Some(step) = Step::of(key, modifiers) {
                return self.step_selected(step);
            }
        }
        let draft = self.draft.as_mut()?;
        let outcome = TextDraft::edit(&mut draft.text, &mut draft.select_all, key);
        match outcome {
            // Enter: the text means whatever the field it was typed into says.
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                self.commit_draft(draft)
            }
            // Escape is the ladder's, and the keys the buffer did not take are
            // nobody's here: either way the draft stays open and the section
            // asks the engine for nothing.
            KeyOutcome::Cancel | KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }

    /// The move Alt+Up/Down asks for: the one selected variable, one place up or
    /// down among the rows of its group as the table showed them.
    ///
    /// Nothing when several rows are selected, none is, or it is at an end of
    /// its group - the same refusal the row menu's items have.
    fn step_selected(&self, step: Step) -> Option<VariablesAction> {
        let [variable] = self.selected.as_slice() else {
            return None;
        };
        let collection = self.shown_collection.as_ref()?;
        let params = step_move(&self.shown, collection, variable, step.down())?;
        Some(VariablesAction::MoveVariable {
            variable: variable.clone(),
            before: params["before"].as_str().map(str::to_owned),
        })
    }

    /// Commit a typed value: what it means, if it means anything.
    fn commit_draft(&mut self, draft: VariableDraft) -> Option<VariablesAction> {
        match draft.field {
            // The search is not an edit of the document: it is the table's own
            // filter, so it lands in the state.
            VariableField::Search => {
                self.query = draft.text;
                None
            }
            // The picker's search is not an edit either: it narrows the picker.
            VariableField::PickerSearch => {
                self.picker_query = draft.text;
                None
            }
            // The window reads the file and runs the import; nothing here
            // reaches the engine.
            VariableField::ImportPath => None,
            VariableField::CollectionName => {
                let collection = draft.collection?;
                let name = draft.text.trim();
                if name.is_empty() {
                    return None;
                }
                Some(VariablesAction::RenameCollection {
                    collection,
                    name: name.to_owned(),
                })
            }
            VariableField::ModeName => {
                let collection = draft.collection?;
                let mode = draft.mode?;
                let name = draft.text.trim();
                if name.is_empty() {
                    return None;
                }
                Some(VariablesAction::RenameMode {
                    collection,
                    mode,
                    name: name.to_owned(),
                })
            }
            VariableField::VariableName => {
                let variable = draft.variable?;
                let leaf = draft.text.trim();
                if leaf.is_empty() {
                    return None;
                }
                // A row shows the last part of a grouped name: the group the
                // field was opened under stays, as the reference keeps it.
                let name = match draft.group.as_deref() {
                    Some(group) if !group.is_empty() => format!("{group}/{leaf}"),
                    _ => leaf.to_owned(),
                };
                Some(VariablesAction::RenameVariable { variable, name })
            }
            VariableField::VariableDescription => {
                let variable = draft.variable?;
                Some(VariablesAction::DescribeVariable {
                    variable,
                    description: draft.text,
                })
            }
            VariableField::CodeSyntax => {
                let variable = draft.variable?;
                let platform = draft.mode.clone()?;
                Some(VariablesAction::SetCodeSyntax {
                    variable,
                    platform,
                    name: draft.text.trim().to_owned(),
                })
            }
            VariableField::Value => {
                let variable = draft.variable?;
                let kind = draft.kind?;
                let value = parse_value(kind, &draft.text, draft.current.as_ref())?;
                Some(VariablesAction::SetValue {
                    variable,
                    mode: draft.mode.clone(),
                    value,
                })
            }
            VariableField::GroupName => {
                let collection = draft.collection?;
                let group = draft.mode.clone()?;
                // The group's last part changes, and every variable under it
                // moves with it. A `/` in the typed name nests: "tone/brand"
                // makes a group inside a group, as the reference allows.
                let new = draft.text.trim();
                if new.is_empty() {
                    return None;
                }
                let renamed = match group.rsplit_once('/') {
                    Some((parent, _)) => format!("{parent}/{new}"),
                    None => new.to_owned(),
                };
                let renames = draft
                    .renames
                    .iter()
                    .map(|(variable, rest)| (variable.clone(), format!("{renamed}/{rest}")))
                    .collect();
                Some(VariablesAction::RenameGroup {
                    collection,
                    group,
                    renames,
                })
            }
        }
    }
}

/// The value a typed text means, in a variable's own kind.
///
/// `None` when the text is not a value of that kind, so a field that cannot
/// be read commits nothing rather than committing zero.
fn parse_value(
    kind: VariableType,
    text: &str,
    current: Option<&VariableValue>,
) -> Option<VariableValue> {
    match kind {
        VariableType::Color => {
            let color = Color::from_hex_or_name(text.trim())?;
            // Six digits (or a colour name) keep the alpha; eight digits set
            // it. The engine's own rule, from the colour field.
            let digits = text.trim().trim_start_matches('#');
            let color = if digits.len() == 8 && digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
                color
            } else {
                // Six digits (or a name) change the colour only: the alpha the
                // field held stays. Named so the two arms cannot read alike.
                let alpha = match current {
                    Some(VariableValue::Color(existing)) => existing.a,
                    _ => color.a,
                };
                color.with_alpha(alpha)
            };
            Some(VariableValue::Color(color))
        }
        VariableType::Number => {
            let number = text.trim().parse::<f64>().ok()?;
            if !number.is_finite() {
                return None;
            }
            Some(VariableValue::Number(number))
        }
        VariableType::String => Some(VariableValue::String(text.to_owned())),
        // Only the two words are a boolean: a typo commits nothing rather than
        // silently writing false.
        VariableType::Boolean => match text.trim() {
            "true" => Some(VariableValue::Boolean(true)),
            "false" => Some(VariableValue::Boolean(false)),
            _ => None,
        },
        // An easing is picked from the engine's list, not typed: the value
        // cell shows it rather than opening a draft.
        VariableType::Easing => None,
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the Variables section must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the changes.
/// The panel never touches the document itself, so the engine's command
/// surface stays the one operation boundary.
pub trait VariablesHost: Sized + 'static {
    /// Run a change through the engine, giving back its answer when the
    /// surface has one - the id of what a create made, for the follow-through.
    fn run_variables_action(
        &mut self,
        action: VariablesAction,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value>;
}

/// The Variables section, as an element.
///
/// Everything it needs is passed in: the model to show, the panel's own state,
/// and the surface that runs the changes. It returns an element, so the
/// Inspector can put it in a section of its own and a test can put it in a
/// window on its own.
pub fn variables_section<T: VariablesHost>(
    model: &VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div()
        .id("variables-section")
        .flex()
        .flex_col()
        .gap_2()
        .px(px(14.0))
        .py(px(12.0));
    let up_state = Rc::clone(state);
    let up_model = model.clone();
    column = column.on_mouse_up(
        gpui::MouseButton::Left,
        cx.listener(move |host, event: &gpui::MouseUpEvent, _window, cx| {
            let (from, target, onto) = {
                let mut state = up_state.borrow_mut();
                let rows = state.drag_rows.clone();
                // A group row under the pointer takes the variable instead.
                let onto = state
                    .group_drag_rows
                    .iter()
                    .find(|(_, bounds)| bounds.contains(&event.position))
                    .map(|(index, _)| *index);
                let Some(drag) = state.drag.as_mut() else {
                    return;
                };
                let Some(from) = drag.dragging() else {
                    return;
                };
                let target = drop_slot(&rows, from, event.position, ListOrder::Model);
                drag.cancel();
                (from, target, onto)
            };
            // The order the table showed: the collection's visible rows as sorted.
            let order: Vec<String> = {
                let collection = current_collection(&up_model, &up_state)
                    .map(|collection| collection.id.clone())
                    .unwrap_or_default();
                let state = up_state.borrow();
                let mut shown =
                    up_model.visible_variables(&collection, state.group.as_deref(), state.filter());
                VariablesModel::sort_rows(&mut shown, state.sort.as_ref());
                shown.iter().map(|variable| variable.id.clone()).collect()
            };
            if let Some(onto) = onto {
                let collection = current_collection(&up_model, &up_state)
                    .map(|collection| collection.id.clone())
                    .unwrap_or_default();
                let paths: Vec<String> = std::iter::once(String::new())
                    .chain(
                        up_model
                            .groups(&collection)
                            .into_iter()
                            .map(|group| group.path),
                    )
                    .collect();
                if let (Some(group), Some(id)) = (paths.get(onto), order.get(from)) {
                    let steps = up_model.move_steps(std::slice::from_ref(id), Some(group.as_str()));
                    // Dropped on its own group: nothing moves, and nothing is
                    // recorded in the history.
                    if !steps.is_empty() {
                        host.run_variables_action(
                            VariablesAction::Batch {
                                label: "Move to group".to_owned(),
                                steps,
                            },
                            cx,
                        );
                    }
                }
                return;
            }
            if let Some((to, _)) = target {
                if let Some(action) = VariablesModel::moved_action(&order, ListMove { from, to }) {
                    host.run_variables_action(action, cx);
                }
            }
        }),
    );
    // A click that reaches the section closes a menu that was open when the
    // press began, as a popup closes on a press outside it. The click that opens
    // one is not that click, and the menu buttons stop their own.
    let press_state = Rc::clone(state);
    column = column.on_mouse_down(
        gpui::MouseButton::Left,
        cx.listener(move |_host, _event: &gpui::MouseDownEvent, _window, _cx| {
            let mut state = press_state.borrow_mut();
            state.menu_at_press = state.menu.is_some();
        }),
    );
    let close_state = Rc::clone(state);
    column = column.on_click(cx.listener(move |_host, _event, _window, cx| {
        let closed = {
            let mut state = close_state.borrow_mut();
            let was_open = std::mem::take(&mut state.menu_at_press);
            was_open && state.menu.take().is_some()
        };
        if closed {
            cx.notify();
        }
    }));
    column = column.child(collections_block(model, state, cx));
    match current_collection(model, state) {
        Some(collection) => column = column.child(table(model, collection, state, cx)),
        None => column = column.child(empty_state(model, cx)),
    }
    column = column.child(selection_block(model, state, cx));
    column = column.child(caption(SAVE_PATH_NOTE));
    column.into_any_element()
}

/// The collection the table shows.
///
/// The one the panel was told to show, or the first one: figcraft's editor
/// shows a collection from the moment it opens.
fn current_collection<'a>(
    model: &'a VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
) -> Option<&'a VariableCollection> {
    let chosen = state.borrow().collection.clone();
    match chosen {
        Some(id) => model.collection(&id),
        None => model.collections.first(),
    }
}

/// The collections: the list, the way to make one, and the groups of the
/// collection that is shown.
fn collections_block<T: VariablesHost>(
    model: &VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div().flex().flex_col().gap_1();
    let mut header = div().flex().items_center().justify_between().gap_2().child(
        div()
            .id(SharedString::from("variables-collections-title"))
            .debug_selector(|| "variables-collections-title".to_owned())
            .text_xs()
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(rgb(theme::tokens_now().text))
            .child("Collections"),
    );
    let new_name = model.next_collection_name();
    // The header sorts this file's collections: A to Z, then Z to A.
    let names: Vec<&str> = model.collections.iter().map(|c| c.name.as_str()).collect();
    let ascending = names.windows(2).all(|pair| pair[0] <= pair[1]);
    let descending = !ascending && names.windows(2).all(|pair| pair[0] >= pair[1]);
    let sort_word = if ascending {
        "A→Z"
    } else if descending {
        "Z→A"
    } else {
        "Sort"
    };
    header = header.child(
        div()
            .id(SharedString::from("variables-sort-collections"))
            .debug_selector(|| "variables-sort-collections".to_owned())
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child(sort_word)
            .on_click(cx.listener(move |host, _, _, cx| {
                host.run_variables_action(
                    VariablesAction::SortCollections {
                        descending: ascending,
                    },
                    cx,
                );
            })),
    );
    header = header.child(
        div()
            .id(SharedString::from("variables-create-collection"))
            .debug_selector(|| "variables-create-collection".to_owned())
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("＋")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.run_variables_action(
                    VariablesAction::CreateCollection {
                        name: new_name.clone(),
                    },
                    cx,
                );
            })),
    );
    column = column.child(header);
    let move_state = Rc::clone(state);
    column = column.on_mouse_move(cx.listener(
        move |_host, event: &gpui::MouseMoveEvent, _window, _cx| {
            move_state.borrow_mut().collection_drag_at = Some(event.position);
        },
    ));
    let up_state = Rc::clone(state);
    let up_model = model.clone();
    column = column.on_mouse_up(
        gpui::MouseButton::Left,
        cx.listener(move |host, event: &gpui::MouseUpEvent, _window, cx| {
            // A scrub whose release the cell never saw (outside it) ends here,
            // without committing - the cell's own release came before this one.
            up_state.borrow_mut().scrub = None;
            let moved = {
                let mut state = up_state.borrow_mut();
                let rows = state.collection_drag_rows.clone();
                let Some(drag) = state.collection_drag.as_mut() else {
                    return;
                };
                let Some(from) = drag.dragging() else {
                    return;
                };
                let target = drop_slot(&rows, from, event.position, ListOrder::Model);
                drag.cancel();
                target.map(|(to, _)| ListMove { from, to })
            };
            if let Some(moved) = moved {
                let order: Vec<String> = up_model
                    .collections
                    .iter()
                    .map(|collection| collection.id.clone())
                    .collect();
                if let Some(action) = VariablesModel::moved_collection(&order, moved) {
                    host.run_variables_action(action, cx);
                }
            }
        }),
    );
    // The line a drop would show, from the drag's own frame.
    let drop_line = {
        let mut state = state.borrow_mut();
        let at = state.collection_drag_at;
        let rows = std::mem::take(&mut state.collection_drag_rows);
        let mut drag = state
            .collection_drag
            .take()
            .unwrap_or_else(|| ListDrag::in_order("variables-collections"));
        drag.begin_frame(Pointer {
            position: at,
            state: if drag.dragging().is_some() {
                PointerState::Down
            } else {
                PointerState::Up
            },
        });
        let dragging = drag.dragging();
        state.collection_drag = Some(drag);
        dragging.and_then(|from| {
            let (_, y) = drop_slot(&rows, from, at?, ListOrder::Model)?;
            let span = rows
                .iter()
                .map(|(_, row)| *row)
                .reduce(|a, b| a.union(&b))?;
            Some(InsertionLine {
                x0: span.left() + px(8.0),
                x1: span.right() - px(8.0),
                y: y - span.top(),
            })
        })
    };
    for collection in &model.collections {
        column = column.child(collection_row(model, collection, state, cx));
        if current_collection(model, state).map(|c| c.id.as_str()) == Some(collection.id.as_str()) {
            column = column.child(group_rows(model, collection, state, cx));
        }
    }
    if let Some(line) = drop_line {
        column = column.child(insertion_line(line));
    }
    column.into_any_element()
}

/// One collection: its name, how many variables it holds, and the way to
/// change it.
fn collection_row<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let selected =
        current_collection(model, state).map(|c| c.id.as_str()) == Some(collection.id.as_str());
    let count = collection.variables.len();
    let mut row = div()
        .id(SharedString::from(format!(
            "variables-collection-{}",
            collection.id
        )))
        .debug_selector(move || format!("variables-collection-{}", collection.id))
        .flex()
        .items_center()
        .gap_2()
        .px(px(6.0))
        .py(px(6.0))
        .rounded_md()
        .bg(if selected {
            rgb(theme::tokens_now().hover)
        } else {
            rgba(0x00000000)
        })
        .text_xs()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .relative();
    let position = model
        .collections
        .iter()
        .position(|candidate| candidate.id == collection.id)
        .unwrap_or(0);
    let down_state = Rc::clone(state);
    let extent_state = Rc::clone(state);
    row = row
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |_host, event: &gpui::MouseDownEvent, _window, _cx| {
                let mut state = down_state.borrow_mut();
                state.collection_drag_at = Some(event.position);
                if let Some(drag) = state.collection_drag.as_mut() {
                    drag.begin(position);
                }
            }),
        )
        .child(
            canvas(
                move |bounds, _window, _app| {
                    extent_state
                        .borrow_mut()
                        .collection_drag_rows
                        .push((position, bounds));
                    bounds
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
    let name = collection.name.clone();
    let shared = Rc::clone(state);
    let id = collection.id.clone();
    let renaming = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| {
                draft.field == VariableField::CollectionName
                    && draft.collection.as_deref() == Some(collection.id.as_str())
            })
            .map(|draft| draft.text.clone())
    };
    if let Some(text) = renaming {
        // The rename, drawn where the name was: the field takes the keys.
        row = row.child(draft_field(
            format!("variables-collection-{}-rename-field", collection.id),
            text,
            state,
            cx,
        ));
    } else {
        let shared = Rc::clone(state);
        let collection_id = collection.id.clone();
        let seed = name.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "variables-collection-{}-name",
                    collection.id
                )))
                .debug_selector(move || format!("variables-collection-{}-name", collection.id))
                .flex_1()
                .text_color(rgb(theme::tokens_now().text))
                .child(name.clone())
                // A double click renames, as the reference's list does.
                .on_click(
                    cx.listener(move |host, event: &gpui::ClickEvent, window, cx| {
                        if event.click_count() < 2 {
                            return;
                        }
                        shared.borrow_mut().menu = None;
                        open_rename(
                            host,
                            &shared,
                            VariableDraft {
                                field: VariableField::CollectionName,
                                text: seed.clone(),
                                collection: Some(collection_id.clone()),
                                ..VariableDraft::default()
                            },
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }
    row = row
        .child(
            div()
                .id(SharedString::from(format!(
                    "variables-collection-{}-count",
                    collection.id
                )))
                .debug_selector(move || format!("variables-collection-{}-count", collection.id))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(count.to_string()),
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                if state.collection.as_deref() != Some(id.as_str()) {
                    state.group = None;
                    state.query.clear();
                }
                state.collection = Some(id.clone());
                state.menu = None;
            }
            cx.notify();
        }));
    // The way to change the collection: rename it, or delete it.
    row = row.child(menu_button(
        &format!("variables-collection-{}-menu", collection.id),
        &format!("variables-collection-{}-menu", collection.id),
        state,
        VariablesMenu::Collection(collection.id.clone()),
        cx,
    ));
    let collection_menu_open =
        state.borrow().menu == Some(VariablesMenu::Collection(collection.id.clone()));
    if collection_menu_open {
        row = row.child(collection_menu(model, collection, state, cx));
    }
    row.into_any_element()
}

/// The actions on a collection: rename it, or delete it.
fn collection_menu<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    let id = collection.id.clone();
    let name = collection.name.clone();
    let shared = Rc::clone(state);
    menu = menu.child(
        div()
            .id(SharedString::from(format!(
                "variables-collection-{}-rename",
                collection.id
            )))
            .debug_selector(move || format!("variables-collection-{}-rename", collection.id))
            .px(px(6.0))
            .py(px(5.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Rename")
            .on_click(cx.listener(move |host, _event, window, cx| {
                shared.borrow_mut().menu = None;
                open_rename(
                    host,
                    &shared,
                    VariableDraft {
                        field: VariableField::CollectionName,
                        text: name.clone(),
                        collection: Some(id.clone()),
                        ..VariableDraft::default()
                    },
                    window,
                    cx,
                );
            })),
    );
    // Where it is in the list decides whether it can move.
    if let Some(index) = model.collections.iter().position(|c| c.id == collection.id) {
        let before = |at: usize| model.collections.get(at).map(|c| c.id.clone());
        if index > 0 {
            menu = menu.child(menu_item(
                &format!("variables-collection-{}-up", collection.id),
                "Move up",
                VariablesAction::MoveCollection {
                    collection: collection.id.clone(),
                    before: before(index - 1),
                },
                cx,
            ));
        }
        if index + 1 < model.collections.len() {
            menu = menu.child(menu_item(
                &format!("variables-collection-{}-down", collection.id),
                "Move down",
                VariablesAction::MoveCollection {
                    collection: collection.id.clone(),
                    before: before(index + 2),
                },
                cx,
            ));
        }
    }
    menu = menu.child(menu_item(
        &format!("variables-collection-{}-extend", collection.id),
        "Extend collection",
        VariablesAction::ExtendCollection {
            collection: collection.id.clone(),
        },
        cx,
    ));
    let id = collection.id.clone();
    menu = menu.child(menu_item(
        &format!("variables-collection-{}-delete", collection.id),
        "Delete collection",
        VariablesAction::DeleteCollection { collection: id },
        cx,
    ));
    menu.into_any_element()
}

/// The draft that renames group `group`: its last part edits, and every variable
/// under it moves with it.
fn group_rename_draft(
    model: &VariablesModel,
    collection: &VariableCollection,
    group: &str,
    label: &str,
) -> VariableDraft {
    let prefix = format!("{group}/");
    let renames = model
        .variables_in(&collection.id)
        .into_iter()
        .filter(|variable| variable.name.starts_with(&prefix))
        .map(|variable| {
            (
                variable.id.clone(),
                variable
                    .name
                    .strip_prefix(&prefix)
                    .unwrap_or(&variable.name)
                    .to_owned(),
            )
        })
        .collect();
    VariableDraft {
        field: VariableField::GroupName,
        text: label.to_owned(),
        collection: Some(collection.id.clone()),
        mode: Some(group.to_owned()),
        renames,
        ..VariableDraft::default()
    }
}

/// The actions on a group: rename it, or delete it.
fn group_menu<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    group: &str,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let prefix = format!("{group}/");
    let members: Vec<&VariableEntry> = model
        .variables_in(&collection.id)
        .into_iter()
        .filter(|variable| variable.name.starts_with(&prefix))
        .collect();
    let variables: Vec<String> = members.iter().map(|variable| variable.id.clone()).collect();
    let mut menu = menu_box();
    // Renaming a group renames every variable under it, in one undo step.
    let shared = Rc::clone(state);
    let group = group.to_owned();
    let label = group.rsplit('/').next().unwrap_or(&group).to_owned();
    let selector_group = group.clone();
    let rename_draft = group_rename_draft(model, collection, &group, &label);
    menu = menu.child(
        div()
            .id(SharedString::from(format!(
                "variables-group-{group}-rename"
            )))
            .debug_selector(move || format!("variables-group-{selector_group}-rename"))
            .px(px(6.0))
            .py(px(5.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Rename group")
            .on_click(cx.listener(move |host, _event, window, cx| {
                shared.borrow_mut().menu = None;
                open_rename(host, &shared, rename_draft.clone(), window, cx);
            })),
    );
    let groups: Vec<String> = model
        .groups(&collection.id)
        .into_iter()
        .map(|group| group.path)
        .collect();
    let names: Vec<&str> = members
        .iter()
        .map(|variable| variable.name.as_str())
        .collect();
    let copy = duplicated_path(&group, &groups, &names);
    menu = menu.child(menu_item(
        &format!("variables-group-{group}-duplicate"),
        "Duplicate group",
        VariablesAction::DuplicateGroup {
            group: group.clone(),
            copy,
            members: members
                .iter()
                .map(|variable| (variable.id.clone(), variable.name.clone()))
                .collect(),
        },
        cx,
    ));
    // Where a drop would take it: the top level and the other groups.
    let onto = std::iter::once(String::new()).chain(groups.iter().cloned());
    for target in onto {
        let Some((to, moves)) = group_drop(&members, &group, &target) else {
            continue;
        };
        let label = if target.is_empty() {
            "Move to All variables".to_owned()
        } else {
            format!("Move to {target}")
        };
        let slug = if target.is_empty() {
            "all".to_owned()
        } else {
            target.replace('/', "-")
        };
        menu = menu.child(menu_item(
            &format!("variables-group-{group}-move-to-{slug}"),
            &label,
            VariablesAction::MoveGroup {
                group: group.clone(),
                to,
                moves,
            },
            cx,
        ));
    }
    for (label, descending) in [("Sort A to Z", false), ("Sort Z to A", true)] {
        menu = menu.child(menu_item(
            &format!("variables-group-{group}-sort-{descending}"),
            label,
            VariablesAction::SortVariables {
                collection: collection.id.clone(),
                group: group.clone(),
                descending,
            },
            cx,
        ));
    }
    menu = menu.child(menu_item(
        &format!("variables-group-{group}-delete"),
        "Delete group",
        VariablesAction::DeleteGroup {
            collection: collection.id.clone(),
            group: group.clone(),
            variables,
        },
        cx,
    ));
    menu.into_any_element()
}

/// The groups of the collection that is shown, and the way to filter by one.
fn group_rows<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // The rows record themselves again this frame: last frame's go first, or a
    // drop could read bounds that have moved.
    state.borrow_mut().group_drag_rows.clear();
    let groups = model.groups(&collection.id);
    if groups.is_empty() {
        return div().into_any_element();
    }
    let mut column = div().flex().flex_col().gap_1();
    let total = collection.variables.len();
    column = column.child(group_row(
        model,
        collection,
        None,
        "All variables",
        total,
        0,
        state,
        cx,
    ));
    for (index, group) in groups.iter().enumerate() {
        column = column.child(group_row(
            model,
            collection,
            Some(group.path.clone()),
            &group.label,
            group.count,
            index + 1,
            state,
            cx,
        ));
    }
    let move_state = Rc::clone(state);
    column = column.on_mouse_move(cx.listener(
        move |_host, event: &gpui::MouseMoveEvent, _window, _cx| {
            move_state.borrow_mut().group_drag_at = Some(event.position);
        },
    ));
    let up_state = Rc::clone(state);
    let up_model = model.clone();
    let up_collection = collection.clone();
    column = column.on_mouse_up(
        gpui::MouseButton::Left,
        cx.listener(move |host, event: &gpui::MouseUpEvent, _window, cx| {
            let from = {
                let mut state = up_state.borrow_mut();
                let Some(drag) = state.group_drag.as_mut() else {
                    return;
                };
                let from = drag.dragging();
                drag.cancel();
                from
            };
            let Some(from) = from else {
                return;
            };
            // The row under the pointer is what it drops onto.
            let rows = up_state.borrow().group_drag_rows.clone();
            let Some((index, _)) = rows
                .iter()
                .find(|(_, bounds)| bounds.contains(&event.position))
            else {
                return;
            };
            let paths: Vec<String> = std::iter::once(String::new())
                .chain(
                    up_model
                        .groups(&up_collection.id)
                        .into_iter()
                        .map(|group| group.path),
                )
                .collect();
            let (Some(group), Some(onto)) = (paths.get(from), paths.get(*index)) else {
                return;
            };
            if group.is_empty() {
                return;
            }
            let prefix = format!("{group}/");
            let members: Vec<&VariableEntry> = up_model
                .variables_in(&up_collection.id)
                .into_iter()
                .filter(|variable| variable.name.starts_with(&prefix))
                .collect();
            if let Some((to, moves)) = group_drop(&members, group, onto) {
                host.run_variables_action(
                    VariablesAction::MoveGroup {
                        group: group.clone(),
                        to,
                        moves,
                    },
                    cx,
                );
            }
        }),
    );
    column.into_any_element()
}

/// One group row: the group's name, how many variables are in it, and the way
/// to change it.
#[expect(
    clippy::too_many_arguments,
    reason = "a row reads independent pieces of the group list"
)]
fn group_row<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    group: Option<String>,
    label: &str,
    count: usize,
    position: usize,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let selected = state.borrow().group.as_deref() == group.as_deref();
    let key = group.clone().unwrap_or_default();
    let row_key = key.clone();
    let count_key = key.clone();
    let menu_key = key.clone();
    let mut row = div()
        .id(SharedString::from(format!("variables-group-{key}")))
        .debug_selector(move || format!("variables-group-{row_key}"))
        .flex()
        .items_center()
        .gap_2()
        .pl(px(6.0
            + 12.0
                * group
                    .as_deref()
                    .map(|g| g.matches('/').count())
                    .unwrap_or(0) as f32))
        .pr(px(6.0))
        .py(px(4.0))
        .rounded_md()
        .bg(if selected {
            rgb(theme::tokens_now().hover)
        } else {
            rgba(0x00000000)
        })
        .text_xs()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .relative();
    // The row is what a group drag starts on (All variables is not a group), and it
    // records its bounds for the drop.
    let draggable = group.is_some();
    let down_state = Rc::clone(state);
    let extent_state = Rc::clone(state);
    row = row
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |_host, event: &gpui::MouseDownEvent, _window, _cx| {
                if !draggable {
                    return;
                }
                let mut state = down_state.borrow_mut();
                state.group_drag_at = Some(event.position);
                let drag = state
                    .group_drag
                    .get_or_insert_with(|| ListDrag::in_order("variables-groups"));
                drag.begin(position);
            }),
        )
        .child(
            canvas(
                move |bounds, _window, _app| {
                    extent_state
                        .borrow_mut()
                        .group_drag_rows
                        .push((position, bounds));
                    bounds
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
    let shared = Rc::clone(state);
    let chosen = group.clone();
    let renaming = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| {
                draft.field == VariableField::GroupName
                    && draft.collection.as_deref() == Some(collection.id.as_str())
                    && draft.mode.as_deref() == group.as_deref()
            })
            .map(|draft| draft.text.clone())
    };
    if let Some(text) = renaming {
        // The rename, drawn where the name was: the field takes the keys.
        row = row.child(draft_field(
            format!("variables-group-{key}-rename-field"),
            text,
            state,
            cx,
        ));
    } else if let Some(path) = group.clone() {
        let shared = Rc::clone(state);
        let draft = group_rename_draft(model, collection, &path, label);
        let name_key = key.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "variables-group-{name_key}-name"
                )))
                .debug_selector(move || format!("variables-group-{name_key}-name"))
                .flex_1()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label.to_owned())
                // A double click renames, as the reference's list does.
                .on_click(
                    cx.listener(move |host, event: &gpui::ClickEvent, window, cx| {
                        if event.click_count() < 2 {
                            return;
                        }
                        shared.borrow_mut().menu = None;
                        open_rename(host, &shared, draft.clone(), window, cx);
                    }),
                ),
        );
    } else {
        row = row.child(
            div()
                .flex_1()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label.to_owned()),
        );
    }
    row = row
        .child(
            div()
                .id(SharedString::from(format!("variables-group-{key}-count")))
                .debug_selector(move || format!("variables-group-{count_key}-count"))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(count.to_string()),
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.group = chosen.clone();
                state.menu = None;
            }
            cx.notify();
        }));
    // A group can be renamed and deleted; "All variables" is not a group.
    if let Some(path) = group.as_deref() {
        let shared = Rc::clone(state);
        let collection_id = collection.id.clone();
        let group_path = path.to_owned();
        row = row.child(
            div()
                .id(SharedString::from(format!("variables-group-{key}-menu")))
                .debug_selector(move || format!("variables-group-{menu_key}-menu"))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("⋯")
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    {
                        let mut state = shared.borrow_mut();
                        state.menu = Some(VariablesMenu::Group {
                            collection: collection_id.clone(),
                            group: group_path.clone(),
                        });
                        state.draft = None;
                    }
                    cx.notify();
                })),
        );
        let group_menu_open = state.borrow().menu
            == Some(VariablesMenu::Group {
                collection: collection.id.clone(),
                group: path.to_owned(),
            });
        if group_menu_open {
            row = row.child(group_menu(model, collection, path, state, cx));
        }
    }
    row.into_any_element()
}

/// The table: the search, the modes, and the variables.
fn table<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div().flex().flex_col().gap_2();
    let create_state = Rc::clone(state);
    column = column.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().child(search_field(state, cx)))
            .child(sort_chip(collection, state, cx))
            .child(
                div()
                    .id(SharedString::from("variables-create-variable-top"))
                    .debug_selector(|| "variables-create-variable-top".to_owned())
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded_sm()
                    .bg(rgb(theme::tokens_now().bg))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child("+ Create variable")
                    .on_click(cx.listener(move |_host, _, _, cx| {
                        {
                            let mut state = create_state.borrow_mut();
                            state.menu = if state.menu == Some(VariablesMenu::CreateVariable) {
                                None
                            } else {
                                Some(VariablesMenu::CreateVariable)
                            };
                            state.draft = None;
                        }
                        cx.notify();
                    })),
            ),
    );
    if state.borrow().menu == Some(VariablesMenu::Sort) {
        column = column.child(sort_menu(collection, state, cx));
    }
    if let Some(menu) = create_variable_menu(model, collection, state, cx) {
        column = column.child(menu);
    }
    column = column.child(modes_strip(model, collection, state, cx));
    {
        let groups: Vec<String> = model
            .groups(&collection.id)
            .into_iter()
            .map(|group| group.path)
            .collect();
        let modes: Vec<String> = collection
            .modes
            .iter()
            .map(|mode| mode.id.clone())
            .collect();
        state.borrow_mut().settle(&groups, &modes);
    }
    let query = state.borrow().filter().to_owned();
    let group = state.borrow().group.clone();
    let mut variables = model.visible_variables(&collection.id, group.as_deref(), &query);
    VariablesModel::sort_rows(&mut variables, state.borrow().sort.as_ref());
    if variables.is_empty() && !query.trim().is_empty() {
        let selector = format!("variables-empty-{NO_MATCHING_VARIABLES}");
        column = column.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(NO_MATCHING_VARIABLES.to_owned()),
        );
    }
    let order: Rc<Vec<String>> = Rc::new(
        variables
            .iter()
            .map(|variable| variable.id.clone())
            .collect(),
    );
    // The state keeps what the table shows: Alt+Up/Down steps the selected
    // variable through these rows, of this collection.
    {
        let mut state = state.borrow_mut();
        state.shown = order.as_ref().clone();
        state.shown_collection = Some(collection.clone());
    }
    // The row drag: the pointer the rows' listeners kept, and the line a drop would show.
    let drop_line = {
        let mut state = state.borrow_mut();
        // A drag ends when the list it measured is filtered or sorted: the rows
        // it recorded are not the rows shown any more.
        if state.sort.is_some() || !state.filter().trim().is_empty() {
            if let Some(drag) = state.drag.as_mut() {
                drag.cancel();
            }
        }
        let at = state.drag_at;
        let rows = std::mem::take(&mut state.drag_rows);
        let mut drag = state
            .drag
            .take()
            .unwrap_or_else(|| ListDrag::in_order("variables"));
        drag.begin_frame(Pointer {
            position: at,
            state: if drag.dragging().is_some() {
                PointerState::Down
            } else {
                PointerState::Up
            },
        });
        let dragging = drag.dragging();
        state.drag = Some(drag);
        dragging.and_then(|from| {
            let (_, y) = drop_slot(&rows, from, at?, ListOrder::Model)?;
            let span = rows
                .iter()
                .map(|(_, row)| *row)
                .reduce(|a, b| a.union(&b))?;
            Some(InsertionLine {
                x0: span.left() + px(8.0),
                x1: span.right() - px(8.0),
                y: y - span.top(),
            })
        })
    };
    let mut rows_column = div()
        .id("variables-rows")
        .flex()
        .flex_col()
        .gap_1()
        .relative();
    let mut group_seen: Option<&str> = None;
    for (index, variable) in variables.into_iter().enumerate() {
        let group = variable.group();
        if group_seen != Some(group) {
            group_seen = Some(group);
            if !group.is_empty() {
                let selector = format!("variables-group-header-{group}");
                rows_column = rows_column.child(
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector.clone())
                        .px(px(6.0))
                        .py(px(4.0))
                        .text_xs()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(group.to_owned()),
                );
            }
        }
        let card = variable_card(model, collection, variable, &order, state, cx);
        // The row is what a drag starts on, and it records its bounds for the drop.
        let down_state = Rc::clone(state);
        let extent_state = Rc::clone(state);
        let name = variable.name.clone();
        rows_column = rows_column.child(
            div()
                .relative()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |_host, event: &gpui::MouseDownEvent, _window, _cx| {
                        let mut state = down_state.borrow_mut();
                        state.drag_at = Some(event.position);
                        if let Some(drag) = state.drag.as_mut() {
                            drag.begin(index);
                        }
                    }),
                )
                .child(card)
                .child(
                    canvas(
                        move |bounds, _window, _app| {
                            let mut state = extent_state.borrow_mut();
                            state.drag_rows.push((index, bounds));
                            if let Some(drag) = state.drag.as_mut() {
                                drag.row_by(index, bounds, || name.clone());
                            }
                            bounds
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
        );
    }
    if let Some(line) = drop_line {
        rows_column = rows_column.child(insertion_line(line));
    }
    let move_state = Rc::clone(state);
    rows_column = rows_column.on_mouse_move(cx.listener(
        move |_host, event: &gpui::MouseMoveEvent, _window, _cx| {
            move_state.borrow_mut().drag_at = Some(event.position);
        },
    ));
    column = column.child(rows_column);
    column = column.child(create_variable_row(state, cx));
    // A click on the empty space below the rows clears the selection, as the reference's does.
    let clear_state = Rc::clone(state);
    column = column.child(
        div()
            .id("variables-empty-space")
            .debug_selector(|| "variables-empty-space".to_owned())
            .flex_1()
            .min_h(px(24.0))
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                let mut state = clear_state.borrow_mut();
                state.selected.clear();
                state.anchor = None;
                cx.notify();
            })),
    );
    column.into_any_element()
}

/// The search field.
fn search_field<T: VariablesHost>(
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let draft = state
        .borrow()
        .draft
        .as_ref()
        .filter(|draft| draft.field == VariableField::Search)
        .map(|draft| draft.text.clone());
    let shown = draft.unwrap_or_else(|| {
        let query = state.borrow().query.clone();
        if query.is_empty() {
            "Search".to_owned()
        } else {
            query
        }
    });
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from("variables-search"))
        .debug_selector(|| "variables-search".to_owned())
        .flex()
        .items_center()
        .px(px(8.0))
        .py(px(7.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_text()
        .child(shown)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.draft = Some(VariableDraft {
                    field: VariableField::Search,
                    text: state.query.clone(),
                    ..VariableDraft::default()
                });
            }
            cx.notify();
        }))
        .into_any_element()
}

/// The order button: the table's order, and a click for the next.
fn sort_chip<T: VariablesHost>(
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let sort = state.borrow().sort.clone();
    let word = sort
        .as_ref()
        .map_or_else(|| "Custom".to_owned(), |sort| sort.label(collection));
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from("variables-sort"))
        .debug_selector(|| "variables-sort".to_owned())
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(word)
        .on_click(cx.listener(move |_host, _, _, cx| {
            {
                let mut state = shared.borrow_mut();
                state.menu = if state.menu == Some(VariablesMenu::Sort) {
                    None
                } else {
                    Some(VariablesMenu::Sort)
                };
            }
            cx.notify();
        }))
}

/// The table's order: the stored one, by name, by a mode's values, or the other way round.
fn sort_menu<T: VariablesHost>(
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let current = state.borrow().sort.clone();
    let mut menu = menu_box();
    menu = menu.child(sort_item(
        "variables-sort-custom",
        "Custom order",
        None,
        state,
        cx,
    ));
    menu = menu.child(sort_item(
        "variables-sort-name",
        "Name",
        Some(Sort::NAME),
        state,
        cx,
    ));
    for mode in &collection.modes {
        let sort = Sort {
            mode: Some(mode.id.clone()),
            descending: false,
        };
        menu = menu.child(sort_item(
            &format!("variables-sort-{}", mode.id),
            &mode.name,
            Some(sort),
            state,
            cx,
        ));
    }
    if let Some(sort) = &current {
        menu = menu.child(sort_item(
            "variables-sort-reverse",
            "Reverse",
            Some(sort.reversed()),
            state,
            cx,
        ));
    }
    menu.into_any_element()
}

/// One row of the sort menu: the order it sets, checked when it is the current one.
fn sort_item<T: VariablesHost>(
    selector: &str,
    label: &str,
    sort: Option<Sort>,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let shared = Rc::clone(state);
    let checked = shared.borrow().sort == sort;
    let debug = selector.to_owned();
    div()
        .id(SharedString::from(selector.to_owned()))
        .debug_selector(move || debug.clone())
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(if checked {
            format!("✓ {label}")
        } else {
            format!("  {label}")
        })
        .on_click(cx.listener(move |_host, _, _, cx| {
            {
                let mut state = shared.borrow_mut();
                state.sort = sort.clone();
                state.menu = None;
            }
            cx.notify();
        }))
        .into_any_element()
}

/// The modes: figcraft's header row, as a strip of the collection's modes.
fn modes_strip<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut row = div().flex().flex_wrap().items_center().gap_1();
    let name_shared = Rc::clone(state);
    let name_descending = state
        .borrow()
        .sort
        .as_ref()
        .filter(|sort| sort.mode.is_none())
        .map(|sort| sort.descending);
    row = row.child(
        div()
            .id("variables-sort-name")
            .debug_selector(|| "variables-sort-name".to_owned())
            .flex()
            .items_center()
            .px(px(6.0))
            .py(px(4.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .child(match name_descending {
                Some(true) => "Name ↓",
                Some(false) => "Name ↑",
                None => "Name",
            })
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                let mut state = name_shared.borrow_mut();
                state.sort_before = state.sort.clone();
                state.sort = Some(Sort::clicked(state.sort.as_ref(), None));
                cx.notify();
            })),
    );
    for (index, mode) in collection.modes.iter().enumerate() {
        let mut chip = div()
            .id(SharedString::from(format!("variables-mode-{}", mode.id)))
            .debug_selector(move || format!("variables-mode-{}", mode.id))
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.0))
            .py(px(4.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary));
        let name = mode.name.clone();
        let renaming = {
            let state = state.borrow();
            state
                .draft
                .as_ref()
                .filter(|draft| {
                    draft.field == VariableField::ModeName
                        && draft.collection.as_deref() == Some(collection.id.as_str())
                        && draft.mode.as_deref() == Some(mode.id.as_str())
                })
                .map(|draft| draft.text.clone())
        };
        if let Some(text) = renaming {
            // The rename, drawn where the name was: the field takes the keys.
            chip = chip.child(draft_field(
                format!("variables-mode-{}-rename-field", mode.id),
                text,
                state,
                cx,
            ));
        } else {
            let shared = Rc::clone(state);
            let mode_id = mode.id.clone();
            let collection_id = collection.id.clone();
            let draft_text = name.clone();
            chip = chip.child(
                div()
                    .id(SharedString::from(format!(
                        "variables-mode-{}-name",
                        mode.id
                    )))
                    .debug_selector(move || format!("variables-mode-{}-name", mode.id))
                    .child(name)
                    // A click sorts by the mode (again: the other way round); a double
                    // click renames, putting the sort back first, as the reference's header.
                    .on_click(
                        cx.listener(move |host, event: &gpui::ClickEvent, window, cx| {
                            if event.click_count() < 2 {
                                let mut state = shared.borrow_mut();
                                state.sort_before = state.sort.clone();
                                state.sort =
                                    Some(Sort::clicked(state.sort.as_ref(), Some(&mode_id)));
                                cx.notify();
                                return;
                            }
                            {
                                let mut state = shared.borrow_mut();
                                state.menu = None;
                                state.sort = state.sort_before.take();
                            }
                            open_rename(
                                host,
                                &shared,
                                VariableDraft {
                                    field: VariableField::ModeName,
                                    text: draft_text.clone(),
                                    collection: Some(collection_id.clone()),
                                    mode: Some(mode_id.clone()),
                                    ..VariableDraft::default()
                                },
                                window,
                                cx,
                            );
                        }),
                    ),
            );
        }
        // The way to change the mode: rename it, duplicate it, move it, delete
        // it, or make it the default.
        chip = chip.child(menu_button(
            &format!("variables-mode-{}-menu", mode.id),
            &format!("variables-mode-{}-menu", mode.id),
            state,
            VariablesMenu::Mode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
            },
            cx,
        ));
        let mode_menu_open = state.borrow().menu
            == Some(VariablesMenu::Mode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
            });
        if mode_menu_open {
            chip = chip.child(mode_menu(collection, mode, index, state, cx));
        }
        row = row.child(chip);
    }
    // The way to add a mode. An extended collection has the modes of the
    // collection it extends, and the engine refuses a mode edit on one.
    if collection.modes_editable() {
        let collection_id = collection.id.clone();
        let new_name = model.next_mode_name(&collection_id);
        row = row.child(
            div()
                .id(SharedString::from("variables-add-mode"))
                .debug_selector(|| "variables-add-mode".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("＋")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    host.run_variables_action(
                        VariablesAction::AddMode {
                            collection: collection_id.clone(),
                            name: new_name.clone(),
                            from: None,
                        },
                        cx,
                    );
                })),
        );
    }
    row.into_any_element()
}

/// The actions on a mode: rename it, duplicate it, move it, make it the
/// default, or delete it.
///
/// The enable/disable behaviour is figcraft's: the first column is the default
/// mode, so it cannot be moved left and cannot be made the default again; the
/// last column cannot be moved right; and a collection keeps at least one
/// mode, so the last one cannot be deleted.
fn mode_menu<T: VariablesHost>(
    collection: &VariableCollection,
    mode: &VariableMode,
    index: usize,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    // An extended collection has the modes of the collection it extends, and
    // the engine refuses a mode edit on one.
    if !collection.modes_editable() {
        return menu.into_any_element();
    }
    let id = mode.id.clone();
    let name = mode.name.clone();
    let shared = Rc::clone(state);
    let collection_id = collection.id.clone();
    let selector_mode = mode.id.clone();
    menu = menu.child(
        div()
            .id(SharedString::from(format!(
                "variables-mode-{}-rename",
                mode.id
            )))
            .debug_selector(move || format!("variables-mode-{selector_mode}-rename"))
            .px(px(6.0))
            .py(px(5.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Rename mode")
            .on_click(cx.listener(move |host, _event, window, cx| {
                shared.borrow_mut().menu = None;
                open_rename(
                    host,
                    &shared,
                    VariableDraft {
                        field: VariableField::ModeName,
                        text: name.clone(),
                        collection: Some(collection_id.clone()),
                        mode: Some(id.clone()),
                        ..VariableDraft::default()
                    },
                    window,
                    cx,
                );
            })),
    );
    // Duplicating a mode copies its values, the way the engine's own
    // `variable.addMode {from}` does.
    let copy = unique_name(&format!("{} copy", mode.name), |name| {
        collection.modes.iter().any(|other| other.name == name)
    });
    menu = menu.child(menu_item(
        &format!("variables-mode-{}-duplicate", mode.id),
        "Duplicate mode",
        VariablesAction::AddMode {
            collection: collection.id.clone(),
            name: copy,
            from: Some(mode.id.clone()),
        },
        cx,
    ));
    let last = collection.modes.len().saturating_sub(1);
    if index > 0 {
        menu = menu.child(menu_item(
            &format!("variables-mode-{}-default", mode.id),
            "Set as default",
            VariablesAction::MoveMode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
                to: 0,
            },
            cx,
        ));
        menu = menu.child(menu_item(
            &format!("variables-mode-{}-left", mode.id),
            "Move column left",
            VariablesAction::MoveMode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
                to: index - 1,
            },
            cx,
        ));
    }
    if index < last {
        menu = menu.child(menu_item(
            &format!("variables-mode-{}-right", mode.id),
            "Move column right",
            VariablesAction::MoveMode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
                to: index + 1,
            },
            cx,
        ));
    }
    if collection.modes.len() > 1 {
        menu = menu.child(menu_item(
            &format!("variables-mode-{}-delete", mode.id),
            "Delete mode",
            VariablesAction::RemoveMode {
                collection: collection.id.clone(),
                mode: mode.id.clone(),
            },
            cx,
        ));
    }
    menu.into_any_element()
}

/// One variable: its name, its type, and its value in each mode.
fn variable_card<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    variable: &VariableEntry,
    order: &Rc<Vec<String>>,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut card = div()
        .id(SharedString::from(format!("variables-row-{}", variable.id)))
        .debug_selector(move || format!("variables-row-{}", variable.id))
        .flex()
        .flex_col()
        .gap_1()
        .px(px(8.0))
        .py(px(7.0))
        .rounded_md()
        .bg(rgb(if state.borrow().selected.contains(&variable.id) {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().bg
        }))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs();
    // A click selects the row (Shift a range, Cmd/Ctrl one more), as the reference's table.
    {
        let shared = Rc::clone(state);
        let rows = Rc::clone(order);
        let id = variable.id.clone();
        card = card.on_click(cx.listener(move |_host, event: &gpui::ClickEvent, _, cx| {
            shared.borrow_mut().select_clicked(
                rows.as_slice(),
                &id,
                ClickMode::of(event.modifiers()),
            );
            cx.notify();
        }));
    }
    let mut header = div().flex().items_center().gap_2();
    header = header.child(kind_glyph(variable));
    let name = variable.leaf().to_owned();
    let renaming = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| {
                draft.field == VariableField::VariableName
                    && draft.variable.as_deref() == Some(variable.id.as_str())
            })
            .map(|draft| draft.text.clone())
    };
    if let Some(text) = renaming {
        // The rename, drawn where the name was: the field takes the keys.
        header = header.child(draft_field(
            format!("variables-row-{}-rename-field", variable.id),
            text,
            state,
            cx,
        ));
    } else {
        let shared = Rc::clone(state);
        let variable_id = variable.id.clone();
        let collection_id = collection.id.clone();
        let group = variable.group().to_owned();
        let seed = name.clone();
        header = header.child(
            div()
                .id(SharedString::from(format!(
                    "variables-row-{}-name",
                    variable.id
                )))
                .debug_selector(move || format!("variables-row-{}-name", variable.id))
                .flex_1()
                .text_color(rgb(theme::tokens_now().text))
                .child(name.clone())
                // A double click renames, as the reference's table row does.
                .on_click(
                    cx.listener(move |host, event: &gpui::ClickEvent, window, cx| {
                        if event.click_count() < 2 {
                            return;
                        }
                        shared.borrow_mut().menu = None;
                        open_rename(
                            host,
                            &shared,
                            VariableDraft {
                                field: VariableField::VariableName,
                                text: seed.clone(),
                                variable: Some(variable_id.clone()),
                                collection: Some(collection_id.clone()),
                                group: (!group.is_empty()).then(|| group.clone()),
                                ..VariableDraft::default()
                            },
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }
    // The variable's actions: edit it, rename it, reset its overrides,
    // duplicate it, delete it.
    header = header.child(menu_button(
        &format!("variables-row-{}-menu", variable.id),
        &format!("variables-row-{}-menu", variable.id),
        state,
        VariablesMenu::Variable(variable.id.clone()),
        cx,
    ));
    let variable_menu_open =
        state.borrow().menu == Some(VariablesMenu::Variable(variable.id.clone()));
    if variable_menu_open {
        header = header.child(variable_menu(model, collection, variable, state, cx));
    }
    card = card.child(header);
    for mode in &collection.modes {
        card = card.child(value_cell(model, variable, mode, state, cx));
    }
    // The variable's details, when they are open.
    let details_open = state.borrow().details.as_deref() == Some(variable.id.as_str());
    if details_open {
        card = card.child(details(variable, state, cx));
    }
    card.into_any_element()
}

/// The variables a row's bulk menu acts on: the selection in table order, leaving
/// out inherited variables (they change in their own collection), when `row` is
/// part of a selection of several.
fn bulk_ids(
    model: &VariablesModel,
    collection: &VariableCollection,
    selected: &[String],
    row: &str,
) -> Vec<String> {
    if selected.len() < 2 || !selected.iter().any(|id| id == row) {
        return Vec::new();
    }
    model
        .visible_variables(&collection.id, None, "")
        .iter()
        .map(|variable| variable.id.clone())
        .filter(|id| selected.contains(id))
        .filter(|id| {
            model
                .variable(id)
                .is_some_and(|variable| !variable.inherited())
        })
        .collect()
}

/// The actions on a variable.
///
/// The enable/disable behaviour is figcraft's: an inherited variable is named
/// and deleted in the collection it extends, so the panel does not offer
/// either; and "Reset overrides" is only there when there is an override to
/// reset.
fn variable_menu<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    variable: &VariableEntry,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    // The variable's details.
    let id = variable.id.clone();
    let shared = Rc::clone(state);
    menu = menu.child(
        div()
            .id(SharedString::from(format!(
                "variables-row-{}-details",
                variable.id
            )))
            .debug_selector(move || format!("variables-row-{}-details", variable.id))
            .px(px(6.0))
            .py(px(5.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Edit variable")
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.menu = None;
                    state.details = Some(id.clone());
                }
                cx.notify();
            })),
    );
    // Renaming: an inherited variable's name is the inherited one's.
    if !variable.inherited() {
        let name = variable.leaf().to_owned();
        let group = variable.group().to_owned();
        let shared = Rc::clone(state);
        let id = variable.id.clone();
        menu = menu.child(
            div()
                .id(SharedString::from(format!(
                    "variables-row-{}-rename",
                    variable.id
                )))
                .debug_selector(move || format!("variables-row-{}-rename", variable.id))
                .px(px(6.0))
                .py(px(5.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("Rename")
                .on_click(cx.listener(move |host, _event, window, cx| {
                    shared.borrow_mut().menu = None;
                    open_rename(
                        host,
                        &shared,
                        VariableDraft {
                            field: VariableField::VariableName,
                            text: name.clone(),
                            variable: Some(id.clone()),
                            group: (!group.is_empty()).then(|| group.clone()),
                            ..VariableDraft::default()
                        },
                        window,
                        cx,
                    );
                })),
        );
    }
    if !variable.overrides.is_empty() {
        menu = menu.child(menu_item(
            &format!("variables-row-{}-reset", variable.id),
            "Reset overrides",
            VariablesAction::ResetOverride {
                variable: variable.id.clone(),
                mode: None,
            },
            cx,
        ));
    }
    menu = menu.child(menu_item(
        &format!("variables-row-{}-duplicate", variable.id),
        "Duplicate",
        VariablesAction::DuplicateVariable {
            variable: variable.id.clone(),
        },
        cx,
    ));
    // The rows a bulk menu acts on: the selection, when this row is part of several.
    let bulk: Vec<String> = {
        let state = state.borrow();
        bulk_ids(model, collection, &state.selected, &variable.id)
    };
    if bulk.len() > 1 {
        let count = bulk.len();
        menu = menu.child(menu_item(
            &format!("variables-row-{}-bulk-delete", variable.id),
            &format!("Delete {count} variables"),
            VariablesAction::Batch {
                label: "Delete variables".to_owned(),
                steps: VariablesModel::delete_steps(&bulk),
            },
            cx,
        ));
        let shared = Rc::clone(state);
        let editing = bulk.clone();
        let selector = format!("variables-row-{}-bulk-edit", variable.id);
        menu = menu.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector({
                    let selector = selector.clone();
                    move || selector.clone()
                })
                .px(px(6.0))
                .py(px(5.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("Edit variables")
                .on_click(cx.listener(move |_host, _, _, cx| {
                    {
                        let mut state = shared.borrow_mut();
                        state.bulk_edit = Some(editing.clone());
                        state.menu = None;
                    }
                    cx.notify();
                })),
        );
        if let Some(item) = new_group_item(
            model,
            &bulk,
            format!("variables-row-{}-bulk-new-group", variable.id),
            state,
            cx,
        ) {
            menu = menu.child(item);
        }
        for group in model.groups(&collection.id) {
            let steps = model.move_steps(&bulk, Some(&group.path));
            if steps.is_empty() {
                continue;
            }
            menu = menu.child(menu_item(
                &format!("variables-row-{}-bulk-{}", variable.id, group.path),
                &format!("Move to group {}", group.path),
                VariablesAction::Batch {
                    label: "Move variables".to_owned(),
                    steps,
                },
                cx,
            ));
        }
        let steps = model.move_steps(&bulk, None);
        if !steps.is_empty() {
            menu = menu.child(menu_item(
                &format!("variables-row-{}-bulk-out", variable.id),
                "Move out of any group",
                VariablesAction::Batch {
                    label: "Move variables".to_owned(),
                    steps,
                },
                cx,
            ));
        }
        // The scopes: every supported property, hidden from pickers, or just one.
        menu = menu.child(menu_item(
            &format!("variables-row-{}-bulk-scope-all", variable.id),
            "Scope: all supported properties",
            VariablesAction::Batch {
                label: "Change scope".to_owned(),
                steps: model.scope_steps(&bulk, None),
            },
            cx,
        ));
        menu = menu.child(menu_item(
            &format!("variables-row-{}-bulk-scope-none", variable.id),
            "Scope: hidden from pickers",
            VariablesAction::Batch {
                label: "Change scope".to_owned(),
                steps: model.scope_steps(&bulk, Some(&[])),
            },
            cx,
        ));
        for (scope, label) in model.bulk_scopes(&bulk) {
            menu = menu.child(menu_item(
                &format!("variables-row-{}-bulk-scope-{scope}", variable.id),
                &format!("Scope: only {label}"),
                VariablesAction::Batch {
                    label: "Change scope".to_owned(),
                    steps: model.scope_steps(&bulk, Some(&[scope])),
                },
                cx,
            ));
        }
    }
    // A new group under the one it is in, holding it.
    if let Some(item) = new_group_item(
        model,
        std::slice::from_ref(&variable.id),
        format!("variables-row-{}-new-group", variable.id),
        state,
        cx,
    ) {
        menu = menu.child(item);
    }
    // Up and down among the variable's own group, in the order the list shows.
    let order: Vec<String> = model
        .visible_variables(&collection.id, None, "")
        .iter()
        .map(|variable| variable.id.clone())
        .collect();
    for (label, down) in [("Move up", false), ("Move down", true)] {
        if let Some(params) = step_move(&order, collection, &variable.id, down) {
            let before = params["before"].as_str().map(str::to_owned);
            menu = menu.child(menu_item(
                &format!(
                    "variables-row-{}-move-{}",
                    variable.id,
                    if down { "down" } else { "up" }
                ),
                label,
                VariablesAction::MoveVariable {
                    variable: variable.id.clone(),
                    before,
                },
                cx,
            ));
        }
    }
    if !variable.inherited() {
        menu = menu.child(menu_item(
            &format!("variables-row-{}-delete", variable.id),
            "Delete variable",
            VariablesAction::DeleteVariable {
                variable: variable.id.clone(),
            },
            cx,
        ));
    }
    menu.into_any_element()
}

/// The "Move to new group" item for `ids` (in table order): it makes a group
/// under theirs, shows it, and selects them in it. One undo step (see
/// [`VariablesModel::new_group`]).
fn new_group_item<T: VariablesHost>(
    model: &VariablesModel,
    ids: &[String],
    selector: String,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> Option<AnyElement> {
    let (group, steps) = model.new_group(ids)?;
    let shared = Rc::clone(state);
    let moved = ids.to_vec();
    let debug = selector.clone();
    Some(
        div()
            .id(SharedString::from(selector))
            .debug_selector(move || debug.clone())
            .px(px(6.0))
            .py(px(5.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Move to new group")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.group = Some(group.clone());
                    // The new names may not match the search, which would hide them.
                    state.query.clear();
                    state.selected = moved.clone();
                    state.anchor = moved.first().cloned();
                    state.menu = None;
                }
                host.run_variables_action(
                    VariablesAction::Batch {
                        label: "Move variables".to_owned(),
                        steps: steps.clone(),
                    },
                    cx,
                );
            }))
            .into_any_element(),
    )
}

/// The type marker before a variable's name.
fn kind_glyph(variable: &VariableEntry) -> Div {
    match variable.kind {
        VariableType::Color => {
            let color = variable
                .resolved
                .values()
                .next()
                .and_then(|value| match value {
                    VariableValue::Color(color) => Some(*color),
                    _ => None,
                });
            swatch(color)
        }
        VariableType::Number => type_glyph("#"),
        VariableType::String => type_glyph("T"),
        VariableType::Boolean => type_glyph("◐"),
        VariableType::Easing => type_glyph("∿"),
    }
}

/// One type marker: a symbol in the fixed box the glyph column gives it.
fn type_glyph(symbol: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(14.0))
        .h(px(14.0))
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(symbol)
}

/// One value cell: the value, in one mode.
fn value_cell<T: VariablesHost>(
    model: &VariablesModel,
    variable: &VariableEntry,
    mode: &VariableMode,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut row = div().flex().items_center().gap_2().pl(px(4.0)).py(px(2.0));
    // An overridden value is marked, the way figcraft marks it: a bar down the
    // side of the cell, and the way to put the inherited value back.
    if variable.overridden(&mode.id) {
        let selector = format!("variables-value-{}-{}-override", variable.id, mode.id);
        row = row.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .w(px(2.0))
                .h(px(14.0))
                .rounded_sm()
                .bg(rgb(theme::tokens_now().accent)),
        );
    }
    row = row.child(
        div()
            .w(px(72.0))
            .flex_none()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .child(mode.name.clone()),
    );
    let Some(value) = variable.value_in(&mode.id) else {
        // The variable has no value in this mode: figcraft leaves the cell
        // empty, and so does this.
        return row.into_any_element();
    };
    match value {
        VariableValue::Alias(target) => {
            let name = model
                .variable(target)
                .map(|variable| variable.name.clone())
                .unwrap_or_else(|| MISSING_VARIABLE.to_owned());
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text))
                    .cursor_pointer()
                    .on_click({
                        let shared = Rc::clone(state);
                        let variable_id = variable.id.clone();
                        let mode_id = mode.id.clone();
                        cx.listener(move |_host, _event, _window, cx| {
                            let mut state = shared.borrow_mut();
                            state.menu = Some(VariablesMenu::Alias {
                                variable: variable_id.clone(),
                                mode: mode_id.clone(),
                            });
                            state.draft = None;
                            cx.notify();
                        })
                    })
                    .child("var")
                    .child(name),
            );
            // Detach the alias: keep the value it resolves to now.
            let resolved = variable.resolved.get(&mode.id).cloned();
            if let Some(resolved) = resolved {
                let variable_id = variable.id.clone();
                let mode_id = mode.id.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "variables-value-{}-{}-detach",
                            variable.id, mode.id
                        )))
                        .debug_selector(move || {
                            format!("variables-value-{}-{}-detach", variable.id, mode.id)
                        })
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .cursor_pointer()
                        .child("⊘")
                        .on_click(cx.listener(move |host, _event, _window, cx| {
                            host.run_variables_action(
                                VariablesAction::SetValue {
                                    variable: variable_id.clone(),
                                    mode: Some(mode_id.clone()),
                                    value: resolved.clone(),
                                },
                                cx,
                            );
                        })),
                );
            }
        }
        VariableValue::Color(color) => {
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            let hex = color.to_hex();
            let alpha = format!("{}%", (color.a * 100.0).round());
            let draft = state
                .borrow()
                .draft
                .as_ref()
                .filter(|draft| {
                    draft.field == VariableField::Value
                        && draft.variable.as_deref() == Some(variable.id.as_str())
                        && draft.mode.as_deref() == Some(mode.id.as_str())
                })
                .map(|draft| draft.text.clone());
            let shown = draft.unwrap_or_else(|| hex.clone());
            let shared = Rc::clone(state);
            let variable_id = variable.id.clone();
            let mode_id = mode.id.clone();
            let current = VariableValue::Color(*color);
            let alpha_variable = variable.id.clone();
            let alpha_mode = mode.id.clone();
            let swatch_shared = Rc::clone(state);
            let swatch_variable = variable.id.clone();
            let swatch_mode = mode.id.clone();
            let swatch_text = shown.clone();
            let swatch_current = current.clone();
            let alpha_open = state.borrow().menu
                == Some(VariablesMenu::Alpha {
                    variable: variable.id.clone(),
                    mode: mode.id.clone(),
                });
            row = row
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "variables-value-{}-{}-swatch",
                            variable.id, mode.id
                        )))
                        .debug_selector(move || {
                            format!("variables-value-{}-{}-swatch", variable.id, mode.id)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |_host, _event, _window, cx| {
                            let hosted = swatch_shared.borrow().color_state.clone();
                            match hosted {
                                // The picker, when the surface hosts one.
                                Some(color_state) => {
                                    color_state.borrow_mut().toggle(ColorTarget::Variable {
                                        id: swatch_variable.clone(),
                                        mode: swatch_mode.clone(),
                                    });
                                }
                                // Else the text draft, as before.
                                None => {
                                    let mut state = swatch_shared.borrow_mut();
                                    state.draft = Some(VariableDraft {
                                        field: VariableField::Value,
                                        text: swatch_text.clone(),
                                        variable: Some(swatch_variable.clone()),
                                        mode: Some(swatch_mode.clone()),
                                        kind: Some(VariableType::Color),
                                        current: Some(swatch_current.clone()),
                                        ..VariableDraft::default()
                                    });
                                }
                            }
                            cx.notify();
                        }))
                        .child(swatch(Some(*color))),
                )
                .child(
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector.clone())
                        .flex_1()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded_md()
                        .bg(rgb(theme::tokens_now().panel))
                        .border_1()
                        .border_color(rgb(theme::BORDER_SOFT))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .cursor_text()
                        .child(shown.clone())
                        .on_click(cx.listener(move |_host, _event, _window, cx| {
                            {
                                let mut state = shared.borrow_mut();
                                state.draft = Some(VariableDraft {
                                    field: VariableField::Value,
                                    text: shown.clone(),
                                    variable: Some(variable_id.clone()),
                                    mode: Some(mode_id.clone()),
                                    kind: Some(VariableType::Color),
                                    current: Some(current.clone()),
                                    ..VariableDraft::default()
                                });
                            }
                            cx.notify();
                        })),
                )
                .child({
                    let shared = Rc::clone(state);
                    let variable_id = variable.id.clone();
                    let mode_id = mode.id.clone();
                    div()
                        .id(SharedString::from(format!(
                            "variables-value-{}-{}-alpha",
                            variable.id, mode.id
                        )))
                        .debug_selector(move || {
                            format!("variables-value-{}-{}-alpha", alpha_variable, alpha_mode)
                        })
                        .flex_none()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .cursor_pointer()
                        .child(alpha)
                        .on_click(cx.listener(move |_host, _event, _window, cx| {
                            let mut state = shared.borrow_mut();
                            state.menu = if alpha_open {
                                None
                            } else {
                                Some(VariablesMenu::Alpha {
                                    variable: variable_id.clone(),
                                    mode: mode_id.clone(),
                                })
                            };
                            cx.notify();
                        }))
                });
            // The alpha is a rail of tenths (GPUI has no slider): a segment is its value.
            if alpha_open {
                let mut rail = div().flex().items_center().gap(px(1.0)).w(px(120.0));
                for step in 0..=10 {
                    let color = *color;
                    let variable_id = variable.id.clone();
                    let mode_id = mode.id.clone();
                    rail = rail.child(
                        div()
                            .id(SharedString::from(format!(
                                "variables-alpha-{}-{}-{step}",
                                variable.id, mode.id
                            )))
                            .debug_selector(move || {
                                format!("variables-alpha-{}-{}-{step}", variable.id, mode.id)
                            })
                            .flex_1()
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(if step as f32 / 10.0 <= color.a {
                                theme::tokens_now().accent
                            } else {
                                theme::BORDER_SOFT
                            }))
                            .cursor_pointer()
                            .on_click(cx.listener(move |host, _event, _window, cx| {
                                host.run_variables_action(
                                    VariablesAction::SetValue {
                                        variable: variable_id.clone(),
                                        mode: Some(mode_id.clone()),
                                        value: VariableValue::Color(
                                            color.with_alpha(step as f32 / 10.0),
                                        ),
                                    },
                                    cx,
                                );
                            })),
                    );
                }
                row = row.child(rail);
            }
        }
        VariableValue::Number(number) => {
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            let text = figcraft_doc::trim_num(*number);
            let draft = state
                .borrow()
                .draft
                .as_ref()
                .filter(|draft| {
                    draft.field == VariableField::Value
                        && draft.variable.as_deref() == Some(variable.id.as_str())
                        && draft.mode.as_deref() == Some(mode.id.as_str())
                })
                .map(|draft| draft.text.clone());
            // A scrub in progress on this cell shows the value it has reached.
            let scrubbing = state
                .borrow()
                .scrub
                .clone()
                .filter(|scrub| scrub.variable == variable.id && scrub.mode == mode.id);
            let shown = match &scrubbing {
                Some(scrub) => figcraft_doc::trim_num(scrub.value()),
                None => draft.unwrap_or_else(|| text.clone()),
            };
            let shared = Rc::clone(state);
            let down_state = Rc::clone(state);
            let move_state = Rc::clone(state);
            let move_variable = variable.id.clone();
            let move_mode = mode.id.clone();
            let up_state = Rc::clone(state);
            let down_variable = variable.id.clone();
            let down_mode = mode.id.clone();
            let variable_id = variable.id.clone();
            let mode_id = mode.id.clone();
            let current = VariableValue::Number(*number);
            let from = *number;
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_text()
                    .child(shown.clone())
                    // Sideways, the cell scrubs: half a step a point, as the reference's field.
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |_host, event: &gpui::MouseDownEvent, _window, cx| {
                            let mut state = down_state.borrow_mut();
                            state.scrub = Some(Scrub {
                                variable: down_variable.clone(),
                                mode: down_mode.clone(),
                                last_x: f32::from(event.position.x),
                                start_y: f32::from(event.position.y),
                                from,
                                steps: 0.0,
                            });
                            state.scrub_consumed = false;
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(
                        move |_host, event: &gpui::MouseMoveEvent, _window, cx| {
                            let mut state = move_state.borrow_mut();
                            let Some(scrub) = state.scrub.as_mut() else {
                                return;
                            };
                            // Only this cell's scrub moves this cell: a drag that began
                            // elsewhere must not write here.
                            if scrub.variable != move_variable || scrub.mode != move_mode {
                                return;
                            }
                            let x = f32::from(event.position.x);
                            // Shift pulls ten times as far, Alt a tenth (the reference's rates).
                            let rate = if event.modifiers.shift {
                                10.0
                            } else if event.modifiers.alt {
                                0.1
                            } else {
                                1.0
                            };
                            let rise = f64::from(scrub.start_y - f32::from(event.position.y));
                            scrub.steps +=
                                f64::from(x - scrub.last_x) * 0.5 * rate * scrub_speed(rise);
                            scrub.last_x = x;
                            cx.notify();
                        },
                    ))
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(move |host, _event, _window, cx| {
                            let mut state = up_state.borrow_mut();
                            let Some(scrub) = state.scrub.take() else {
                                return;
                            };
                            if scrub.steps.round() == 0.0 {
                                return;
                            }
                            state.scrub_consumed = true;
                            drop(state);
                            host.run_variables_action(
                                VariablesAction::SetValue {
                                    variable: scrub.variable.clone(),
                                    mode: Some(scrub.mode.clone()),
                                    value: VariableValue::Number(scrub.value()),
                                },
                                cx,
                            );
                        }),
                    )
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        {
                            let mut state = shared.borrow_mut();
                            if state.scrub_consumed {
                                state.scrub_consumed = false;
                                return;
                            }
                            state.draft = Some(VariableDraft {
                                field: VariableField::Value,
                                text: shown.clone(),
                                variable: Some(variable_id.clone()),
                                mode: Some(mode_id.clone()),
                                kind: Some(VariableType::Number),
                                current: Some(current.clone()),
                                ..VariableDraft::default()
                            });
                        }
                        cx.notify();
                    })),
            );
        }
        VariableValue::String(text) => {
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            let draft = state
                .borrow()
                .draft
                .as_ref()
                .filter(|draft| {
                    draft.field == VariableField::Value
                        && draft.variable.as_deref() == Some(variable.id.as_str())
                        && draft.mode.as_deref() == Some(mode.id.as_str())
                })
                .map(|draft| draft.text.clone());
            let shown = draft.unwrap_or_else(|| text.clone());
            let shared = Rc::clone(state);
            let variable_id = variable.id.clone();
            let mode_id = mode.id.clone();
            let current = VariableValue::String(text.clone());
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_text()
                    .child(shown.clone())
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        {
                            let mut state = shared.borrow_mut();
                            state.draft = Some(VariableDraft {
                                field: VariableField::Value,
                                text: shown.clone(),
                                variable: Some(variable_id.clone()),
                                mode: Some(mode_id.clone()),
                                kind: Some(VariableType::String),
                                current: Some(current.clone()),
                                ..VariableDraft::default()
                            });
                        }
                        cx.notify();
                    })),
            );
        }
        VariableValue::Boolean(flag) => {
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            let variable_id = variable.id.clone();
            let mode_id = mode.id.clone();
            let next = !*flag;
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_pointer()
                    .child(if *flag { "True" } else { "False" })
                    .on_click(cx.listener(move |host, _event, _window, cx| {
                        host.run_variables_action(
                            VariablesAction::SetValue {
                                variable: variable_id.clone(),
                                mode: Some(mode_id.clone()),
                                value: VariableValue::Boolean(next),
                            },
                            cx,
                        );
                    })),
            );
        }
        // An easing picks from the reference's presets. A colour calculation
        // is shown, not edited: it is read-only in the reference too.
        VariableValue::Easing(easing) => {
            let selector = format!("variables-value-{}-{}", variable.id, mode.id);
            let easing_menu = VariablesMenu::Easing {
                variable: variable.id.clone(),
                mode: mode.id.clone(),
            };
            let open = state.borrow().menu.as_ref() == Some(&easing_menu);
            let shared = Rc::clone(state);
            row = row.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_pointer()
                    .child(easing.label())
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        let mut state = shared.borrow_mut();
                        state.menu = if open {
                            None
                        } else {
                            Some(easing_menu.clone())
                        };
                        cx.notify();
                    })),
            );
            if open {
                let mut menu = menu_box();
                for (index, easing) in Easing::ALL.into_iter().enumerate() {
                    menu = menu.child(menu_item(
                        &format!("variables-easing-{}-{}-{index}", variable.id, mode.id),
                        easing.label(),
                        VariablesAction::SetValue {
                            variable: variable.id.clone(),
                            mode: Some(mode.id.clone()),
                            value: VariableValue::Easing(easing),
                        },
                        cx,
                    ));
                }
                row = row.child(menu);
            }
        }
        VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => {
            let shown = value.display_with(&|id| {
                model.variable(id).map_or_else(
                    || MISSING_VARIABLE.to_owned(),
                    |variable| variable.name.clone(),
                )
            });
            row = row.child(
                div()
                    .flex_1()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().panel))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(shown),
            );
            if let Some(resolved) = variable.resolved.get(&mode.id).cloned() {
                let variable_id = variable.id.clone();
                let mode_id = mode.id.clone();
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "variables-value-{}-{}-detach",
                            variable.id, mode.id
                        )))
                        .debug_selector(move || {
                            format!("variables-value-{}-{}-detach", variable.id, mode.id)
                        })
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .cursor_pointer()
                        .child("⊘")
                        .on_click(cx.listener(move |host, _event, _window, cx| {
                            host.run_variables_action(
                                VariablesAction::SetValue {
                                    variable: variable_id.clone(),
                                    mode: Some(mode_id.clone()),
                                    value: resolved.clone(),
                                },
                                cx,
                            );
                        })),
                );
            }
        }
    }
    // The way to make the value an alias of another variable. figcraft reveals
    // it on hover; Spool shows it, because a hover-only control cannot be
    // reached without a pointer.
    let shared = Rc::clone(state);
    let alias_variable = variable.id.clone();
    let alias_mode = mode.id.clone();
    let alias_selector = alias_variable.clone();
    let alias_selector_mode = alias_mode.clone();
    row = row.child(
        div()
            .id(SharedString::from(format!(
                "variables-value-{}-{}-alias",
                variable.id, mode.id
            )))
            .debug_selector(move || {
                format!(
                    "variables-value-{}-{}-alias",
                    alias_selector, alias_selector_mode
                )
            })
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("var")
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.menu = Some(VariablesMenu::Alias {
                        variable: alias_variable.clone(),
                        mode: alias_mode.clone(),
                    });
                    state.draft = None;
                }
                cx.notify();
            })),
    );
    let alias_menu_open = state.borrow().menu
        == Some(VariablesMenu::Alias {
            variable: variable.id.clone(),
            mode: mode.id.clone(),
        });
    if alias_menu_open {
        row = row.child(alias_menu(model, variable, mode, cx));
    }
    // The way to put the inherited value back.
    if variable.overridden(&mode.id) {
        let variable_id = variable.id.clone();
        let mode_id = mode.id.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "variables-value-{}-{}-reset",
                    variable.id, mode.id
                )))
                .debug_selector(move || {
                    format!("variables-value-{}-{}-reset", variable.id, mode.id)
                })
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("↺")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    host.run_variables_action(
                        VariablesAction::ResetOverride {
                            variable: variable_id.clone(),
                            mode: Some(mode_id.clone()),
                        },
                        cx,
                    );
                })),
        );
    }
    row.into_any_element()
}

/// Whether `target` can become the alias of `variable`: the engine refuses a cycle, and
/// the reference's picker asks it the same way.
fn alias_allowed(model: &VariablesModel, variable: &str, target: &str) -> bool {
    model
        .variables
        .variables
        .iter()
        .find(|source| source.id == variable)
        .is_none_or(|source| {
            figcraft_engine::cmd::variables::alias_target(&model.variables, source, target).is_ok()
        })
}

/// The empty picker's sentence, per type, word for word as figcraft words it.
///
/// One kind gets its own sentence; a picker that offers several (a field can
/// take more than one kind) gets the generic one, because a sentence naming one
/// of them would be wrong for the others. "Fit here" when the document has a
/// variable of that kind at all, "yet" when it has none: the reference's
/// `groups_any_kind`.
fn empty_picker_message(model: &VariablesModel, kinds: &[VariableType]) -> &'static str {
    let kind = match kinds {
        [kind] => Some(*kind),
        _ => None,
    };
    let (fit, none) = match kind {
        Some(VariableType::Color) => (
            "No colour variables fit here.",
            "No colour variables yet. Create them in Local variables.",
        ),
        Some(VariableType::Number) => (
            "No number variables fit here.",
            "No number variables yet. Create them in Local variables.",
        ),
        Some(VariableType::String) => (
            "No string variables fit here.",
            "No string variables yet. Create them in Local variables.",
        ),
        Some(VariableType::Boolean) => (
            "No boolean variables fit here.",
            "No boolean variables yet. Create them in Local variables.",
        ),
        Some(VariableType::Easing) => (
            "No easing variables fit here.",
            "No easing variables yet. Create them in Local variables.",
        ),
        None => (
            "No variables fit here.",
            "No variables yet. Create them in Local variables.",
        ),
    };
    let any = model
        .collections
        .iter()
        .flat_map(|collection| &collection.variables)
        .any(|variable| kind.is_none_or(|kind| variable.kind == kind));
    if any {
        fit
    } else {
        none
    }
}

/// The word a picker row shows for `target`: checked when it is the value's own alias,
/// as the reference's picker marks it.
fn picker_label(current: Option<&str>, target: &str, name: &str) -> String {
    if current == Some(target) {
        format!("✓ {name}")
    } else {
        name.to_owned()
    }
}

/// The variables a value can become an alias of.
///
/// An alias names a variable of the same type, and the engine refuses an alias
/// that leads back to itself, so the variable itself is not offered.
fn alias_menu<T: VariablesHost>(
    model: &VariablesModel,
    variable: &VariableEntry,
    mode: &VariableMode,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    let mut offered = false;
    let current = match variable.value_in(&mode.id) {
        Some(VariableValue::Alias(target)) => Some(target.as_str()),
        _ => None,
    };
    for target in model.variables_of_kind(variable.kind) {
        if target.id == variable.id {
            continue;
        }
        // A target that reaches back to this variable through aliases is a cycle
        // the engine refuses.
        if !alias_allowed(model, &variable.id, &target.id) {
            continue;
        }
        offered = true;
        let action = VariablesAction::SetValue {
            variable: variable.id.clone(),
            mode: Some(mode.id.clone()),
            value: VariableValue::Alias(target.id.clone()),
        };
        menu = menu.child(menu_item(
            &format!("variables-alias-{}", target.id),
            &picker_label(current, &target.id, &target.name),
            action,
            cx,
        ));
    }
    if !offered {
        menu = menu.child(
            div()
                .px(px(6.0))
                .py(px(5.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(empty_picker_message(model, &[variable.kind])),
        );
    }
    menu.into_any_element()
}

/// The way to make a new variable.
fn create_variable_row<T: VariablesHost>(
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from("variables-create-variable"))
        .debug_selector(|| "variables-create-variable".to_owned())
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child("+ Create variable")
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.menu = Some(VariablesMenu::CreateVariable);
                state.draft = None;
            }
            cx.notify();
        }))
        .into_any_element()
}

/// The kinds a new variable can be.
///
/// One menu for both "+ Create variable" buttons: the header chip and the row
/// below the variables open it, and it is drawn once, under the header. `None`
/// when it is closed.
fn create_variable_menu<T: VariablesHost>(
    model: &VariablesModel,
    collection: &VariableCollection,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> Option<AnyElement> {
    if state.borrow().menu != Some(VariablesMenu::CreateVariable) {
        return None;
    }
    let mut menu = menu_box()
        .id(SharedString::from("variables-create-variable-menu"))
        .debug_selector(|| "variables-create-variable-menu".to_owned());
    for kind in VARIABLE_TYPES {
        let name = model.next_variable_name(&collection.id, kind);
        let selector = format!("variables-create-variable-{}", kind.id());
        let shared = Rc::clone(state);
        let collection_id = collection.id.clone();
        let debug = selector.clone();
        // Not `menu_item`: what it made is renamed at once, as the reference's
        // create does, and that needs the id the engine gives back.
        menu = menu.child(
            div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug.clone())
                .px(px(6.0))
                .py(px(5.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child(kind_label(kind))
                .on_click(cx.listener(move |host, _event, window, cx| {
                    let answer = host.run_variables_action(
                        VariablesAction::CreateVariable {
                            collection: collection_id.clone(),
                            name: name.clone(),
                            kind,
                            value: VariableValue::default_for(kind),
                        },
                        cx,
                    );
                    let made = answer
                        .as_ref()
                        .and_then(|answer| answer["id"].as_str())
                        .map(str::to_owned);
                    if let Some(made) = made {
                        shared.borrow_mut().menu = None;
                        open_rename(
                            host,
                            &shared,
                            VariableDraft {
                                field: VariableField::VariableName,
                                text: name.clone(),
                                variable: Some(made),
                                collection: Some(collection_id.clone()),
                                ..VariableDraft::default()
                            },
                            window,
                            cx,
                        );
                    }
                })),
        );
    }
    Some(menu.into_any_element())
}

/// The empty state, word for word as figcraft says it.
fn empty_state<T: VariablesHost>(model: &VariablesModel, cx: &mut Context<T>) -> AnyElement {
    let mut column = div().flex().flex_col().gap_2();
    let selector = format!("variables-empty-{NO_COLLECTIONS}");
    column = column.child(
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(NO_COLLECTIONS.to_owned()),
    );
    let new_name = model.next_collection_name();
    column = column.child(
        div()
            .id(SharedString::from("variables-empty-create-collection"))
            .debug_selector(|| "variables-empty-create-collection".to_owned())
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Create collection")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.run_variables_action(
                    VariablesAction::CreateCollection {
                        name: new_name.clone(),
                    },
                    cx,
                );
            })),
    );
    column.into_any_element()
}

/// The selected layers' own variables: what they bind, and which mode they
/// are in.
fn selection_block<T: VariablesHost>(
    model: &VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div().flex().flex_col().gap_2();
    column = column.child(caption("Selection"));
    if model.ids.is_empty() {
        column = column.child(
            div()
                .id(SharedString::from("variables-selection-empty"))
                .debug_selector(|| "variables-selection-empty".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Select a layer to bind variables to."),
        );
        return column.into_any_element();
    }
    column = column.child(caption("Bound variables"));
    for binding in &model.bindings {
        column = column.child(binding_row(model, binding, state, cx));
    }
    let shared = Rc::clone(state);
    let mut bind = div()
        .id(SharedString::from("variables-bind-variable"))
        .debug_selector(|| "variables-bind-variable".to_owned())
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child("+ Bind a variable")
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.menu = Some(VariablesMenu::BindField);
                state.draft = None;
            }
            cx.notify();
        }));
    let bind_field_menu_open = state.borrow().menu == Some(VariablesMenu::BindField);
    if bind_field_menu_open {
        bind = bind.child(bind_field_menu(model, state, cx));
    }
    column = column.child(bind);
    // A field picked from that menu has no row of its own yet: the variables that fit it are
    // drawn here, under the button.
    let picking = match state.borrow().menu.clone() {
        Some(VariablesMenu::BindVariable(field)) if model.binding(&field).is_none() => Some(field),
        _ => None,
    };
    if let Some(field) = picking {
        column = column.child(bind_variable_menu(model, &field, state, cx));
    }
    if state.borrow().bulk_edit.is_some() {
        column = column.child(bulk_details(model, state, cx));
    }
    column = column.child(caption("Mode"));
    for mode in &model.modes {
        column = column.child(collection_mode_row(model, mode, state, cx));
    }
    column.into_any_element()
}

/// The bulk details of a multi-selection: hide it from publishing, or scope it.
fn bulk_details<T: VariablesHost>(
    model: &VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(ids) = state.borrow().bulk_edit.clone() else {
        return div().into_any_element();
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .px(px(6.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT));
    column = column.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text))
            .child(match ids.len() {
                1 => "Edit 1 variable".to_owned(),
                count => format!("Edit {count} variables"),
            })
            .child(
                div()
                    .id("variables-bulk-close")
                    .debug_selector(|| "variables-bulk-close".to_owned())
                    .cursor_pointer()
                    .child("×")
                    .on_click({
                        let close = Rc::clone(state);
                        cx.listener(move |_host, _, _, cx| {
                            close.borrow_mut().bulk_edit = None;
                            cx.notify();
                        })
                    }),
            ),
    );
    // Two tabs, as the reference's window: the details, and the scopes.
    let tab = state.borrow().bulk_tab;
    column = column.child(
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(bulk_tab(
                "variables-bulk-tab-details",
                "Details",
                0,
                state,
                cx,
            ))
            .child(bulk_tab("variables-bulk-tab-scope", "Scope", 1, state, cx)),
    );
    if tab == 0 {
        let hidden = model.bulk_hidden(&ids);
        column = column.child(bulk_row(
            "variables-bulk-hidden".to_owned(),
            "Hide from publishing".to_owned(),
            hidden,
            VariablesAction::Batch {
                label: "Hide from publishing".to_owned(),
                steps: VariablesModel::hidden_steps(&ids, !matches!(hidden, Some(true))),
            },
            cx,
        ));
        return column.into_any_element();
    }
    // The scopes every selected kind shares; none is said, not shown as nothing.
    let common = model.common_scopes(&ids);
    if common.is_empty() {
        column = column.child(caption("No scope is shared by all the selected variables"));
        return column.into_any_element();
    }
    column = column.child(caption("Scoping: where pickers offer it"));
    let all = model.bulk_all_supported(&ids);
    let next = if matches!(all, Some(true)) {
        Some(&[][..])
    } else {
        None
    };
    column = column.child(bulk_row(
        "variables-bulk-scopes-all".to_owned(),
        "All supported properties".to_owned(),
        all,
        VariablesAction::Batch {
            label: "Change scope".to_owned(),
            steps: model.scope_steps(&ids, next),
        },
        cx,
    ));
    for (scope, label) in common {
        let on = model.bulk_scope(&ids, scope);
        column = column.child(bulk_row(
            format!("variables-bulk-scope-{scope}"),
            label.to_owned(),
            on,
            VariablesAction::Batch {
                label: "Change scope".to_owned(),
                steps: model.scope_toggle_steps(&ids, scope, !matches!(on, Some(true))),
            },
            cx,
        ));
    }
    column = column.child(bulk_row(
        "variables-bulk-scope-none".to_owned(),
        "Hidden from pickers".to_owned(),
        None,
        VariablesAction::Batch {
            label: "Change scope".to_owned(),
            steps: model.scope_steps(&ids, Some(&[])),
        },
        cx,
    ));
    column.into_any_element()
}

/// One bulk details tab: its name, lit when it is the open one.
fn bulk_tab<T: VariablesHost>(
    selector: &'static str,
    label: &'static str,
    index: usize,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().bulk_tab == index;
    let shared = Rc::clone(state);
    div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .px(px(6.0))
        .py(px(3.0))
        .rounded_sm()
        .text_xs()
        .cursor_pointer()
        .bg(rgb(if open {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().panel
        }))
        .text_color(rgb(if open {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().text_secondary
        }))
        .child(label)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            shared.borrow_mut().bulk_tab = index;
            cx.notify();
        }))
        .into_any_element()
}

/// One bulk details row: its tri-state mark, its name, and the batch a click runs.
fn bulk_row<T: VariablesHost>(
    selector: String,
    label: String,
    value: Option<bool>,
    action: VariablesAction,
    cx: &mut Context<T>,
) -> AnyElement {
    let mark = match value {
        Some(true) => "☑",
        Some(false) => "☐",
        None => "◩",
    };
    let debug = selector.clone();
    div()
        .id(SharedString::from(selector))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .gap_2()
        .px(px(6.0))
        .py(px(4.0))
        .rounded_md()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(format!("{mark} {label}"))
        .on_click(cx.listener(move |host, _, _, cx| {
            host.run_variables_action(action.clone(), cx);
        }))
        .into_any_element()
}

/// The fields a variable can be bound to on the selection.
///
/// The engine's own rules: a field the selection does not take a variable for
/// is not offered, because the engine would refuse the bind. Choosing a field
/// opens the variables that fit it.
fn bind_field_menu<T: VariablesHost>(
    model: &VariablesModel,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    for field in &model.fields {
        let shared = Rc::clone(state);
        let name = field.field.clone();
        menu = menu.child(
            div()
                .id(SharedString::from(format!(
                    "variables-bind-field-{}",
                    field.field
                )))
                .debug_selector(move || format!("variables-bind-field-{}", field.field))
                .px(px(6.0))
                .py(px(5.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child(name.clone())
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    {
                        let mut state = shared.borrow_mut();
                        state.menu = Some(VariablesMenu::BindVariable(name.clone()));
                    }
                    // The button that holds this menu would set it back to the field list.
                    cx.stop_propagation();
                    cx.notify();
                })),
        );
    }
    menu.into_any_element()
}

/// The variables a bind menu offers for `field`, grouped by collection: the collection's name
/// and the variables of it that take the field's kind. A collection with nothing to offer is
/// left out, as the reference's `groups` leaves empty ones out.
pub fn bind_groups<'a>(
    model: &'a VariablesModel,
    field: &str,
) -> Vec<(&'a str, Vec<&'a VariableEntry>)> {
    let Some(bindable) = model.fields.iter().find(|entry| entry.field == field) else {
        return Vec::new();
    };
    model
        .collections
        .iter()
        .filter_map(|collection| {
            let offered: Vec<&VariableEntry> = collection
                .variables
                .iter()
                .filter(|variable| bindable.takes(variable.kind))
                .collect();
            (!offered.is_empty()).then_some((collection.name.as_str(), offered))
        })
        .collect()
}

/// The variables the picker offers for `field`, grouped by collection and narrowed by
/// `query`: a collection with nothing matching is left out, as the reference's picker leaves it.
pub fn picker_groups<'a>(
    model: &'a VariablesModel,
    field: &str,
    query: &str,
) -> Vec<(&'a str, Vec<&'a VariableEntry>)> {
    let query = query.trim().to_lowercase();
    bind_groups(model, field)
        .into_iter()
        .filter_map(|(collection, variables)| {
            let matching: Vec<&VariableEntry> = variables
                .into_iter()
                .filter(|variable| {
                    query.is_empty() || variable.name.to_lowercase().contains(&query)
                })
                .collect();
            (!matching.is_empty()).then_some((collection, matching))
        })
        .collect()
}

fn bind_variable_menu<T: VariablesHost>(
    model: &VariablesModel,
    field: &str,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let current = model.binding(field).map(|binding| binding.value.clone());
    let (query, draft) = {
        let state = state.borrow();
        let draft = state
            .draft
            .as_ref()
            .filter(|draft| draft.field == VariableField::PickerSearch)
            .map(|draft| draft.text.clone());
        // Narrowed by what is typed, not only by what was committed on Enter.
        let query = draft.clone().unwrap_or_else(|| state.picker_query.clone());
        (query, draft)
    };
    // The search field: its text while it is typed into, else the query or the hint.
    let search_state = Rc::clone(state);
    let shown = draft.unwrap_or_else(|| {
        if query.is_empty() {
            "Search variables".to_owned()
        } else {
            query.clone()
        }
    });
    let search = div()
        .id(SharedString::from("variables-picker-search"))
        .debug_selector(|| "variables-picker-search".to_owned())
        .flex()
        .items_center()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(if query.is_empty() {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .child(shown)
        .on_click(cx.listener(move |_host, _, _, cx| {
            {
                let mut state = search_state.borrow_mut();
                state.draft = Some(VariableDraft {
                    field: VariableField::PickerSearch,
                    text: state.picker_query.clone(),
                    ..VariableDraft::default()
                });
            }
            cx.notify();
        }));
    let mut list = div().flex().flex_col().gap_1();
    let groups = picker_groups(model, field, &query);
    if groups.is_empty() {
        let kinds: &[VariableType] = model
            .fields
            .iter()
            .find(|entry| entry.field == field)
            .map_or(&[], |entry| entry.kinds.as_slice());
        list = list.child(
            div()
                .px(px(6.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(empty_picker_message(model, kinds)),
        );
    }
    for (collection, variables) in groups {
        list = list.child(
            div()
                .px(px(6.0))
                .pt(px(6.0))
                .pb(px(2.0))
                .text_size(px(10.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(collection.to_owned()),
        );
        for variable in variables {
            let checked = current
                .as_ref()
                .is_some_and(|bound| is_current(bound, &variable.id));
            let label = if checked {
                format!("✓ {}", variable.name)
            } else {
                format!("  {}", variable.name)
            };
            let selector = format!("variables-pick-{}", variable.id);
            let shared = Rc::clone(state);
            let ids = model.ids.clone();
            let field = field.to_owned();
            let variable_id = variable.id.clone();
            list = list.child(
                div()
                    .id(SharedString::from(selector.clone()))
                    .debug_selector(move || selector.clone())
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |host, _, _, cx| {
                        {
                            let mut state = shared.borrow_mut();
                            state.menu = None;
                            state.picker_query.clear();
                        }
                        host.run_variables_action(
                            VariablesAction::Bind {
                                ids: ids.clone(),
                                field: field.clone(),
                                variable: Some(variable_id.clone()),
                            },
                            cx,
                        );
                    })),
            );
        }
    }
    ComboMenu::new(240.0)
        .height(280.0)
        .header(search)
        .element(list)
        .into_any_element()
}

/// Whether `variable` is the one bound to a field whose binding is `bound`: the check the
/// binding menu marks it with.
pub fn is_current(bound: &Fold<String>, variable: &str) -> bool {
    matches!(bound, Fold::One(id) if id == variable)
}

/// One bound field: what it is bound to, and the way to change it.
fn binding_row<T: VariablesHost>(
    model: &VariablesModel,
    binding: &BoundVariable,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let shown = match &binding.value {
        Fold::One(id) => model
            .variable(id)
            .map(|variable| variable.name.clone())
            .unwrap_or_else(|| MISSING_VARIABLE.to_owned()),
        Fold::Unset => NOT_SET.to_owned(),
        Fold::Mixed => MIXED.to_owned(),
    };
    let mut row = div()
        .id(SharedString::from(format!(
            "variables-binding-{}",
            binding.field
        )))
        .debug_selector(move || format!("variables-binding-{}", binding.field))
        .flex()
        .items_center()
        .gap_2()
        .px(px(6.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs();
    row = row.child(
        div()
            .flex_1()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .child(binding.field.clone()),
    );
    row = row.child(
        div()
            .id(SharedString::from(format!(
                "variables-binding-{}-value",
                binding.field
            )))
            .debug_selector(move || format!("variables-binding-{}-value", binding.field))
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(shown),
    );
    // The way to unbind the field.
    if let Fold::One(_) = &binding.value {
        let ids = model.ids.clone();
        let field = binding.field.clone();
        row = row.child(
            div()
                .id(SharedString::from(format!(
                    "variables-binding-{}-unbind",
                    binding.field
                )))
                .debug_selector(move || format!("variables-binding-{}-unbind", binding.field))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("×")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    host.run_variables_action(
                        VariablesAction::Bind {
                            ids: ids.clone(),
                            field: field.clone(),
                            // No variable: the engine detaches the binding.
                            variable: None,
                        },
                        cx,
                    );
                })),
        );
    }
    // The way to bind a different variable to the field.
    row = row.child(menu_button(
        &format!("variables-binding-{}-menu", binding.field),
        &format!("variables-binding-{}-menu", binding.field),
        state,
        VariablesMenu::BindVariable(binding.field.clone()),
        cx,
    ));
    let bind_variable_menu_open =
        state.borrow().menu == Some(VariablesMenu::BindVariable(binding.field.clone()));
    if bind_variable_menu_open {
        row = row.child(bind_variable_menu(model, &binding.field, state, cx));
    }
    row.into_any_element()
}

/// One collection's mode on the selection, and the way to change it.
fn collection_mode_row<T: VariablesHost>(
    model: &VariablesModel,
    mode: &CollectionMode,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let collection = model
        .collection(&mode.collection)
        .map(|collection| collection.name.clone())
        .unwrap_or_else(|| mode.collection.clone());
    let shown = match &mode.value {
        Fold::One(choice) => choice.label(model),
        Fold::Unset => NOT_SET.to_owned(),
        Fold::Mixed => MIXED.to_owned(),
    };
    let mut row = div()
        .id(SharedString::from(format!(
            "variables-collection-mode-{}",
            mode.collection
        )))
        .debug_selector(move || format!("variables-collection-mode-{}", mode.collection))
        .flex()
        .items_center()
        .gap_2()
        .px(px(6.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs();
    row = row.child(
        div()
            .flex_1()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .child(collection),
    );
    row = row.child(
        div()
            .id(SharedString::from(format!(
                "variables-collection-mode-{}-value",
                mode.collection
            )))
            .debug_selector(move || format!("variables-collection-mode-{}-value", mode.collection))
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(shown),
    );
    row = row.child(menu_button(
        &format!("variables-collection-mode-{}-menu", mode.collection),
        &format!("variables-collection-mode-{}-menu", mode.collection),
        state,
        VariablesMenu::SetMode(mode.collection.clone()),
        cx,
    ));
    let set_mode_menu_open =
        state.borrow().menu == Some(VariablesMenu::SetMode(mode.collection.clone()));
    if set_mode_menu_open {
        row = row.child(set_mode_menu(model, &mode.collection, cx));
    }
    row.into_any_element()
}

/// The modes a collection can be set to on the selection.
///
/// "Auto" is the first choice: it is the mode the engine's own
/// `variable.setMode {mode: null}` takes, and it means the layer follows its
/// parent.
fn set_mode_menu<T: VariablesHost>(
    model: &VariablesModel,
    collection: &str,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut menu = menu_box();
    let ids = model.ids.clone();
    menu = menu.child(menu_item(
        &format!("variables-set-mode-{collection}-auto"),
        AUTO,
        VariablesAction::SetMode {
            ids: ids.clone(),
            collection: collection.to_owned(),
            mode: None,
        },
        cx,
    ));
    let Some(chosen) = model.collection(collection) else {
        return menu.into_any_element();
    };
    for mode in &chosen.modes {
        menu = menu.child(menu_item(
            &format!("variables-set-mode-{collection}-{}", mode.id),
            &mode.name,
            VariablesAction::SetMode {
                ids: ids.clone(),
                collection: chosen.id.clone(),
                mode: Some(mode.id.clone()),
            },
            cx,
        ));
    }
    menu.into_any_element()
}

/// A variable's details: its name, its description, and where it is offered.
fn details<T: VariablesHost>(
    variable: &VariableEntry,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div().flex().flex_col().gap_1();
    // The details window closes from its own header, as the reference's window does.
    let close_state = Rc::clone(state);
    column = column.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(caption("Edit variable"))
            .child(
                div()
                    .id(SharedString::from(format!(
                        "variables-details-{}-close",
                        variable.id
                    )))
                    .debug_selector(move || format!("variables-details-{}-close", variable.id))
                    .px(px(4.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child("×")
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        close_state.borrow_mut().details = None;
                        cx.notify();
                    })),
            ),
    );
    column = column.child(label_field(
        "Name",
        variable.name.clone(),
        VariableField::VariableName,
        Some(variable.id.clone()),
        Some(variable.collection.clone()),
        None,
        None,
        None,
        state,
        cx,
    ));
    column = column.child(label_field(
        "Description",
        variable.description.clone(),
        VariableField::VariableDescription,
        Some(variable.id.clone()),
        Some(variable.collection.clone()),
        None,
        None,
        None,
        state,
        cx,
    ));
    // "Hide from publishing": the variable is left out when the file is
    // published as a library.
    let variable_id = variable.id.clone();
    let hidden = variable.hidden_from_publishing;
    column = column.child(
        div()
            .id(SharedString::from(format!(
                "variables-details-{}-hidden",
                variable.id
            )))
            .debug_selector(move || format!("variables-details-{}-hidden", variable.id))
            .flex()
            .items_center()
            .gap_2()
            .px(px(6.0))
            .py(px(5.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().panel))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .child(if hidden { "☑" } else { "☐" })
            .child("Hide from publishing")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.run_variables_action(
                    VariablesAction::SetHiddenFromPublishing {
                        variable: variable_id.clone(),
                        hidden: !hidden,
                    },
                    cx,
                );
            })),
    );
    // The names code uses for it, per platform.
    column = column.child(caption("Code syntax"));
    for platform in figcraft_doc::CODE_PLATFORMS {
        let current = variable
            .code_syntax
            .get(platform)
            .cloned()
            .unwrap_or_default();
        column = column.child(label_field(
            platform,
            current,
            VariableField::CodeSyntax,
            Some(variable.id.clone()),
            Some(variable.collection.clone()),
            None,
            Some(platform.to_owned()),
            None,
            state,
            cx,
        ));
    }
    // Where pickers offer it.
    let scopes = figcraft_doc::scopes_for(variable.kind);
    if !scopes.is_empty() {
        column = column.child(caption("Scoping: where pickers offer it"));
        let all = variable.scopes.is_none();
        let variable_id = variable.id.clone();
        column = column.child(
            div()
                .id(SharedString::from(format!(
                    "variables-details-{}-scopes-all",
                    variable.id
                )))
                .debug_selector(move || format!("variables-details-{}-scopes-all", variable.id))
                .flex()
                .items_center()
                .gap_2()
                .px(px(6.0))
                .py(px(5.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().panel))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_pointer()
                .child(if all { "☑" } else { "☐" })
                .child("All supported properties")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    let scopes = if all { Some(Vec::new()) } else { None };
                    host.run_variables_action(
                        VariablesAction::SetScopes {
                            variable: variable_id.clone(),
                            scopes,
                        },
                        cx,
                    );
                })),
        );
        for (scope, label) in scopes {
            let on = variable
                .scopes
                .as_ref()
                .is_none_or(|scopes| scopes.iter().any(|id| id == scope));
            let variable_id = variable.id.clone();
            let scope = (*scope).to_owned();
            let selector_variable = variable.id.clone();
            let selector_scope = scope.clone();
            // The scope list the panel starts from: every scope the variable's
            // kind supports, or the ones it already names.
            let current: Vec<String> = variable.scopes.clone().unwrap_or_else(|| {
                figcraft_doc::scopes_for(variable.kind)
                    .iter()
                    .map(|(id, _)| (*id).to_owned())
                    .collect()
            });
            column = column.child(
                div()
                    .id(SharedString::from(format!(
                        "variables-details-{}-scope-{}",
                        variable.id, scope
                    )))
                    .debug_selector(move || {
                        format!(
                            "variables-details-{}-scope-{}",
                            selector_variable, selector_scope
                        )
                    })
                    .pl(px(16.0))
                    .pr(px(6.0))
                    .py(px(4.0))
                    .rounded_md()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .cursor_pointer()
                    .child(if on { "☑" } else { "☐" })
                    .child(label.to_owned())
                    .on_click(cx.listener(move |host, _event, _window, cx| {
                        let mut list = current.clone();
                        if on {
                            list.retain(|id| id != &scope);
                        } else {
                            list.push(scope.clone());
                        }
                        host.run_variables_action(
                            VariablesAction::SetScopes {
                                variable: variable_id.clone(),
                                scopes: Some(list),
                            },
                            cx,
                        );
                    })),
            );
        }
    }
    column.into_any_element()
}

/// A labelled field: the label, and the value that is being typed into.
#[expect(
    clippy::too_many_arguments,
    reason = "the field's parts are independent inputs; grouping them into a target struct is the planned fix"
)]
fn label_field<T: VariablesHost>(
    label: &str,
    value: String,
    field: VariableField,
    variable: Option<String>,
    collection: Option<String>,
    mode: Option<String>,
    platform: Option<String>,
    kind: Option<VariableType>,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // The code-syntax field's target is its platform, not a mode.
    let target = platform.clone().or_else(|| mode.clone());
    let draft = state
        .borrow()
        .draft
        .as_ref()
        .filter(|draft| {
            draft.field == field
                && draft.variable == variable
                && draft.collection == collection
                && draft.mode == target
        })
        .map(|draft| draft.text.clone());
    let shown = draft.unwrap_or(value);
    let shared = Rc::clone(state);
    let seed = shown.clone();
    // A field with a platform (the code syntax) is one per platform: the id
    // says which, or they would all be the same element.
    let field_name = match &platform {
        Some(platform) => format!("{}-{platform}", field_name(field)),
        None => field_name(field).to_owned(),
    };
    div()
        .id(SharedString::from(format!("variables-field-{field_name}")))
        .debug_selector({
            let field_name = field_name.clone();
            move || format!("variables-field-{field_name}")
        })
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label.to_owned()),
        )
        .child(
            div()
                .id(SharedString::from(format!(
                    "variables-field-{field_name}-value"
                )))
                .debug_selector(move || format!("variables-field-{field_name}-value"))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_text()
                .child(shown),
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.draft = Some(VariableDraft {
                    field,
                    text: seed.clone(),
                    select_all: true,
                    collection: collection.clone(),
                    mode: target.clone(),
                    variable: variable.clone(),
                    kind,
                    current: None,
                    group: None,
                    renames: Vec::new(),
                    removals: Vec::new(),
                });
            }
            cx.notify();
        }))
        .into_any_element()
}

/// The name of a field, for a selector.
fn field_name(field: VariableField) -> &'static str {
    match field {
        VariableField::Search => "search",
        VariableField::CollectionName => "collection-name",
        VariableField::ModeName => "mode-name",
        VariableField::VariableName => "variable-name",
        VariableField::VariableDescription => "variable-description",
        VariableField::CodeSyntax => "code-syntax",
        VariableField::Value => "value",
        VariableField::GroupName => "group-name",
        VariableField::PickerSearch => "picker-search",
        VariableField::ImportPath => "import-path",
    }
}

/// The keyboard focus an in-place rename field takes.
///
/// Made once, when the section is first drawn: a focus handle belongs to the
/// window it was made in, so a new one on every frame would lose the focus the
/// user had.
fn focus_handle<T: VariablesHost>(
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> FocusHandle {
    let mut state = state.borrow_mut();
    state.focus.get_or_insert_with(|| cx.focus_handle()).clone()
}

/// Keep the rename field's blur listener alive in the state.
///
/// The subscription is held by the panel, not by the element: the element is
/// rebuilt every frame, and a listener dropped with it would stop committing
/// the draft. Leaving the field commits it, as the reference's inline field
/// does when it lets go of the keyboard.
fn watch_blur<T: VariablesHost>(
    state: &Rc<RefCell<VariablesPanelState>>,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if state.borrow().blur.is_some() {
        return;
    }
    let shared = Rc::clone(state);
    let host = cx.weak_entity();
    let subscription = window.on_focus_out(focus, cx, move |_event, _window, cx| {
        let action = shared.borrow_mut().commit_open();
        let Some(action) = action else {
            return;
        };
        let host = host.clone();
        // Out of the focus change, through the weak entity: the document is
        // not updated while the window is still moving the focus.
        cx.defer(move |cx| {
            let _ = host.update(cx, |host, cx| {
                host.run_variables_action(action, cx);
            });
        });
    });
    state.borrow_mut().blur = Some(subscription);
}

/// Open `draft` in place and take the keyboard for its field.
///
/// Whatever was open commits first, the field is focused so the keys reach it,
/// and its loss of focus commits it too.
fn open_rename<T: VariablesHost>(
    host: &mut T,
    state: &Rc<RefCell<VariablesPanelState>>,
    draft: VariableDraft,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let action = state.borrow_mut().open(draft);
    if let Some(action) = action {
        host.run_variables_action(action, cx);
    }
    let focus = focus_handle(state, cx);
    watch_blur(state, &focus, window, cx);
    window.focus(&focus, cx);
    cx.notify();
}

/// The text field of an open draft, drawn in place.
///
/// It takes the focus while it is open, so typing reaches it; Escape is left to
/// the editor's ladder, which walks down to this draft and cancels it.
fn draft_field<T: VariablesHost>(
    selector: String,
    text: String,
    state: &Rc<RefCell<VariablesPanelState>>,
    cx: &mut Context<T>,
) -> gpui::Stateful<Div> {
    let focus = focus_handle(state, cx);
    let shared = Rc::clone(state);
    let debug = selector.clone();
    div()
        .id(SharedString::from(selector))
        .debug_selector(move || debug.clone())
        .flex_1()
        .px(px(2.0))
        .py(px(1.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().accent))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_text()
        .track_focus(&focus)
        // A click in the field is the field's, not the row's.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .on_key_down(
            cx.listener(move |host, event: &gpui::KeyDownEvent, _window, cx| {
                // A chord is not a character: it belongs to the editor.
                if event.keystroke.modifiers.platform
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.alt
                {
                    return;
                }
                let key = event.keystroke.key.as_str();
                // The character the key produced, when the platform says which
                // one it was. A named key keeps its name ("enter", "backspace");
                // a key that is one character and carries none is that
                // character.
                let typed = event
                    .keystroke
                    .key_char
                    .as_deref()
                    .filter(|typed| typed.chars().count() == 1)
                    .filter(|_| key.chars().count() == 1);
                let key = match typed {
                    Some(typed) => typed,
                    None if key == "space" => " ",
                    None => key,
                };
                let action = shared
                    .borrow_mut()
                    .handle_key(key, event.keystroke.modifiers);
                if let Some(action) = action {
                    host.run_variables_action(action, cx);
                }
                // Escape stays the ladder's: it is what cancels the draft.
                if key != "escape" {
                    cx.stop_propagation();
                }
                cx.notify();
            }),
        )
        .child(text)
}

/// The button that opens a menu.
fn menu_button<T: VariablesHost>(
    selector: &str,
    debug: &str,
    state: &Rc<RefCell<VariablesPanelState>>,
    menu: VariablesMenu,
    cx: &mut Context<T>,
) -> AnyElement {
    let shared = Rc::clone(state);
    let open = state.borrow().menu.as_ref() == Some(&menu);
    div()
        .id(SharedString::from(selector.to_owned()))
        .debug_selector(move || debug.to_owned())
        .flex()
        .items_center()
        .justify_center()
        .w(px(20.0))
        .h(px(20.0))
        .rounded_sm()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(if open { "▾" } else { "⋯" })
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.menu = if open { None } else { Some(menu.clone()) };
                state.draft = None;
            }
            // The row it sits on must not take the click and close it again.
            cx.stop_propagation();
            cx.notify();
        }))
        .into_any_element()
}

/// One choice in a menu.
fn menu_item<T: VariablesHost>(
    selector: &str,
    label: &str,
    action: VariablesAction,
    cx: &mut Context<T>,
) -> AnyElement {
    div()
        .id(SharedString::from(selector.to_owned()))
        .debug_selector(move || selector.to_owned())
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label.to_owned())
        .on_click(cx.listener(move |host, _event, _window, cx| {
            host.run_variables_action(action.clone(), cx);
        }))
        .into_any_element()
}

/// The box every menu is drawn in.
fn menu_box() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
}

/// A caption: the dim text that names a group.
fn caption(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// The colour a swatch paints, as GPUI's `0xRRGGBBAA`: the colour with its
/// alpha, so a translucent one reads as translucent.
fn swatch_rgba(color: Color) -> u32 {
    let [r, g, b, a] = color.to_rgba8();
    (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a)
}

/// A colour's swatch.
fn swatch(color: Option<Color>) -> Div {
    match color {
        Some(color) => div()
            .size(px(14.0))
            .rounded_sm()
            .bg(rgba(swatch_rgba(color))),
        None => div().size(px(14.0)).rounded_sm().bg(rgba(0x00000000)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::{Collection, CollectionId, ModeId, NodeKind, Variables};
    use figcraft_engine::Session;
    use gpui::{point, size, Entity, VisualTestContext};

    // ── The engine's own model ───────────────────────────────────────────────

    /// A document with one rectangle on it.
    fn document_with() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(page, NodeKind::Rectangle, "Card", 0.0, 0.0, 100.0, 100.0)
            .expect("a rectangle");
        (doc, id)
    }

    /// A collection with one mode, in the engine's own model.
    fn collection(id: &str, name: &str, modes: &[&str]) -> Collection {
        Collection {
            id: id.to_owned(),
            name: name.to_owned(),
            modes: modes
                .iter()
                .enumerate()
                .map(|(index, mode)| figcraft_doc::Mode {
                    id: format!("{id}/mode{}", index + 1),
                    name: (*mode).to_owned(),
                })
                .collect(),
            extends: None,
        }
    }

    /// A variable, in the engine's own model.
    fn variable(
        id: &str,
        name: &str,
        collection: &str,
        kind: VariableType,
        values: &[(&str, VariableValue)],
    ) -> Variable {
        Variable {
            id: id.to_owned(),
            name: name.to_owned(),
            collection: collection.to_owned(),
            kind,
            values: values
                .iter()
                .map(|(mode, value)| ((*mode).to_owned(), value.clone()))
                .collect(),
            description: String::new(),
            scopes: None,
            hidden_from_publishing: false,
            extends: None,
            overrides: BTreeSet::new(),
            code_syntax: BTreeMap::new(),
        }
    }

    /// A document with a collection, a variable and a layer.
    fn document_with_variables() -> (Document, NodeId) {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light", "Dark"])],
            variables: vec![variable(
                "v1",
                "color/brand",
                "c1",
                VariableType::Color,
                &[
                    (
                        "c1/mode1",
                        VariableValue::Color(Color::from_rgb8_const(0x22, 0x66, 0xcc)),
                    ),
                    (
                        "c1/mode2",
                        VariableValue::Color(Color::from_rgb8_const(0x11, 0x22, 0x33)),
                    ),
                ],
            )],
        };
        (doc, id)
    }

    // ── The model ────────────────────────────────────────────────────────────

    #[test]
    fn the_model_reads_the_engines_variables_for_a_node() {
        // The document's collections, their modes and their variables.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);

        assert_eq!(model.collections.len(), 1);
        assert_eq!(model.collections[0].name, "Theme");
        assert_eq!(model.collections[0].modes.len(), 2);
        assert_eq!(model.collections[0].modes[0].name, "Light");
        assert_eq!(model.collections[0].modes[1].name, "Dark");
        assert_eq!(model.collections[0].variables.len(), 1);
        assert_eq!(model.collections[0].variables[0].name, "color/brand");
        assert_eq!(model.collections[0].variables[0].leaf(), "brand");
        assert_eq!(model.collections[0].variables[0].group(), "color");

        // And the layer binds nothing, which is a state and not a missing one.
        assert_eq!(model.bindings.len(), 0);
        assert_eq!(model.modes.len(), 1);
        assert_eq!(
            model.collection_mode("c1").map(|mode| &mode.value),
            Some(&Fold::One(ModeChoice::Auto)),
            "a layer with no explicit mode follows its parent"
        );
    }

    #[test]
    fn a_bind_menu_groups_by_collection_and_leaves_empty_ones_out() {
        let (mut doc, id) = document_with_variables();
        doc.variables
            .collections
            .push(collection("c2", "Size", &["S"]));
        doc.variables
            .variables
            .push(variable("v2", "space/sm", "c2", VariableType::Number, &[]));
        doc.variables
            .collections
            .push(collection("c3", "Empty", &["Only"]));
        let model = VariablesModel::read(&doc, &[id]);
        let field = model
            .fields
            .iter()
            .find(|field| field.takes(VariableType::Color))
            .expect("a rectangle has a colour field")
            .field
            .clone();
        let groups = bind_groups(&model, &field);
        assert_eq!(
            groups.len(),
            1,
            "the empty collection and the one with no matching kind are left out"
        );
        assert_eq!(groups[0].0, "Theme");
        assert_eq!(groups[0].1.len(), 1);
        assert_eq!(groups[0].1[0].id, "v1");
    }

    #[test]
    fn the_picker_narrows_by_its_query() {
        let (mut doc, id) = document_with_variables();
        doc.variables
            .collections
            .push(collection("c2", "Size", &["S"]));
        doc.variables
            .variables
            .push(variable("v2", "space/sm", "c2", VariableType::Number, &[]));
        let model = VariablesModel::read(&doc, &[id]);
        let field = model
            .fields
            .iter()
            .find(|field| field.takes(VariableType::Color))
            .expect("a rectangle has a colour field")
            .field
            .clone();
        let named = |groups: Vec<(&str, Vec<&VariableEntry>)>| -> Vec<String> {
            groups
                .into_iter()
                .flat_map(|(_, variables)| variables.into_iter().map(|v| v.name.clone()))
                .collect()
        };
        assert_eq!(
            named(picker_groups(&model, &field, "")),
            ["color/brand"],
            "only the colour variable fits a colour field"
        );
        assert_eq!(
            named(picker_groups(&model, &field, "bran")),
            ["color/brand"],
            "the query narrows it"
        );
        assert!(
            picker_groups(&model, &field, "zzz").is_empty(),
            "nothing matches, nothing is listed"
        );
    }

    #[test]
    fn the_empty_picker_names_the_kind_it_wanted() {
        // One colour variable exists, so a colour picker with nothing to offer
        // says the variables exist but do not fit; an easing picker has none.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        assert_eq!(
            empty_picker_message(&model, &[VariableType::Color]),
            "No colour variables fit here."
        );
        assert_eq!(
            empty_picker_message(&model, &[VariableType::Easing]),
            "No easing variables yet. Create them in Local variables."
        );
        assert_eq!(
            empty_picker_message(&model, &[VariableType::Color, VariableType::Number]),
            "No variables fit here.",
            "a picker for several kinds cannot name one of them"
        );
    }

    #[test]
    fn the_binding_menu_checks_the_bound_variable() {
        assert!(is_current(&Fold::One("v1".to_owned()), "v1"));
        assert!(!is_current(&Fold::One("v1".to_owned()), "v2"));
        assert!(
            !is_current(&Fold::Unset, "v1"),
            "nothing bound checks nothing"
        );
        assert!(
            !is_current(&Fold::Mixed, "v1"),
            "a disagreement checks nothing"
        );
    }

    #[test]
    fn a_node_with_a_variable_bound_reads_the_binding() {
        let (mut doc, id) = document_with_variables();
        doc.get_mut(id)
            .expect("the layer")
            .bound
            .insert("fills/0/color".to_owned(), "v1".to_owned());
        let model = VariablesModel::read(&doc, &[id]);

        assert_eq!(model.bindings.len(), 1);
        assert_eq!(model.bindings[0].field, "fills/0/color");
        assert_eq!(
            model.bindings[0].value,
            Fold::One("v1".to_owned()),
            "the layer binds the variable it carries"
        );
        // The bound variable is the engine's own, so the panel can name it.
        assert_eq!(
            model.variable("v1").map(|variable| variable.name.as_str()),
            Some("color/brand")
        );
    }

    #[test]
    fn a_mixed_selection_reads_mixed_for_the_binding_that_differs() {
        // Two layers: one binds a variable, the other binds nothing.
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let first = doc
            .create(page, NodeKind::Rectangle, "One", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        let second = doc
            .create(page, NodeKind::Rectangle, "Two", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![variable(
                "v1",
                "brand",
                "c1",
                VariableType::Color,
                &[("c1/mode1", VariableValue::Color(Color::BLACK))],
            )],
        };
        doc.get_mut(first)
            .expect("the layer")
            .bound
            .insert("fills/0/color".to_owned(), "v1".to_owned());

        let model = VariablesModel::read(&doc, &[first, second]);
        assert_eq!(
            model.bindings[0].value,
            Fold::Mixed,
            "one layer binds a variable and the other binds nothing"
        );
        assert_eq!(model.bindings[0].value.word().unwrap_or(""), MIXED);
    }

    #[test]
    fn two_layers_that_bind_different_variables_are_mixed() {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let first = doc
            .create(page, NodeKind::Rectangle, "One", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        let second = doc
            .create(page, NodeKind::Rectangle, "Two", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable(
                    "v1",
                    "one",
                    "c1",
                    VariableType::Color,
                    &[("c1/mode1", VariableValue::Color(Color::BLACK))],
                ),
                variable(
                    "v2",
                    "two",
                    "c1",
                    VariableType::Color,
                    &[("c1/mode1", VariableValue::Color(Color::WHITE))],
                ),
            ],
        };
        doc.get_mut(first)
            .expect("the layer")
            .bound
            .insert("fills/0/color".to_owned(), "v1".to_owned());
        doc.get_mut(second)
            .expect("the layer")
            .bound
            .insert("fills/0/color".to_owned(), "v2".to_owned());

        let model = VariablesModel::read(&doc, &[first, second]);
        assert_eq!(model.bindings[0].value, Fold::Mixed);
    }

    #[test]
    fn the_layers_mode_is_read_from_the_engine() {
        let (mut doc, id) = document_with_variables();
        doc.get_mut(id)
            .expect("the layer")
            .var_modes
            .insert(CollectionId::from("c1"), ModeId::from("c1/mode2"));
        let model = VariablesModel::read(&doc, &[id]);
        assert_eq!(
            model.collection_mode("c1").map(|mode| &mode.value),
            Some(&Fold::One(ModeChoice::Mode("c1/mode2".to_owned())))
        );
    }

    #[test]
    fn a_collection_with_one_mode_offers_no_choice() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![
                collection("c1", "Theme", &["Light"]),
                collection("c2", "Size", &["S", "M"]),
            ],
            variables: Vec::new(),
        };
        let model = VariablesModel::read(&doc, &[id]);
        let listed: Vec<&str> = model
            .modes
            .iter()
            .map(|row| row.collection.as_str())
            .collect();
        assert_eq!(
            listed,
            ["c2"],
            "only the collection with a choice is listed"
        );
    }

    #[test]
    fn the_groups_of_a_collection_are_read_with_their_ancestors() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "space/sm", "c1", VariableType::Number, &[]),
                variable("v2", "space/md", "c1", VariableType::Number, &[]),
                variable("v3", "color/brand/blue", "c1", VariableType::Color, &[]),
                variable("v4", "color/text", "c1", VariableType::Color, &[]),
                variable("v5", "plain", "c1", VariableType::String, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let groups = model.groups("c1");
        let paths: Vec<&str> = groups.iter().map(|group| group.path.as_str()).collect();
        assert_eq!(paths, ["color", "color/brand", "space"]);
        assert_eq!(groups[0].depth, 0);
        assert_eq!(groups[1].depth, 1);
        assert_eq!(groups[0].count, 2, "the two colour variables");
        assert_eq!(groups[1].count, 1, "the one brand variable");
        assert_eq!(groups[2].count, 2, "the two space variables");
    }

    #[test]
    fn the_search_matches_the_whole_name() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "color/brand/blue", "c1", VariableType::Color, &[]),
                variable("v2", "color/text", "c1", VariableType::Color, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let found = model.visible_variables("c1", None, "brand");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "v1");
        assert!(
            model
                .visible_variables("c1", None, "nothing at all")
                .is_empty(),
            "a search that finds nothing is not the same as a collection with no variables"
        );
    }

    #[test]
    fn the_group_filter_narrows_the_table() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "color/brand/blue", "c1", VariableType::Color, &[]),
                variable("v2", "space/sm", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let found = model.visible_variables("c1", Some("color"), "");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "v1");
    }

    #[test]
    fn a_new_collection_and_variable_get_the_first_name_nobody_has() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Collection", &["Light"])],
            variables: vec![variable("v1", "Color", "c1", VariableType::Color, &[])],
        };
        let model = VariablesModel::read(&doc, &[id]);
        assert_eq!(model.next_collection_name(), "Collection 2");
        assert_eq!(
            model.next_variable_name("c1", VariableType::Color),
            "Color 2",
            "a new colour variable is named after its kind"
        );
        assert_eq!(
            model.next_variable_name("c1", VariableType::Number),
            "Number"
        );
        assert_eq!(model.next_mode_name("c1"), "Mode");
    }

    // ── The commands ─────────────────────────────────────────────────────────

    #[test]
    fn a_command_for_a_change_carries_the_engines_own_id_and_params() {
        // The engine's command ids and the engine's parameter names.
        let (id, params) = VariablesAction::CreateCollection {
            name: "Theme".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.createCollection");
        assert_eq!(params["name"], json!("Theme"));
        assert_eq!(params["modes"], json!(["Mode 1"]));

        let (id, params) = VariablesAction::RenameCollection {
            collection: "c1".to_owned(),
            name: "Brand".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.renameCollection");
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["name"], json!("Brand"));

        let (id, params) = VariablesAction::DeleteCollection {
            collection: "c1".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.deleteCollection");
        assert_eq!(params["collection"], json!("c1"));

        let (id, params) = VariablesAction::ExtendCollection {
            collection: "c1".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.extendCollection");
        assert_eq!(params["collection"], json!("c1"));

        let (id, params) = VariablesAction::MoveCollection {
            collection: "c1".to_owned(),
            before: Some("c2".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.moveCollection");
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["before"], json!("c2"));
        // No `before`: the end of the list.
        let (_, params) = VariablesAction::MoveCollection {
            collection: "c1".to_owned(),
            before: None,
        }
        .command();
        assert!(params.get("before").is_none());

        let (id, params) = VariablesAction::SortVariables {
            collection: "c1".to_owned(),
            group: "brand".to_owned(),
            descending: true,
        }
        .command();
        assert_eq!(id, "variable.sort");
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["group"], json!("brand"));
        assert_eq!(params["descending"], json!(true));

        let (id, params) = VariablesAction::SortCollections { descending: false }.command();
        assert_eq!(id, "variable.sortCollections");
        assert_eq!(params["descending"], json!(false));

        let (id, params) = VariablesAction::DuplicateGroup {
            group: "theme".to_owned(),
            copy: "theme 2".to_owned(),
            members: vec![("v1".to_owned(), "theme/brand".to_owned())],
        }
        .command();
        assert_eq!(id, "command.batch");
        assert_eq!(params["label"], json!("Duplicate group"));
        assert_eq!(
            params["commands"][0]["command"],
            json!("variable.duplicate")
        );
        assert_eq!(params["commands"][0]["params"]["variable"], json!("v1"));
        assert_eq!(
            params["commands"][1]["params"]["variable"]["$ref"],
            json!("copy0")
        );
        assert_eq!(
            params["commands"][1]["params"]["name"],
            json!("theme 2/brand")
        );

        let (id, params) = VariablesAction::MoveVariable {
            variable: "v1".to_owned(),
            before: Some("v2".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.move");
        assert_eq!(params["variables"], json!(["v1"]));
        assert_eq!(params["before"], json!("v2"));
        let (_, params) = VariablesAction::MoveVariable {
            variable: "v1".to_owned(),
            before: None,
        }
        .command();
        assert!(params.get("before").is_none(), "no `before`: the end");

        let (id, params) = VariablesAction::MoveGroup {
            group: "a".to_owned(),
            to: "b/a".to_owned(),
            moves: vec![("v1".to_owned(), "b/a/one".to_owned())],
        }
        .command();
        assert_eq!(id, "command.batch");
        assert_eq!(params["label"], json!("Move group"));
        assert_eq!(params["commands"][0]["command"], json!("variable.update"));
        assert_eq!(params["commands"][0]["params"]["variable"], json!("v1"));
        assert_eq!(params["commands"][0]["params"]["name"], json!("b/a/one"));

        let (id, params) = VariablesAction::Batch {
            label: "Delete variables".to_owned(),
            steps: vec![("variable.delete".to_owned(), json!({"variable": "v1"}))],
        }
        .command();
        assert_eq!(id, "command.batch");
        assert_eq!(params["label"], json!("Delete variables"));
        assert_eq!(params["commands"][0]["command"], json!("variable.delete"));
        assert_eq!(params["commands"][0]["params"]["variable"], json!("v1"));

        let (id, params) = VariablesAction::AddMode {
            collection: "c1".to_owned(),
            name: "High contrast".to_owned(),
            from: Some("c1/mode1".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.addMode");
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["name"], json!("High contrast"));
        assert_eq!(params["from"], json!("c1/mode1"));

        let (id, params) = VariablesAction::RenameMode {
            collection: "c1".to_owned(),
            mode: "c1/mode2".to_owned(),
            name: "Night".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.renameMode");
        assert_eq!(params["mode"], json!("c1/mode2"));
        assert_eq!(params["name"], json!("Night"));

        let (id, params) = VariablesAction::RemoveMode {
            collection: "c1".to_owned(),
            mode: "c1/mode2".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.removeMode");
        assert_eq!(params["mode"], json!("c1/mode2"));

        let (id, params) = VariablesAction::MoveMode {
            collection: "c1".to_owned(),
            mode: "c1/mode2".to_owned(),
            to: 0,
        }
        .command();
        assert_eq!(id, "variable.moveMode");
        assert_eq!(params["to"], json!(0));

        let (id, params) = VariablesAction::CreateVariable {
            collection: "c1".to_owned(),
            name: "brand".to_owned(),
            kind: VariableType::Color,
            value: VariableValue::Color(Color::from_rgb8_const(0x22, 0x66, 0xcc)),
        }
        .command();
        assert_eq!(id, "variable.create");
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["name"], json!("brand"));
        assert_eq!(params["type"], json!("color"));
        assert_eq!(params["value"], json!("#2266CC"));

        let (id, params) = VariablesAction::SetValue {
            variable: "v1".to_owned(),
            mode: Some("c1/mode2".to_owned()),
            value: VariableValue::Number(12.0),
        }
        .command();
        assert_eq!(id, "variable.set");
        assert_eq!(params["variable"], json!("v1"));
        assert_eq!(params["mode"], json!("c1/mode2"));
        assert_eq!(params["value"], json!(12.0));

        // An alias names the variable it points at.
        let (id, params) = VariablesAction::SetValue {
            variable: "v1".to_owned(),
            mode: None,
            value: VariableValue::Alias("v2".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.set");
        assert_eq!(params["value"], json!({ "alias": "v2" }));
        assert!(
            params.get("mode").is_none(),
            "the default mode is the one the engine picks"
        );

        let (id, params) = VariablesAction::DeleteVariable {
            variable: "v1".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.delete");
        assert_eq!(params["variable"], json!("v1"));

        let (id, params) = VariablesAction::DuplicateVariable {
            variable: "v1".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.duplicate");
        assert_eq!(params["variable"], json!("v1"));

        let (id, params) = VariablesAction::RenameVariable {
            variable: "v1".to_owned(),
            name: "brand/blue".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.update");
        assert_eq!(params["variable"], json!("v1"));
        assert_eq!(params["name"], json!("brand/blue"));

        let (id, params) = VariablesAction::DescribeVariable {
            variable: "v1".to_owned(),
            description: "The brand blue".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.update");
        assert_eq!(params["description"], json!("The brand blue"));

        let (id, params) = VariablesAction::SetScopes {
            variable: "v1".to_owned(),
            scopes: Some(vec!["FRAME_FILL".to_owned()]),
        }
        .command();
        assert_eq!(id, "variable.update");
        assert_eq!(params["scopes"], json!(["FRAME_FILL"]));

        let (id, params) = VariablesAction::SetHiddenFromPublishing {
            variable: "v1".to_owned(),
            hidden: true,
        }
        .command();
        assert_eq!(id, "variable.update");
        assert_eq!(params["hiddenFromPublishing"], json!(true));

        let (id, params) = VariablesAction::SetCodeSyntax {
            variable: "v1".to_owned(),
            platform: "WEB".to_owned(),
            name: "var(--brand)".to_owned(),
        }
        .command();
        assert_eq!(id, "variable.update");
        assert_eq!(params["codeSyntax"], json!({ "WEB": "var(--brand)" }));

        let (id, params) = VariablesAction::ResetOverride {
            variable: "v1".to_owned(),
            mode: Some("c1/mode2".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.resetOverride");
        assert_eq!(params["mode"], json!("c1/mode2"));

        let (id, params) = VariablesAction::Bind {
            ids: vec![NodeId(7)],
            field: "fills/0/color".to_owned(),
            variable: Some("v1".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.bind");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["field"], json!("fills/0/color"));
        assert_eq!(params["variable"], json!("v1"));

        // Unbinding is the same command with a null variable.
        let (id, params) = VariablesAction::Bind {
            ids: vec![NodeId(7)],
            field: "fills/0/color".to_owned(),
            variable: None,
        }
        .command();
        assert_eq!(id, "variable.bind");
        assert!(params["variable"].is_null());

        let (id, params) = VariablesAction::SetMode {
            ids: vec![NodeId(7)],
            collection: "c1".to_owned(),
            mode: Some("c1/mode2".to_owned()),
        }
        .command();
        assert_eq!(id, "variable.setMode");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["collection"], json!("c1"));
        assert_eq!(params["mode"], json!("c1/mode2"));

        // Auto is the same command with a null mode.
        let (id, params) = VariablesAction::SetMode {
            ids: vec![NodeId(7)],
            collection: "c1".to_owned(),
            mode: None,
        }
        .command();
        assert_eq!(id, "variable.setMode");
        assert!(params["mode"].is_null());
    }

    #[test]
    fn a_group_drops_onto_another() {
        let (doc, id) = document_with();
        let mut doc = doc;
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "a/one", "c1", VariableType::Number, &[]),
                variable("v2", "a/two", "c1", VariableType::Number, &[]),
                variable("v3", "b/other", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let members: Vec<&VariableEntry> = model.variables_in("c1");
        let (to, mut moves) = group_drop(&members, "a", "b").expect("a can move onto b");
        assert_eq!(to, "b/a");
        moves.sort();
        assert_eq!(
            moves,
            vec![
                ("v1".to_owned(), "b/a/one".to_owned()),
                ("v2".to_owned(), "b/a/two".to_owned())
            ]
        );
        // Onto itself, into itself or onto its own parent: nothing.
        assert!(group_drop(&members, "a", "a").is_none());
        assert!(group_drop(&members, "a", "a/inside").is_none());
        assert!(
            group_drop(&members, "a", "").is_none(),
            "its parent is the top level"
        );

        // A taken name steps aside.
        let (doc, id) = document_with();
        let mut doc = doc;
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "a/one", "c1", VariableType::Number, &[]),
                variable("v2", "b/a/other", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let members: Vec<&VariableEntry> = model.variables_in("c1");
        let (to, _) = group_drop(&members, "a", "b").expect("it still moves");
        assert_eq!(to, "b/a 2", "the taken name steps aside");
    }

    #[test]
    fn a_click_selects_a_row_a_range_or_one_more() {
        let order: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| (*id).to_owned())
            .collect();
        let mut state = VariablesPanelState::new();
        state.select_clicked(&order, "b", ClickMode::Plain);
        assert_eq!(state.selected, ["b"]);
        assert_eq!(state.anchor.as_deref(), Some("b"));
        // Shift extends from the anchor through the rows.
        state.select_clicked(&order, "d", ClickMode::Range);
        assert_eq!(state.selected, ["b", "c", "d"]);
        // Cmd toggles one more on, then off.
        state.select_clicked(&order, "a", ClickMode::Toggle);
        assert_eq!(state.selected, ["b", "c", "d", "a"]);
        state.select_clicked(&order, "c", ClickMode::Toggle);
        assert_eq!(state.selected, ["b", "d", "a"]);
        // Shift with Cmd adds a range to what is selected, from an anchor still selected.
        state.select_clicked(&order, "d", ClickMode::Plain);
        state.select_clicked(&order, "b", ClickMode::Toggle);
        assert_eq!(state.selected, ["d", "b"]);
        state.select_clicked(&order, "c", ClickMode::RangeAdd);
        assert_eq!(state.selected, ["d", "b", "c"]);
        // A plain click starts over.
        state.select_clicked(&order, "d", ClickMode::Plain);
        assert_eq!(state.selected, ["d"]);
    }

    #[test]
    fn a_bulk_move_keeps_each_leaf_name() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "a/one", "c1", VariableType::Number, &[]),
                variable("v2", "b/two", "c1", VariableType::Number, &[]),
                variable("v3", "three", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let ids: Vec<String> = model
            .variables_in("c1")
            .iter()
            .map(|variable| variable.id.clone())
            .collect();
        let steps = model.move_steps(&ids, Some("g"));
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].1["name"], json!("g/one"));
        assert_eq!(steps[1].1["name"], json!("g/two"));
        assert_eq!(steps[2].1["name"], json!("g/three"));
        // Already there: no step.
        assert!(model.move_steps(&["v1".to_owned()], Some("a")).is_empty());
        let deletes = VariablesModel::delete_steps(&ids);
        assert_eq!(deletes.len(), 3);
        assert_eq!(deletes[0].0, "variable.delete");

        // The scopes: the union of what the kinds take, and the three settings.
        let scopes = model.bulk_scopes(&ids);
        assert!(!scopes.is_empty(), "a number variable has scopes");
        assert_eq!(model.scope_steps(&ids, None).len(), 3);
        assert_eq!(
            model.scope_steps(&ids, None)[0].1["scopes"],
            Value::Null,
            "every supported property"
        );
        assert_eq!(
            model.scope_steps(&ids, Some(&[]))[0].1["scopes"],
            json!([]),
            "hidden from pickers"
        );
        let (scope, _) = scopes[0];
        assert_eq!(
            model.scope_steps(&ids, Some(&[scope]))[0].1["scopes"],
            json!([scope]),
            "just one"
        );
        // The tri-state of what the selection shares, and the rows that change it.
        assert_eq!(model.bulk_hidden(&ids), Some(false), "none hidden");
        assert_eq!(model.bulk_scope(&ids, scope), Some(true), "all support it");
        let hidden = VariablesModel::hidden_steps(&ids, true);
        assert_eq!(hidden.len(), 3);
        assert_eq!(hidden[0].1["hiddenFromPublishing"], json!(true));
        let toggled = model.scope_toggle_steps(&ids, scope, false);
        assert_eq!(toggled.len(), 3);
        assert!(
            !toggled[0].1["scopes"]
                .as_array()
                .expect("a list")
                .iter()
                .any(|shown| shown == scope),
            "the scope is off"
        );
    }

    #[test]
    fn a_natural_order_reads_numbers_as_numbers() {
        use std::cmp::Ordering;

        assert_eq!(natural_cmp("a2", "a10"), Ordering::Less);
        assert_eq!(natural_cmp("a10", "a2"), Ordering::Greater);
        assert_eq!(natural_cmp("a1", "a1"), Ordering::Equal);
        assert_eq!(natural_cmp("a", "a1"), Ordering::Less);
        assert_eq!(natural_cmp("1", "x"), Ordering::Less, "digit runs first");
        assert_eq!(natural_cmp("", "a"), Ordering::Less);
        assert_eq!(
            natural_cmp("a01", "a1"),
            Ordering::Equal,
            "leading zeroes read the same"
        );
    }

    #[test]
    fn the_table_sorts_within_its_groups() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "a/one", "c1", VariableType::Number, &[]),
                variable("v2", "a/two", "c1", VariableType::Number, &[]),
                variable("v3", "a/three", "c1", VariableType::Number, &[]),
                variable("v4", "b/other", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let leaves = |rows: &[&VariableEntry]| -> Vec<String> {
            rows.iter()
                .map(|variable| variable.leaf().to_owned())
                .collect()
        };
        let mut rows: Vec<&VariableEntry> = model.variables_in("c1");
        VariablesModel::sort_rows(&mut rows, Some(&Sort::NAME));
        assert_eq!(leaves(&rows), ["one", "three", "two", "other"]);
        assert_eq!(
            rows.last().map(|v| v.group()),
            Some("b"),
            "groups stay together"
        );
        VariablesModel::sort_rows(
            &mut rows,
            Some(&Sort {
                mode: None,
                descending: true,
            }),
        );
        let a: Vec<&VariableEntry> = rows.iter().copied().filter(|v| v.group() == "a").collect();
        assert_eq!(leaves(&a), ["two", "three", "one"]);
        // The stored order is what a `None` sort leaves.
        let mut rows: Vec<&VariableEntry> = model.variables_in("c1");
        VariablesModel::sort_rows(&mut rows, None);
        assert_eq!(leaves(&rows), ["one", "two", "three", "other"]);
    }

    #[test]
    fn a_value_sort_orders_by_the_modes_values() {
        use std::cmp::Ordering;

        let number = |n| VariableValue::Number(n);
        assert_eq!(
            value_cmp(Some(&number(2.0)), Some(&number(10.0))),
            Ordering::Less,
            "numbers by value, not text"
        );
        assert_eq!(
            value_cmp(
                Some(&VariableValue::String("a2".to_owned())),
                Some(&VariableValue::String("a10".to_owned())),
            ),
            Ordering::Less,
            "text naturally"
        );
        assert_eq!(
            value_cmp(
                Some(&VariableValue::Boolean(false)),
                Some(&VariableValue::Boolean(true))
            ),
            Ordering::Less
        );
        // By type first: a colour before a number, and an unresolved value last.
        assert_eq!(
            value_cmp(
                Some(&VariableValue::Color(Color::from_rgb8_const(0, 0, 0))),
                Some(&number(1.0)),
            ),
            Ordering::Less
        );
        assert_eq!(value_cmp(None, Some(&number(1.0))), Ordering::Greater);
    }

    #[test]
    fn a_variable_moves_among_its_group() {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable("v1", "a/one", "c1", VariableType::Number, &[]),
                variable("v2", "a/two", "c1", VariableType::Number, &[]),
                variable("v3", "a/three", "c1", VariableType::Number, &[]),
                variable("v4", "b/other", "c1", VariableType::Number, &[]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let collection = &model.collections[0];
        let order: Vec<String> = model
            .variables_in("c1")
            .iter()
            .map(|variable| variable.id.clone())
            .collect();
        let before = |params: Value| params["before"].as_str().map(str::to_owned);
        assert_eq!(
            before(step_move(&order, collection, "v2", false).expect("moves up")),
            Some("v1".to_owned())
        );
        assert_eq!(
            before(step_move(&order, collection, "v2", true).expect("moves down")),
            Some("v4".to_owned()),
            "after v3 comes v4"
        );
        assert!(
            step_move(&order, collection, "v1", false).is_none(),
            "the first cannot move up"
        );
        assert!(
            step_move(&order, collection, "v3", true).is_none(),
            "the last of the group cannot move down"
        );
        assert!(
            step_move(&order, collection, "v4", true).is_none(),
            "a group of one cannot move"
        );
    }

    #[test]
    fn a_duplicated_group_takes_the_first_free_name() {
        let groups = vec!["theme".to_owned(), "theme 2".to_owned()];
        assert_eq!(duplicated_path("theme", &groups, &[]), "theme 3");
        assert_eq!(
            duplicated_path("color/theme", &["color/theme".to_owned()], &[]),
            "color/theme 2"
        );
        // A variable under the candidate's name makes it taken too.
        assert_eq!(
            duplicated_path("theme", &groups[..1], &["theme 2/x"]),
            "theme 3"
        );
    }

    #[test]
    fn a_group_rename_nests_with_a_slash() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::GroupName,
            text: "tone/brand".to_owned(),
            collection: Some("c1".to_owned()),
            mode: Some("color".to_owned()),
            renames: vec![("v1".to_owned(), "blue".to_owned())],
            ..VariableDraft::default()
        });
        assert_eq!(
            state.commit_open(),
            Some(VariablesAction::RenameGroup {
                collection: "c1".to_owned(),
                group: "color".to_owned(),
                renames: vec![("v1".to_owned(), "tone/brand/blue".to_owned())],
            }),
            "a slash in the typed name nests"
        );
    }

    #[test]
    fn a_group_rename_and_delete_are_one_undo_step() {
        let (id, params) = VariablesAction::RenameGroup {
            collection: "c1".to_owned(),
            group: "color".to_owned(),
            renames: vec![("v1".to_owned(), "brand/blue".to_owned())],
        }
        .command();
        assert_eq!(id, "command.batch");
        assert_eq!(params["commands"][0]["command"], json!("variable.update"));
        assert_eq!(params["commands"][0]["params"]["variable"], json!("v1"));
        assert_eq!(params["commands"][0]["params"]["name"], json!("brand/blue"));

        let (id, params) = VariablesAction::DeleteGroup {
            collection: "c1".to_owned(),
            group: "color".to_owned(),
            variables: vec!["v1".to_owned(), "v2".to_owned()],
        }
        .command();
        assert_eq!(id, "command.batch");
        assert_eq!(params["commands"].as_array().map(Vec::len), Some(2));
        assert_eq!(params["commands"][0]["command"], json!("variable.delete"));
    }

    #[test]
    fn the_engine_accepts_the_commands_the_panel_builds() {
        // The write path, end to end: the panel's command, the engine's
        // command, the engine's document.
        let (doc, id) = document_with();
        let mut session = Session::with_document(doc);
        session
            .execute("select.set", &json!({ "ids": [id.0] }))
            .expect("the layer is selected");

        let (command, params) = VariablesAction::CreateCollection {
            name: "Theme".to_owned(),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the collection is created");
        let doc = session.doc().expect("a document");
        assert_eq!(doc.variables.collections.len(), 1);
        assert_eq!(doc.variables.collections[0].name, "Theme");
        assert_eq!(
            doc.variables.collections[0].modes.len(),
            1,
            "a new collection has one mode"
        );
        let collection = doc.variables.collections[0].id.clone();

        let (command, params) = VariablesAction::CreateVariable {
            collection: collection.clone(),
            name: "brand".to_owned(),
            kind: VariableType::Color,
            value: VariableValue::Color(Color::from_rgb8_const(0x22, 0x66, 0xcc)),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the variable is created");
        let doc = session.doc().expect("a document");
        assert_eq!(doc.variables.variables.len(), 1);
        let variable = doc.variables.variables[0].id.clone();

        // The layer binds it, and the panel reads the binding back.
        let (command, params) = VariablesAction::Bind {
            ids: vec![id],
            field: "fills/0/color".to_owned(),
            variable: Some(variable.clone()),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the variable is bound");
        let doc = session.doc().expect("a document");
        let node = doc.node(id).expect("the layer");
        assert_eq!(
            node.bound.get("fills/0/color").map(String::as_str),
            Some(variable.as_str())
        );

        // And the layer's mode for the collection.
        let mode = doc.variables.collections[0].modes[0].id.clone();
        let (command, params) = VariablesAction::SetMode {
            ids: vec![id],
            collection: collection.clone(),
            mode: Some(mode.clone()),
        }
        .command();
        session.execute(&command, &params).expect("the mode is set");
        let doc = session.doc().expect("a document");
        let node = doc.node(id).expect("the layer");
        assert_eq!(
            node.var_modes.get(&collection).map(String::as_str),
            Some(mode.as_str())
        );

        // Extending makes a collection that follows the first.
        let (command, params) = VariablesAction::ExtendCollection {
            collection: collection.clone(),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the collection is extended");
        let doc = session.doc().expect("a document");
        assert_eq!(doc.variables.collections.len(), 2);
        let extended = doc.variables.collections[1].id.clone();
        // Moving puts it before the one it followed.
        let (command, params) = VariablesAction::MoveCollection {
            collection: extended.clone(),
            before: Some(collection.clone()),
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the collection moves");
        let doc = session.doc().expect("a document");
        assert_eq!(doc.variables.collections[0].id, extended);

        let (command, params) = VariablesAction::SortVariables {
            collection: collection.clone(),
            group: String::new(),
            descending: true,
        }
        .command();
        session
            .execute(&command, &params)
            .expect("the variables sort");
        let (command, params) = VariablesAction::SortCollections { descending: false }.command();
        session
            .execute(&command, &params)
            .expect("the collections sort");
    }

    // ── The panel's own state ────────────────────────────────────────────────

    #[test]
    fn the_search_follows_what_has_been_typed() {
        let mut state = VariablesPanelState::new();
        assert!(!state.is_busy(), "nothing is being typed");
        state.draft = Some(VariableDraft {
            field: VariableField::Search,
            text: String::new(),
            ..VariableDraft::default()
        });
        assert!(state.is_busy(), "a field is open");
        state.handle_key("b", gpui::Modifiers::none());
        state.handle_key("r", gpui::Modifiers::none());
        assert_eq!(state.filter(), "br", "the table follows the query");
        assert!(
            state.handle_key("enter", gpui::Modifiers::none()).is_none(),
            "the search is not an edit of the document"
        );
        assert_eq!(state.query, "br", "and it is committed");
        assert!(!state.is_busy(), "the field closed");
    }

    #[test]
    fn typing_a_name_commits_it_and_typing_a_nothing_does_not() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableName,
            text: "brand/blue".to_owned(),
            variable: Some("v1".to_owned()),
            ..VariableDraft::default()
        });
        let action = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("the typed name is a change");
        assert_eq!(
            action,
            VariablesAction::RenameVariable {
                variable: "v1".to_owned(),
                name: "brand/blue".to_owned()
            }
        );

        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableName,
            text: String::new(),
            variable: Some("v1".to_owned()),
            ..VariableDraft::default()
        });
        assert!(state.handle_key("enter", gpui::Modifiers::none()).is_none());
        assert!(
            !state.is_busy(),
            "the field closes even when it commits nothing"
        );
    }

    #[test]
    fn a_grouped_name_keeps_its_group() {
        // The row shows the last part under the group's header, so the field
        // edits that and the group the draft was opened under stays.
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableName,
            text: "blue".to_owned(),
            variable: Some("v1".to_owned()),
            group: Some("color/brand".to_owned()),
            ..VariableDraft::default()
        });
        assert_eq!(
            state.handle_key("enter", gpui::Modifiers::none()),
            Some(VariablesAction::RenameVariable {
                variable: "v1".to_owned(),
                name: "color/brand/blue".to_owned()
            })
        );
    }

    #[test]
    fn opening_a_draft_commits_the_previous_one() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableName,
            text: "first".to_owned(),
            variable: Some("v1".to_owned()),
            ..VariableDraft::default()
        });
        let action = state.open(VariableDraft {
            field: VariableField::VariableName,
            text: "second".to_owned(),
            variable: Some("v2".to_owned()),
            ..VariableDraft::default()
        });
        assert_eq!(
            action,
            Some(VariablesAction::RenameVariable {
                variable: "v1".to_owned(),
                name: "first".to_owned()
            }),
            "the field that was left commits"
        );
        assert_eq!(
            state.draft.as_ref().map(|draft| draft.text.as_str()),
            Some("second"),
            "and the new one is open"
        );
    }

    #[gpui::test]
    fn a_colour_swatch_opens_its_value_draft(cx: &mut gpui::TestAppContext) {
        // The swatch is the value's trigger, as the hex text beside it is: both
        // open the one draft the field edits.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let swatch = bounds(window, "variables-value-v1-c1/mode1-swatch");
        window.simulate_click(swatch.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let draft =
            window.update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().draft.clone()));
        let Some(draft) = draft else {
            panic!("the swatch opens a draft");
        };
        assert_eq!(draft.field, VariableField::Value);
        assert_eq!(draft.variable.as_deref(), Some("v1"));
        assert_eq!(draft.mode.as_deref(), Some("c1/mode1"));
    }

    #[gpui::test]
    fn the_new_group_item_moves_the_variable(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let menu = bounds(window, "variables-row-v1-menu");
        window.simulate_click(menu.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let item = bounds(window, "variables-row-v1-new-group");
        window.simulate_click(item.center(), gpui::Modifiers::none());
        window.run_until_parked();
        // The group it sets only exists once the engine applies the batch, which
        // this host only records: the command is what is asserted.
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(asked.last(), Some(VariablesAction::Batch { steps, .. })
                if steps.iter().any(|(_, params)| params["name"] == json!("color/New group/brand"))),
            "{asked:?}"
        );
    }

    #[gpui::test]
    fn the_bulk_new_group_item_moves_the_selection(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "color/accent",
            "c1",
            VariableType::Color,
            &[(
                "c1/mode1",
                VariableValue::Color(Color::from_rgb8_const(0x11, 0x22, 0x33)),
            )],
        ));
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let menu = bounds(window, "variables-row-v1-menu");
        window.simulate_click(menu.center(), gpui::Modifiers::none());
        window.run_until_parked();
        // The click selects the row it is on, so the multi-selection is set up after it.
        window.update(|_, cx| {
            root.update(cx, |host, cx| {
                let mut state = host.state.borrow_mut();
                state.selected = vec!["v1".to_owned(), "v2".to_owned()];
                state.anchor = Some("v1".to_owned());
                cx.notify();
            });
        });
        draw(&root, window);
        let item = bounds(window, "variables-row-v1-bulk-new-group");
        window.simulate_click(item.center(), gpui::Modifiers::none());
        window.run_until_parked();
        // The group it sets only exists once the engine applies the batch, which
        // this host only records: the command is what is asserted, for the whole
        // selection in one batch.
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(asked.last(), Some(VariablesAction::Batch { steps, .. })
                if steps.iter().any(|(_, params)| params["name"] == json!("color/New group/brand"))
                    && steps.iter().any(|(_, params)| params["name"] == json!("color/New group/accent"))),
            "{asked:?}"
        );
    }

    #[test]
    fn a_name_is_found_past_the_old_cap() {
        // Only the ten-thousandth candidate is free: the search must not stop.
        let taken = |name: &str| name != "Layer 10000";
        assert_eq!(unique_name("Layer", taken), "Layer 10000");
    }

    #[test]
    fn a_swatch_keeps_its_alpha() {
        assert_eq!(
            swatch_rgba(Color::from_rgba8(0x22, 0x66, 0xcc, 128)),
            0x2266_cc80,
            "half alpha is half alpha, not opaque"
        );
        assert_eq!(
            swatch_rgba(Color::from_rgb8_const(0x22, 0x66, 0xcc)),
            0x2266_ccff
        );
    }

    #[test]
    fn a_digit_run_is_compared_as_its_number_without_overflow() {
        use std::cmp::Ordering;
        // Past u128 the run is still a number: length first, then text.
        assert_eq!(
            natural_cmp(
                "a123456789012345678901234567890123456789",
                "a123456789012345678901234567890123456790"
            ),
            Ordering::Less
        );
        assert_eq!(natural_cmp("2", "10"), Ordering::Less);
        assert_eq!(natural_cmp("007", "7"), Ordering::Equal, "leading zeros");
        assert_eq!(natural_cmp("item 10", "item 9"), Ordering::Greater);
    }

    #[test]
    fn a_boolean_text_is_true_false_or_nothing() {
        use figcraft_doc::{VariableType, VariableValue};
        let parse = |text: &str| parse_value(VariableType::Boolean, text, None);
        assert_eq!(parse("true"), Some(VariableValue::Boolean(true)));
        assert_eq!(parse(" false "), Some(VariableValue::Boolean(false)));
        assert_eq!(parse("nope"), None, "a typo is not false");
    }

    #[gpui::test]
    fn the_code_syntax_fields_are_one_per_platform(cx: &mut gpui::TestAppContext) {
        // Each platform's field is its own element: they used to share one id.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let menu = bounds(window, "variables-row-v1-menu");
        window.simulate_click(menu.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let details = bounds(window, "variables-row-v1-details");
        window.simulate_click(details.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        for platform in figcraft_doc::CODE_PLATFORMS {
            let selector: &'static str =
                Box::leak(format!("variables-field-code-syntax-{platform}").into_boxed_str());
            assert!(
                window.debug_bounds(selector).is_some(),
                "the {platform} field is its own element"
            );
        }
    }

    #[gpui::test]
    fn the_details_window_closes(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let menu = bounds(window, "variables-row-v1-menu");
        window.simulate_click(menu.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let open = bounds(window, "variables-row-v1-details");
        window.simulate_click(open.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let close = bounds(window, "variables-details-v1-close");
        window.simulate_click(close.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let details = window
            .update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().details.clone()));
        assert!(details.is_none(), "the details window closes");
    }

    #[gpui::test]
    fn the_header_create_button_opens_the_kind_menu(cx: &mut gpui::TestAppContext) {
        // The chip in the table's header row opens the same kinds menu as the row
        // below the variables, drawn once under the header.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-create-variable-menu")
                .is_none(),
            "the kind menu starts closed"
        );
        let chip = bounds(window, "variables-create-variable-top");
        window.simulate_click(chip.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-create-variable-menu")
                .is_some(),
            "the header chip opens the kind menu"
        );
        for kind in VARIABLE_TYPES {
            let selector: &'static str =
                Box::leak(format!("variables-create-variable-{}", kind.id()).into_boxed_str());
            assert!(
                window.debug_bounds(selector).is_some(),
                "the menu offers {kind:?}"
            );
        }
        let menu =
            window.update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().menu.clone()));
        assert_eq!(menu, Some(VariablesMenu::CreateVariable));
    }

    #[gpui::test]
    fn a_colour_swatch_opens_the_picker_when_one_is_hosted(cx: &mut gpui::TestAppContext) {
        // With a picker shared by the surface, the swatch opens it for its variable;
        // without one it opens the text draft (pinned by the test above).
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        let color_state = Rc::new(RefCell::new(
            crate::engine::panel_colorpicker::ColorPickerState::default(),
        ));
        window.update(|_, cx| {
            root.update(cx, |host, _| {
                host.state.borrow_mut().color_state = Some(color_state.clone());
            })
        });
        draw(&root, window);
        let swatch = bounds(window, "variables-value-v1-c1/mode1-swatch");
        window.simulate_click(swatch.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert_eq!(
            color_state.borrow().open,
            Some(crate::engine::panel_colorpicker::ColorTarget::Variable {
                id: "v1".to_owned(),
                mode: "c1/mode1".to_owned()
            }),
            "the swatch opens the picker for its variable"
        );
    }

    #[test]
    fn a_scrub_is_faster_above_and_slower_below() {
        assert_eq!(scrub_speed(0.0), 1.0);
        assert_eq!(scrub_speed(100.0), 1.0, "the band's edge is the usual rate");
        assert_eq!(scrub_speed(101.0), 2.0);
        assert_eq!(scrub_speed(-100.0), 1.0);
        assert_eq!(scrub_speed(-101.0), 0.5);
        assert_eq!(scrub_speed(-201.0), 0.25);
    }

    #[gpui::test]
    fn a_number_cell_scrubs(cx: &mut gpui::TestAppContext) {
        // A sideways drag on a number cell pulls its value: half a step a point
        // (10 points are 5 steps), committed once on release.
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![variable(
                "v1",
                "size/gap",
                "c1",
                VariableType::Number,
                &[("c1/mode1", VariableValue::Number(10.0))],
            )],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let cell = bounds(window, "variables-value-v1-c1/mode1");
        let at = cell.center();
        window.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        window.simulate_mouse_move(
            at + gpui::point(px(10.0), px(0.0)),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        window.simulate_mouse_up(
            at + gpui::point(px(10.0), px(0.0)),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::SetValue {
                variable: "v1".to_owned(),
                mode: Some("c1/mode1".to_owned()),
                value: VariableValue::Number(15.0)
            }),
            "ten points are five steps"
        );
        // Shift pulls ten times as far: ten more points are fifty steps.
        window.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        window.simulate_mouse_move(
            at + gpui::point(px(10.0), px(0.0)),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers {
                shift: true,
                ..gpui::Modifiers::none()
            },
        );
        window.simulate_mouse_up(
            at + gpui::point(px(10.0), px(0.0)),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::SetValue {
                variable: "v1".to_owned(),
                mode: Some("c1/mode1".to_owned()),
                value: VariableValue::Number(60.0)
            }),
            "Shift is ten times the rate: ten points are fifty steps from 10"
        );
    }

    #[gpui::test]
    fn a_scrub_from_another_cell_does_not_move_this_one(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![variable(
                "v1",
                "size/gap",
                "c1",
                VariableType::Number,
                &[("c1/mode1", VariableValue::Number(10.0))],
            )],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        // A scrub that began on another cell, left set as a release outside would.
        window.update(|_, cx| {
            root.update(cx, |host, _| {
                host.state.borrow_mut().scrub = Some(Scrub {
                    variable: "other".to_owned(),
                    mode: "c1/mode1".to_owned(),
                    last_x: 0.0,
                    start_y: 0.0,
                    from: 10.0,
                    steps: 0.0,
                });
            });
        });
        draw(&root, window);
        let cell = bounds(window, "variables-value-v1-c1/mode1");
        window.simulate_mouse_move(
            cell.center() + gpui::point(px(10.0), px(0.0)),
            None,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            asked.is_empty(),
            "another cell's scrub wrote nothing: {asked:?}"
        );
    }

    #[gpui::test]
    fn a_click_below_the_rows_clears_the_selection(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let name = bounds(window, "variables-row-v1-name");
        window.simulate_click(name.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let selected = window
            .update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().selected.clone()));
        assert_eq!(selected, vec!["v1".to_owned()], "the row selects");
        draw(&root, window);
        let empty = bounds(window, "variables-empty-space");
        window.simulate_click(empty.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let selected = window
            .update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().selected.clone()));
        assert!(selected.is_empty(), "a click below the rows clears it");
    }

    #[test]
    fn a_step_is_alt_alone_on_an_arrow() {
        use gpui::Modifiers;
        let alt = Modifiers {
            alt: true,
            ..Modifiers::none()
        };
        assert_eq!(Step::of("up", alt), Some(Step::Up));
        assert_eq!(Step::of("down", alt), Some(Step::Down));
        assert_eq!(Step::of("up", Modifiers::none()), None, "no alt, no step");
        assert_eq!(
            Step::of("up", Modifiers { shift: true, ..alt }),
            None,
            "a chord with shift is the editor's"
        );
        assert_eq!(Step::of("left", alt), None, "only up and down step");
    }

    #[test]
    fn a_picker_marks_the_current_value() {
        assert_eq!(picker_label(Some("v2"), "v2", "brand"), "✓ brand");
        assert_eq!(picker_label(Some("v2"), "v3", "accent"), "accent");
        assert_eq!(picker_label(None, "v3", "accent"), "accent");
    }

    #[test]
    fn an_alias_target_that_would_cycle_is_left_out() {
        let (mut doc, id) = document_with();
        let value = |v: &str| ("c1/mode1", VariableValue::Alias(v.to_owned()));
        let plain = (
            "c1/mode1",
            VariableValue::Color(Color::from_rgb8_const(1, 2, 3)),
        );
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable(
                    "v1",
                    "color/a",
                    "c1",
                    VariableType::Color,
                    std::slice::from_ref(&plain),
                ),
                variable("v2", "color/b", "c1", VariableType::Color, &[value("v1")]),
                variable("v3", "color/c", "c1", VariableType::Color, &[plain]),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        assert!(
            !alias_allowed(&model, "v1", "v2"),
            "v2 already aliases v1: a cycle"
        );
        assert!(alias_allowed(&model, "v1", "v3"));
        assert!(alias_allowed(&model, "v2", "v3"));
    }

    #[test]
    fn the_bulk_tabs_read_shared_scopes_and_all_supported() {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "size/gap",
            "c1",
            VariableType::Number,
            &[("c1/mode1", VariableValue::Number(4.0))],
        ));
        let ids = vec!["v1".to_owned(), "v2".to_owned()];
        doc.variables.variables[0].scopes = Some(Vec::new());
        let model = VariablesModel::read(&doc, &[id]);
        // Only the scopes both kinds have.
        let common = model.common_scopes(&ids);
        for scope in &common {
            assert!(figcraft_doc::scopes_for(VariableType::Color).contains(scope));
            assert!(figcraft_doc::scopes_for(VariableType::Number).contains(scope));
        }
        assert_eq!(
            model.common_scopes(&["v1".to_owned()]),
            figcraft_doc::scopes_for(VariableType::Color).to_vec(),
            "one variable has all of its kind's"
        );
        // One all, one none is a mix; all or none read their own mark.
        assert_eq!(model.bulk_all_supported(&ids), None, "a mix");
        doc.variables.variables[0].scopes = None;
        doc.variables.variables[1].scopes = None;
        let model = VariablesModel::read(&doc, &[id]);
        assert_eq!(model.bulk_all_supported(&ids), Some(true));
        doc.variables.variables[0].scopes = Some(Vec::new());
        doc.variables.variables[1].scopes = Some(Vec::new());
        let model = VariablesModel::read(&doc, &[id]);
        assert_eq!(model.bulk_all_supported(&ids), Some(false));
    }

    #[test]
    fn a_new_group_is_named_under_the_variables_group() {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "color/New group/blue",
            "c1",
            VariableType::Color,
            &[(
                "c1/mode1",
                VariableValue::Color(Color::from_rgb8_const(1, 2, 3)),
            )],
        ));
        let model = VariablesModel::read(&doc, &[id]);
        let (group, steps) = model
            .new_group(&["v1".to_owned()])
            .expect("a group is made");
        assert_eq!(group, "color/New group 2", "the taken name is stepped past");
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].1["name"], json!("color/New group 2/brand"));
    }

    #[test]
    fn a_header_click_sorts_then_reverses() {
        let first = Sort::clicked(None, Some("m1"));
        assert_eq!(first.mode.as_deref(), Some("m1"));
        assert!(!first.descending, "a new column starts ascending");
        let again = Sort::clicked(Some(&first), Some("m1"));
        assert!(again.descending, "the same column reverses");
        let other = Sort::clicked(Some(&again), None);
        assert_eq!(other.mode, None);
        assert!(!other.descending, "another column starts ascending");
    }

    #[test]
    fn a_gone_group_and_a_gone_mode_sort_clear() {
        let mut state = VariablesPanelState::new();
        state.group = Some("color".to_owned());
        state.sort = Some(Sort {
            mode: Some("c1/mode9".to_owned()),
            descending: true,
        });
        let groups = ["color".to_owned()];
        let modes = ["c1/mode1".to_owned()];
        state.settle(&groups, &modes);
        assert_eq!(state.group.as_deref(), Some("color"), "a shown group stays");
        assert_eq!(
            state.sort, None,
            "a sort by a mode the collection lacks goes"
        );
        state.settle(&[], &modes);
        assert_eq!(state.group, None, "a group that is gone clears");
    }

    #[test]
    fn cancel_goes_draft_then_menu_then_selection() {
        let mut state = VariablesPanelState::new();
        state.selected = vec!["v1".to_owned()];
        state.anchor = Some("v1".to_owned());
        state.menu = Some(VariablesMenu::Sort);
        state.draft = Some(VariableDraft::default());
        assert!(state.cancel(), "the draft first");
        assert!(state.draft.is_none() && state.menu.is_some());
        assert!(state.cancel(), "then the menu");
        assert!(state.menu.is_none() && !state.selected.is_empty());
        assert!(state.cancel(), "then the selection");
        assert!(state.selected.is_empty() && state.anchor.is_none());
        assert!(!state.cancel(), "nothing left to cancel");
    }

    #[test]
    fn bulk_ids_are_shown_editable_and_in_order() {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "color/accent",
            "c1",
            VariableType::Color,
            &[(
                "c1/mode1",
                VariableValue::Color(Color::from_rgb8_const(0x11, 0x22, 0x33)),
            )],
        ));
        let mut model = VariablesModel::read(&doc, &[id]);
        let collection = model.collections[0].clone();
        // One row is no bulk, and a row outside the selection is none either.
        assert!(bulk_ids(&model, &collection, &["v1".to_owned()], "v1").is_empty());
        assert!(bulk_ids(
            &model,
            &collection,
            &["v1".to_owned(), "v2".to_owned()],
            "x"
        )
        .is_empty());
        // The selection reads in table order, and ids the table doesn't show are gone.
        let selected = vec!["v2".to_owned(), "v1".to_owned(), "gone".to_owned()];
        assert_eq!(
            bulk_ids(&model, &collection, &selected, "v2"),
            vec!["v1", "v2"]
        );
        // An inherited variable is left out.
        model.collections[0].variables[0].extends = Some("parent".to_owned());
        assert_eq!(bulk_ids(&model, &collection, &selected, "v2"), vec!["v2"]);
    }

    #[test]
    fn cancel_drops_the_draft_without_an_action() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableName,
            text: "typed".to_owned(),
            variable: Some("v1".to_owned()),
            ..VariableDraft::default()
        });
        assert!(state.cancel(), "there was something to give up");
        assert!(!state.is_busy(), "the field is gone");
        assert!(
            state.commit_open().is_none(),
            "and giving up committed nothing"
        );
    }

    #[test]
    fn typing_a_colour_commits_it_and_typing_a_nonsense_colour_does_not() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::Value,
            text: "#2266CC".to_owned(),
            variable: Some("v1".to_owned()),
            mode: Some("c1/mode1".to_owned()),
            kind: Some(VariableType::Color),
            ..VariableDraft::default()
        });
        let action = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("the typed colour is a change");
        match action {
            VariablesAction::SetValue {
                variable,
                mode,
                value,
            } => {
                assert_eq!(variable, "v1");
                assert_eq!(mode.as_deref(), Some("c1/mode1"));
                match value {
                    VariableValue::Color(color) => {
                        assert_eq!(color.to_hex(), "2266CC");
                    }
                    other => panic!("expected a colour, got {other:?}"),
                }
            }
            other => panic!("expected a value, got {other:?}"),
        }

        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::Value,
            text: "not a colour".to_owned(),
            variable: Some("v1".to_owned()),
            mode: Some("c1/mode1".to_owned()),
            kind: Some(VariableType::Color),
            ..VariableDraft::default()
        });
        assert!(
            state.handle_key("enter", gpui::Modifiers::none()).is_none(),
            "a colour that is not a colour commits nothing"
        );
    }

    #[test]
    fn the_first_key_replaces_the_text_that_was_there() {
        let mut state = VariablesPanelState::new();
        state.draft = Some(VariableDraft {
            field: VariableField::VariableDescription,
            text: "The brand blue".to_owned(),
            variable: Some("v1".to_owned()),
            ..VariableDraft::default()
        });
        state.handle_key("x", gpui::Modifiers::none());
        let action = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("the description is a change");
        assert_eq!(
            action,
            VariablesAction::DescribeVariable {
                variable: "v1".to_owned(),
                description: "x".to_owned()
            }
        );
    }

    // ── The panel, in a window ───────────────────────────────────────────────

    /// A host for the section in a window: it draws the section, remembers
    /// what the section asked for, and does what it is asked.
    struct Host {
        model: VariablesModel,
        state: Rc<RefCell<VariablesPanelState>>,
        asked: Rc<RefCell<Vec<VariablesAction>>>,
        /// Borrows the state inside `run_variables_action`, as a re-entrant
        /// observer could: a site that holds a borrow across the call panics.
        reenter: bool,
    }

    impl Host {
        fn new(model: VariablesModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(VariablesPanelState::new())),
                asked: Rc::new(RefCell::new(Vec::new())),
                reenter: false,
            }
        }
    }

    impl VariablesHost for Host {
        fn run_variables_action(
            &mut self,
            action: VariablesAction,
            cx: &mut Context<Self>,
        ) -> Option<serde_json::Value> {
            self.asked.borrow_mut().push(action);
            if self.reenter {
                let _ = self.state.borrow();
            }
            cx.notify();
            None
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            let model = self.model.clone();
            let state = Rc::clone(&self.state);
            variables_section(&model, &state, cx)
        }
    }

    /// Open a window with the section in it, over the given model.
    fn open_section(
        cx: &mut gpui::TestAppContext,
        model: VariablesModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        crate::engine::ui::test_window(cx, |_, _| Host::new(model))
    }

    /// Draw the section in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(320.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the section draws.
    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the section draws {selector}"))
    }

    #[gpui::test]
    fn the_section_draws_the_document_s_variables(cx: &mut gpui::TestAppContext) {
        // The render test: the section, on its own, in a real window, showing
        // the document's collections, its modes and its variables.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        // The collection is on screen, with its count.
        let collection = bounds(window, "variables-collection-c1");
        assert!(
            collection.size.height > px(0.0),
            "the collection is on screen: {collection:?}"
        );
        assert!(
            window
                .debug_bounds("variables-collection-c1-count")
                .is_some(),
            "the collection says how many variables it holds"
        );
        // The modes are on screen, by the engine's own ids.
        let mode = bounds(window, "variables-mode-c1/mode1");
        assert!(
            mode.size.height > px(0.0),
            "the mode is on screen: {mode:?}"
        );
        // And the variable's value in that mode.
        let value = bounds(window, "variables-value-v1-c1/mode1");
        assert!(
            value.size.height > px(0.0),
            "the value is on screen: {value:?}"
        );
    }

    #[gpui::test]
    fn the_section_shows_the_empty_state_when_there_are_no_collections(
        cx: &mut gpui::TestAppContext,
    ) {
        // figcraft's empty state, word for word.
        let (doc, id) = document_with();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let selector: &'static str =
            Box::leak(format!("variables-empty-{NO_COLLECTIONS}").into_boxed_str());
        assert!(
            window.debug_bounds(selector).is_some(),
            "the section says figcraft's own words"
        );
        assert!(
            window
                .debug_bounds("variables-empty-create-collection")
                .is_some(),
            "and offers the way to create one"
        );
    }

    #[gpui::test]
    fn a_row_click_selects_it(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let variable = model.variables_in("c1")[0].id.clone();
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let selector: &'static str =
            Box::leak(format!("variables-row-{variable}").into_boxed_str());
        let row = bounds(window, selector);
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let selected = window
            .update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().selected.clone()));
        assert_eq!(selected, [variable]);
    }

    /// Dispatch the two events of a double click: the test facility's
    /// `simulate_click` always reports one click.
    fn double_click(window: &mut VisualTestContext, at: gpui::Point<gpui::Pixels>) {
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
    }

    #[gpui::test]
    fn a_variable_renames_in_place(cx: &mut gpui::TestAppContext) {
        // The field is drawn where the name was, takes the keyboard, and
        // Enter asks the engine for the typed name.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let variable = model.variables_in("c1")[0].id.clone();
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let selector: &'static str =
            Box::leak(format!("variables-row-{variable}-name").into_boxed_str());
        let name = bounds(window, selector);
        double_click(window, name.center());
        window.run_until_parked();
        draw(&root, window);

        let selector: &'static str =
            Box::leak(format!("variables-row-{variable}-rename-field").into_boxed_str());
        assert!(
            window.debug_bounds(selector).is_some(),
            "the field is drawn where the name was"
        );
        window.simulate_keystrokes("n e w enter");
        window.run_until_parked();

        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::RenameVariable {
                variable,
                name: "color/new".to_owned()
            }),
            "the typed name is asked for, under the group the row showed it in"
        );
    }

    #[gpui::test]
    fn a_group_renames_in_place(cx: &mut gpui::TestAppContext) {
        // The last of the four rename sites: a double click on the group row
        // edits its last part, and every variable under it moves with it.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let name = bounds(window, "variables-group-color-name");
        double_click(window, name.center());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-group-color-rename-field")
                .is_some(),
            "the field is drawn where the name was"
        );
        window.simulate_keystrokes("n e w enter");
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::RenameGroup {
                collection: "c1".to_owned(),
                group: "color".to_owned(),
                renames: vec![("v1".to_owned(), "new/brand".to_owned())]
            }),
            "the typed name is asked for, with every variable under it"
        );
    }

    #[gpui::test]
    fn a_variable_drags_onto_a_group_row(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "size/gap",
            "c1",
            VariableType::Number,
            &[("c1/mode1", VariableValue::Number(4.0))],
        ));
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let row = bounds(window, "variables-row-v1-name");
        let group = bounds(window, "variables-group-size");
        window.simulate_mouse_down(
            row.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_move(
            group.center(),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_up(
            group.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(
                asked.last(),
                Some(VariablesAction::Batch { steps, .. })
                    if steps.iter().any(|(command, params)| command == "variable.update"
                        && params["name"] == json!("size/brand"))
            ),
            "the variable moves into the group: {asked:?}"
        );
        // Dropped on its own group: nothing is asked.
        let before = asked.len();
        let row = bounds(window, "variables-row-v2-name");
        let own = bounds(window, "variables-group-size");
        window.simulate_mouse_down(
            row.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_move(
            own.center(),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_up(
            own.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(asked.len(), before, "a drop on its own group asks nothing");
    }

    #[gpui::test]
    fn a_group_row_drags_onto_another(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "size/gap",
            "c1",
            VariableType::Number,
            &[("c1/mode1", VariableValue::Number(4.0))],
        ));
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let size = bounds(window, "variables-group-size");
        let color = bounds(window, "variables-group-color");
        window.simulate_mouse_down(
            size.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_move(
            color.center(),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_up(
            color.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(
                asked.last(),
                Some(VariablesAction::MoveGroup { group, to, .. })
                    if group == "size" && to == "color/size"
            ),
            "the group nests in the one it was dropped on: {asked:?}"
        );
    }

    #[gpui::test]
    fn a_collection_row_drags_to_reorder(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with_variables();
        doc.variables
            .collections
            .push(collection("c2", "Second", &["Light"]));
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let second = bounds(window, "variables-collection-c2");
        let first = bounds(window, "variables-collection-c1");
        window.simulate_mouse_down(
            second.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        // A frame records the rows while the drag is down.
        draw(&root, window);
        window.simulate_mouse_move(
            first.center(),
            Some(gpui::MouseButton::Left),
            gpui::Modifiers::none(),
        );
        draw(&root, window);
        window.simulate_mouse_up(
            first.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            asked.iter().any(|action| matches!(
                action,
                VariablesAction::MoveCollection { collection, before }
                    if collection == "c2" && before.as_deref() == Some("c1")
            )),
            "the collection is moved before the first: {asked:?}"
        );
    }

    #[gpui::test]
    fn a_mode_header_click_sorts(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let name = bounds(window, "variables-mode-c1/mode1-name");
        window.simulate_click(name.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let sort =
            window.update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().sort.clone()));
        assert_eq!(
            sort.map(|sort| sort.mode),
            Some(Some("c1/mode1".to_owned())),
            "the mode header sorts by its column"
        );
    }

    #[gpui::test]
    fn a_mode_renames_in_place(cx: &mut gpui::TestAppContext) {
        // The mode chip renames on a double click, as the reference's mode
        // header does, and Enter asks the engine for the typed name.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let name = bounds(window, "variables-mode-c1/mode1-name");
        double_click(window, name.center());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-mode-c1/mode1-rename-field")
                .is_some(),
            "the field is drawn where the name was"
        );
        window.simulate_keystrokes("n e w enter");
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::RenameMode {
                collection: "c1".to_owned(),
                mode: "c1/mode1".to_owned(),
                name: "new".to_owned()
            }),
            "the typed name is asked for"
        );
    }

    #[gpui::test]
    fn a_menu_button_keeps_its_menu_open(cx: &mut gpui::TestAppContext) {
        // The row under the button would close what the button opened.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let button = bounds(window, "variables-collection-c1-menu");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-collection-c1-rename")
                .is_some(),
            "the menu is still open"
        );
    }

    #[gpui::test]
    fn a_menu_rename_takes_the_keyboard(cx: &mut gpui::TestAppContext) {
        // Opening a rename from a menu focuses its field, as double clicking does.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let button = bounds(window, "variables-collection-c1-menu");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let rename = bounds(window, "variables-collection-c1-rename");
        window.simulate_click(rename.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-collection-c1-rename-field")
                .is_some(),
            "the field draws"
        );
        window.simulate_keystrokes("x y");
        window.run_until_parked();
        let text = window.update(|_, cx| {
            root.read_with(cx, |host, _| {
                host.state.borrow().draft.clone().map(|draft| draft.text)
            })
        });
        assert_eq!(
            text.as_deref(),
            Some("xy"),
            "the field had the keyboard: the first letter replaced the name, the second followed it"
        );
    }

    #[gpui::test]
    fn a_menu_closes_after_its_item_acts(cx: &mut gpui::TestAppContext) {
        // A click while a menu was open closes it; the click that opened it does not.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let button = bounds(window, "variables-collection-c1-menu");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let item = bounds(window, "variables-collection-c1-extend");
        window.simulate_click(item.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-collection-c1-extend")
                .is_none(),
            "the menu closed with its item"
        );
    }

    #[gpui::test]
    fn a_collection_renames_in_place(cx: &mut gpui::TestAppContext) {
        // The same field as a variable's name, on the collection row: a double
        // click opens it, and Enter asks the engine for the typed name.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let name = bounds(window, "variables-collection-c1-name");
        double_click(window, name.center());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window
                .debug_bounds("variables-collection-c1-rename-field")
                .is_some(),
            "the field is drawn where the name was"
        );
        window.simulate_keystrokes("n e w enter");
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::RenameCollection {
                collection: "c1".to_owned(),
                name: "new".to_owned()
            }),
            "the typed name is asked for"
        );
    }

    #[gpui::test]
    fn an_easing_value_picks_from_the_menu(cx: &mut gpui::TestAppContext) {
        // An easing value was read-only; its cell now opens the reference's
        // presets and asks for the one picked.
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![variable(
                "v1",
                "motion/out",
                "c1",
                VariableType::Easing,
                &[(
                    "c1/mode1",
                    VariableValue::Easing(figcraft_doc::proto::Easing::EaseOut),
                )],
            )],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let cell = bounds(window, "variables-value-v1-c1/mode1");
        window.simulate_click(cell.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let option = bounds(window, "variables-easing-v1-c1/mode1-1");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::SetValue {
                variable: "v1".to_owned(),
                mode: Some("c1/mode1".to_owned()),
                value: VariableValue::Easing(figcraft_doc::proto::Easing::ALL[1]),
            }),
            "the picked preset is asked for"
        );
    }

    #[gpui::test]
    fn a_colour_alpha_picks_from_its_rail(cx: &mut gpui::TestAppContext) {
        // The alpha was text only: its rail's fifth segment is 50%, and the
        // colour keeps its rgb while the alpha changes.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let alpha = bounds(window, "variables-value-v1-c1/mode1-alpha");
        window.simulate_click(alpha.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let half = bounds(window, "variables-alpha-v1-c1/mode1-5");
        window.simulate_click(half.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        let Some(VariablesAction::SetValue {
            variable,
            mode,
            value: VariableValue::Color(color),
        }) = asked.last()
        else {
            panic!("a colour was asked for: {asked:?}");
        };
        assert_eq!(variable, "v1");
        assert_eq!(mode.as_deref(), Some("c1/mode1"));
        assert!(
            (color.a - 0.5).abs() < f32::EPSILON,
            "the fifth segment is half: {}",
            color.a
        );
    }

    #[gpui::test]
    fn a_calculation_detaches_to_its_colour(cx: &mut gpui::TestAppContext) {
        // A calculation is read-only to the cell, but its detach keeps the
        // colour it resolves to now - as an alias's detach does.
        let (mut doc, id) = document_with();
        doc.variables = Variables {
            collections: vec![collection("c1", "Theme", &["Light"])],
            variables: vec![
                variable(
                    "v1",
                    "color/brand",
                    "c1",
                    VariableType::Color,
                    &[(
                        "c1/mode1",
                        VariableValue::Color(Color::from_rgb8_const(0x22, 0x66, 0xcc)),
                    )],
                ),
                variable(
                    "v2",
                    "color/tint",
                    "c1",
                    VariableType::Color,
                    &[(
                        "c1/mode1",
                        VariableValue::ColorAlpha {
                            variable: "v1".to_owned(),
                            opacity: 0.5,
                        },
                    )],
                ),
            ],
        };
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let detach = bounds(window, "variables-value-v2-c1/mode1-detach");
        window.simulate_click(detach.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        let Some(VariablesAction::SetValue {
            variable,
            mode,
            value: VariableValue::Color(color),
        }) = asked.last()
        else {
            panic!("a colour was asked for: {asked:?}");
        };
        assert_eq!(variable, "v2");
        assert_eq!(mode.as_deref(), Some("c1/mode1"));
        assert!(
            (color.a - 0.5).abs() < 1e-6,
            "the resolved colour keeps the calculation's alpha: {}",
            color.a
        );
    }

    #[test]
    fn a_drop_asks_for_the_move() {
        let order: Vec<String> = ["a", "b", "c"].iter().map(|id| (*id).to_owned()).collect();
        let action = |moved| VariablesModel::moved_action(&order, moved);
        assert_eq!(
            action(ListMove { from: 0, to: 2 }),
            Some(VariablesAction::MoveVariable {
                variable: "a".to_owned(),
                before: None,
            }),
            "moved to the end"
        );
        assert_eq!(
            action(ListMove { from: 2, to: 0 }),
            Some(VariablesAction::MoveVariable {
                variable: "c".to_owned(),
                before: Some("a".to_owned()),
            })
        );
        assert_eq!(
            action(ListMove { from: 1, to: 2 }),
            Some(VariablesAction::MoveVariable {
                variable: "b".to_owned(),
                before: None,
            })
        );
    }

    #[gpui::test]
    fn a_row_drag_asks_for_the_move(cx: &mut gpui::TestAppContext) {
        let (mut doc, id) = document_with_variables();
        doc.variables.variables.push(variable(
            "v2",
            "color/second",
            "c1",
            VariableType::Color,
            &[],
        ));
        doc.variables.variables.push(variable(
            "v3",
            "color/third",
            "c1",
            VariableType::Color,
            &[],
        ));
        let model = VariablesModel::read(&doc, &[id]);
        let first = model.variables_in("c1")[0].id.clone();
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let selector: &'static str = Box::leak(format!("variables-row-{first}").into_boxed_str());
        let row = bounds(window, selector);
        let at = row.center();
        window.simulate_mouse_down(at, gpui::MouseButton::Left, gpui::Modifiers::none());
        // The middle of the last row is a slot the first row can drop on.
        let target = window.update(|_, cx| {
            root.read_with(cx, |host, _| {
                let state = host.state.borrow();
                let last = state.drag_rows.last().expect("rows").1;
                gpui::point(last.center().x, last.center().y)
            })
        });
        window.simulate_mouse_move(target, gpui::MouseButton::Left, gpui::Modifiers::none());
        window.simulate_mouse_up(target, gpui::MouseButton::Left, gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(asked.last(), Some(VariablesAction::MoveVariable { .. })),
            "{asked:?}"
        );
    }

    #[gpui::test]
    fn a_bulk_detail_row_asks_for_its_batch(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let ids: Vec<String> = model
            .variables_in("c1")
            .iter()
            .map(|variable| variable.id.clone())
            .collect();
        let (root, window) = open_section(cx, model);
        window.update(|_, cx| {
            root.update(cx, |host, cx| {
                host.state.borrow_mut().bulk_edit = Some(ids.clone());
                cx.notify();
            });
        });
        draw(&root, window);
        let row = bounds(window, "variables-bulk-hidden");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert!(
            matches!(asked.last(), Some(VariablesAction::Batch { .. })),
            "{asked:?}"
        );
    }

    #[gpui::test]
    fn the_picker_opens_for_an_unbound_field(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let field = model
            .fields
            .first()
            .expect("the selection has a field")
            .field
            .clone();
        let (root, window) = open_section(cx, model);
        draw(&root, window);
        let bind = bounds(window, "variables-bind-variable");
        window.simulate_click(bind.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        let selector: &'static str =
            Box::leak(format!("variables-bind-field-{field}").into_boxed_str());
        let row = bounds(window, selector);
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        draw(&root, window);
        assert!(
            window.debug_bounds("variables-picker-search").is_some(),
            "the picker opens under the button for a field that has no row yet"
        );
    }

    #[gpui::test]
    fn the_section_shows_the_variable_a_node_is_bound_to(cx: &mut gpui::TestAppContext) {
        // The node's own half: what the layer binds.
        let (mut doc, id) = document_with_variables();
        doc.get_mut(id)
            .expect("the layer")
            .bound
            .insert("fills/0/color".to_owned(), "v1".to_owned());
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let binding = bounds(window, "variables-binding-fills/0/color");
        assert!(
            binding.size.height > px(0.0),
            "the binding is on screen: {binding:?}"
        );
        let selector: &'static str = Box::leak(
            "variables-binding-fills/0/color-value"
                .to_owned()
                .into_boxed_str(),
        );
        assert!(
            window.debug_bounds(selector).is_some(),
            "the binding says which variable it holds"
        );
        let unbind = bounds(window, "variables-binding-fills/0/color-unbind");
        window.simulate_click(unbind.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked =
            window.update(|_, cx| root.read_with(cx, |host, _| host.asked.borrow().clone()));
        assert_eq!(
            asked.last(),
            Some(&VariablesAction::Bind {
                ids: vec![id],
                field: "fills/0/color".to_owned(),
                variable: None,
            }),
            "the × unbinds rather than binding the same variable again"
        );
    }

    #[gpui::test]
    fn no_action_is_run_under_a_state_borrow(cx: &mut gpui::TestAppContext) {
        // The host re-enters the state inside the call: a click path that holds a
        // borrow across it panics instead of passing.
        let (doc, id) = document_with_variables();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        window.update(|_, cx| {
            root.update(cx, |host, _| host.reenter = true);
        });
        draw(&root, window);
        let button = bounds(window, "variables-create-collection");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
    }

    #[gpui::test]
    fn creating_a_collection_asks_the_engine_to_make_one(cx: &mut gpui::TestAppContext) {
        let (doc, id) = document_with();
        let model = VariablesModel::read(&doc, &[id]);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let button = bounds(window, "variables-create-collection");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "the section asked for one change");
        assert_eq!(
            asked[0],
            VariablesAction::CreateCollection {
                name: "Collection".to_owned()
            }
        );
        // And the command it would run is the engine's own.
        let (command, params) = asked[0].command();
        assert_eq!(command, "variable.createCollection");
        assert_eq!(params["name"], json!("Collection"));
    }
}
