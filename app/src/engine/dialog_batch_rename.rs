//! The Batch rename dialog: rename several layers from a match and a pattern.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`BatchRenameModel`] is the layers being renamed, the match,
//!    whether it is a regular expression, the replacement, and where numbers
//!    start. [`BatchRenameModel::preview`] asks the engine's own rename rules for
//!    each new name, and [`BatchRenameModel::params`] is the `object.batchRename`
//!    call the fields describe.
//! 2. **The dialog.** [`batch_rename_dialog`] draws the model: the Match field,
//!    the Regular expression box, the Rename to field with the current-name and
//!    number codes, where numbers start, the preview of the first new names, and
//!    Cancel and Rename.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/dialogs/batch_rename.rs` is the specification.
//! The new names are never computed here: `figcraft_engine::rename::BatchRename`
//! owns the codes (`$&`, `` $` ``, `$'`, `$1`, `$n`, `$N`, `$nn`, `$$`), the
//! whole-name pattern and the limits, and the dialog shows what it returns.
//!
//! # Where this differs from figcraft, and why
//!
//! - **Start is a stepper, not a drag value.** GPUI has no `DragValue`, so the
//!   number is stepped with the arrow keys or the − and + buttons, and Backspace
//!   drops its last digit.
//! - **The dialog is a card over the canvas, not its own window.** It follows
//!   `dialog_find.rs`, the other dialog ported this way.
//! - **The error line uses the accent colour.** The theme has no danger token.
//! - **Rename runs through the host.** The surface that mounts the dialog owns
//!   the engine session and runs `object.batchRename` through
//!   [`BatchRenameHost::run_batch_rename`], the way every panel acts through a
//!   registered command.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::cmd::edit::z_sorted;
use figcraft_engine::rename::BatchRename;
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, FocusHandle, KeyDownEvent, Stateful, Window};
use serde_json::{json, Value};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The words and the limits
// ═══════════════════════════════════════════════════════════════════════════

/// How many layers the dialog previews, as figcraft's `PREVIEW_ROWS`.
pub const PREVIEW_ROWS: usize = 5;

/// The largest number a `$n`/`$N` code may start at (figcraft's drag range).
pub const MAX_START: u32 = 1_000_000;

/// How many layers are renamed, in words.
pub fn layers_label(n: usize) -> String {
    if n == 1 {
        "1 layer".to_owned()
    } else {
        format!("{n} layers")
    }
}

/// How many names the preview leaves out, in words.
pub fn more_label(n: usize) -> String {
    if n == 1 {
        "and 1 more".to_owned()
    } else {
        format!("and {n} more")
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The Rename layers dialog's fields.
///
/// figcraft's `BatchRenameUi`: the layers in stacking order (bottom first), the
/// match (empty renames the whole name), whether it is a regular expression, the
/// replacement, and where up numbers start and down numbers stop.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchRenameModel {
    /// The layers to rename, in stacking order (bottom first), as numbered.
    pub ids: Vec<NodeId>,
    /// The match: empty renames the whole name.
    pub find: String,
    /// Whether the match is a regular expression.
    pub regex: bool,
    /// The replacement, or the whole-name pattern when `find` is empty.
    pub to: String,
    /// Where up numbers start and down numbers stop.
    pub start: u32,
}

impl Default for BatchRenameModel {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            find: String::new(),
            regex: false,
            to: String::new(),
            start: 1,
        }
    }
}

impl BatchRenameModel {
    /// The model a dialog opens with for `ids`: the layers in document order,
    /// so the numbers count from the bottom, as figcraft's `open_batch_rename`.
    pub fn open(doc: &Document, ids: &[NodeId]) -> Self {
        Self {
            ids: z_sorted(doc, ids),
            ..Self::default()
        }
    }

    /// The rename the fields describe: a match replaced, or (no match) the
    /// whole name from `to`.
    ///
    /// The engine's own rules and errors; the dialog only shows them.
    pub fn rename(&self) -> Result<BatchRename, String> {
        let find = (!self.find.is_empty()).then_some(self.find.as_str());
        BatchRename::new(
            find,
            self.regex,
            &self.to,
            find.is_none().then_some(self.to.as_str()),
            Some(f64::from(self.start)),
        )
    }

    /// Whether Rename can run: the fields are a valid rename and change
    /// something (figcraft's `ready`).
    pub fn ready(&self) -> bool {
        self.rename().is_ok() && !(self.find.is_empty() && self.to.is_empty())
    }

    /// The `object.batchRename` parameters the fields describe.
    ///
    /// The engine's own names: a match and its replacement, or a whole-name
    /// pattern, with the numbers' start.
    pub fn params(&self) -> Value {
        let mut params = json!({
            "ids": self.ids,
            "regex": self.regex,
            "start": self.start,
        });
        if self.find.is_empty() {
            params["name"] = json!(self.to);
        } else {
            params["find"] = json!(self.find);
            params["replace"] = json!(self.to);
        }
        params
    }

    /// The first new names, bottom first, as `(old, new)`.
    ///
    /// The engine's `BatchRename::apply` for each layer, numbered by its place
    /// in the whole list: the preview is the command's first rows, not a second
    /// implementation of the codes.
    pub fn preview(&self, doc: &Document) -> Vec<(String, String)> {
        if !self.ready() {
            return Vec::new();
        }
        let Ok(rename) = self.rename() else {
            return Vec::new();
        };
        let n = self.ids.len();
        self.ids
            .iter()
            .enumerate()
            .take(PREVIEW_ROWS)
            .filter_map(|(k, id)| {
                doc.node(*id)
                    .map(|node| (node.name.clone(), rename.apply(&node.name, k, n)))
            })
            .collect()
    }
}
