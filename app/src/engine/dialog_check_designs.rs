//! The Check designs dialog: the hard-coded values on the page in front that a
//! variable or style of the file or an enabled library holds, as
//! `variable.suggest` lists them, each with the variables and styles that match
//! it, nearest first. A row's Apply binds its layer to the match picked in its
//! menu (`variable.bind`, `library.bindVariable`, `style.apply` or
//! `library.applyStyle`); Apply to all binds every row as one undo step
//! (`command.batch`).
//!
//! The list follows the file: after an edit, an undo, a page or file switch it is
//! asked for again (once a drag or a text preview is over), so bound layers leave
//! it. It opens from the Design panel with nothing selected.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/dialogs/check_designs.rs` is the
//! specification, and its `check_designs_tests.rs` names the behaviour it must
//! keep: Apply binds a row's layer to the match picked for it, Apply to all binds
//! every row in one undo step, bound layers leave the list, and an empty list
//! says so.
//!
//! # Where this differs from figcraft, and why
//!
//! - **English strings.** Spool has no translation layer, so the words are the
//!   English ones the source passes to `tr`.
//! - **The match menu is a list under the row.** GPUI has no popup menu helper
//!   here, so the matches open inline.
//! - **No keyboard focus or tab stops.** GPUI's custom rows have no tab stop
//!   here, so rows and buttons are clicked. The source's focus-on-open is not
//!   ported.
//! - **The layer's name reveals the layer.** [`CheckDesignsHost::reveal_layer`]
//!   selects and frames it, an affordance the egui window does not have.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, SharedString, Stateful, div, px, rgb};
use serde_json::{Value, json};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One hard-coded value: a row of `variable.suggest`.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The layer holding the value.
    pub node: NodeId,
    /// The layer's name.
    pub name: String,
    /// The property holding it (`fills/0/color`, `cornerRadius`, `textStyle`…).
    pub property: String,
    /// The hard-coded value.
    pub value: Value,
    /// The variables and styles that match, nearest first (never empty).
    pub matches: Vec<Value>,
    /// The match Apply binds: the nearest until the user picks another.
    pub picked: usize,
}

impl Row {
    /// Read one row out of a `variable.suggest` suggestion.
    ///
    /// The engine's shape: `{node, name, property, value, matches}`, with a
    /// suggestion that has no matches left out (the engine never lists one).
    pub fn of(v: &Value) -> Option<Row> {
        Some(Row {
            node: NodeId(v.get("node")?.as_u64()?),
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            property: v.get("property")?.as_str()?.to_owned(),
            value: v.get("value").cloned().unwrap_or(Value::Null),
            matches: v
                .get("matches")?
                .as_array()
                .filter(|m| !m.is_empty())?
                .clone(),
            picked: 0,
        })
    }

    /// The index of the match Apply binds, kept inside the list.
    pub fn picked(&self) -> usize {
        self.picked.min(self.matches.len().saturating_sub(1))
    }

    /// The match Apply binds, or `None` for a row with no matches.
    pub fn picked_match(&self) -> Option<&Value> {
        self.matches.get(self.picked())
    }

    /// The command that binds the picked match, as a `command.batch` step:
    /// `{command, params}`.
    ///
    /// `Value::Null` for a row with no matches: nothing to bind.
    pub fn step(&self) -> Value {
        let Some(m) = self.picked_match() else {
            return Value::Null;
        };
        let library = m.get("library").filter(|l| !l.is_null());
        let ids = json!([self.node]);
        let (command, mut params) = if m["type"] == "style" {
            let mut p = json!({"ids": ids, "style": m["id"]});
            // A paint style goes on the list the colour is in; a text style needs no target.
            match self.property.split('/').next() {
                Some("fills") => p["target"] = json!("fill"),
                Some("strokes") => p["target"] = json!("stroke"),
                _ => {}
            }
            (
                if library.is_some() {
                    "library.applyStyle"
                } else {
                    "style.apply"
                },
                p,
            )
        } else {
            let p = json!({"ids": ids, "field": self.property, "variable": m["id"]});
            (
                if library.is_some() {
                    "library.bindVariable"
                } else {
                    "variable.bind"
                },
                p,
            )
        };
        if let Some(l) = library {
            params["library"] = l.clone();
        }
        json!({"command": command, "params": params})
    }
}

/// Rows of the same file listed again keep the match the user picked, found by
/// its kind, library and id (an id is unique only within one file or library).
pub(crate) fn keep_picks(before: &[Row], rows: &mut [Row]) {
    let key = |m: &Value| [m["type"].clone(), m["library"].clone(), m["id"].clone()];
    for r in rows {
        let picked = before
            .iter()
            .find(|o| o.node == r.node && o.property == r.property)
            .and_then(|o| o.picked_match().map(key));
        if let Some(i) = picked.and_then(|k| r.matches.iter().position(|m| key(m) == k)) {
            r.picked = i;
        }
    }
}

/// What a text style sets that a row can bind a variable to: applying the style
/// drops those bindings.
const TEXT_STYLE_SETS: [&str; 3] = ["fontSize", "lineHeight", "letterSpacing"];

/// Whether `r` is the text style row of a layer that also has a row for a value
/// the style sets: Apply to all binds those variables and leaves the style, so
/// no binding it makes is dropped.
fn left_by_apply_all(rows: &[Row], r: &Row) -> bool {
    r.property == "textStyle"
        && rows
            .iter()
            .any(|o| o.node == r.node && TEXT_STYLE_SETS.contains(&o.property.as_str()))
}

// ═══════════════════════════════════════════════════════════════════════════
// The state
// ═══════════════════════════════════════════════════════════════════════════

/// The dialog's state: the rows, the version they are for, and what the user has
/// open.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// Whether the dialog is shown; Close (or no file) turns it off.
    pub open: bool,
    /// The hard-coded values, in the engine's order.
    pub rows: Vec<Row>,
    /// The file, page and version listed: another one lists again.
    uid: u64,
    page: Option<NodeId>,
    listed: Weak<Document>,
    /// The file changed during a drag or a text preview: the rows wait to be
    /// listed again and nothing applies meanwhile.
    pub stale: bool,
    /// The row whose match menu is open.
    pub menu: Option<usize>,
}

impl Shown {
    /// Open the dialog on the page in front (it lists on its first frame).
    pub fn open() -> Self {
        Self {
            open: true,
            ..Self::default()
        }
    }
}

/// What listing found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listing {
    /// The rows are for the file in front.
    Listed,
    /// A drag or a text preview is changing the file: the rows wait.
    Waiting,
    /// No file is open: the dialog goes.
    NoFile,
}

/// Ask `variable.suggest` again when the file in front, its page or its version
/// changed since the list was made.
pub fn list_when_changed(session: &mut Session, shown: &mut Shown) -> Listing {
    let (uid, page, same_file, same_view, unchanged, busy) = {
        let Ok(ds) = session.ds() else {
            shown.open = false;
            return Listing::NoFile;
        };
        let page = session.page().ok();
        let same_file = shown.uid == ds.uid;
        let same_view = same_file && shown.page == page;
        let unchanged = same_view && shown.listed.as_ptr() == Arc::as_ptr(&ds.doc);
        let busy = ds.interaction.is_some() || ds.text_preview.is_some();
        (ds.uid, page, same_file, same_view, unchanged, busy)
    };
    if unchanged && !busy {
        // A cancelled edit or a preview ended without a change is back at the
        // listed version: its rows hold again.
        shown.stale = false;
        return Listing::Listed;
    }
    // A drag or a text preview changes the file every frame: the list waits for
    // it to end and nothing applies meanwhile; another file or page drops the
    // rows at once, and they are listed again whatever version the edit ends at.
    if busy {
        if !unchanged {
            shown.stale = true;
            if !same_view {
                shown.rows.clear();
                shown.listed = Weak::new();
                shown.menu = None;
            }
        }
        return Listing::Waiting;
    }
    let found = session
        .execute("variable.suggest", &json!({ "scope": "page" }))
        .unwrap_or(Value::Null);
    let mut rows: Vec<Row> = found["suggestions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Row::of)
        .collect();
    // The weak reference keeps the listed version's address from being reused.
    let listed = session
        .ds()
        .map(|d| Arc::downgrade(&d.doc))
        .unwrap_or_default();
    if same_file {
        keep_picks(&shown.rows, &mut rows);
    }
    shown.rows = rows;
    shown.stale = false;
    shown.menu = None;
    (shown.uid, shown.page, shown.listed) = (uid, page, listed);
    Listing::Listed
}

/// Run `steps`: one as it is, several as one undo step. The list is made again
/// next frame. A toast says how many values were bound.
fn apply<T: CheckDesignsHost>(
    host: &mut T,
    session: &mut Session,
    steps: Vec<Value>,
    cx: &mut Context<T>,
) {
    let steps: Vec<Value> = steps
        .into_iter()
        .filter(|s| s["command"].is_string() && s["params"].is_object())
        .collect();
    let n = steps.len();
    match steps.as_slice() {
        [] => return,
        [one] => {
            let command = one["command"].as_str().unwrap_or_default();
            if session.execute(command, &one["params"]).is_ok() {
                host.toast_check_designs(&format!("Values bound to a variable or style: {n}"), cx);
            }
        }
        _ => {
            let batch = json!({ "label": "Apply suggestions", "commands": steps });
            if session.execute("command.batch", &batch).is_ok() {
                host.toast_check_designs(&format!("Values bound to a variable or style: {n}"), cx);
            }
        }
    }
}

