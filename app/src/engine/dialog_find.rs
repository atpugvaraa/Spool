//! The Find dialog: search across the document, with its results list.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`FindModel`] is the query as it is typed, the results the
//!    engine returned, the results picked for Replace, and the one stepped to.
//!    [`search`], [`step_to`], [`replace_picked`] and [`replace_all`] turn that
//!    model into requests on the engine's own `edit.findReplace`,
//!    `page.select`, `select.set` and `view.zoomSelection` commands.
//! 2. **The dialog.** [`find_dialog`] draws the model: the Find and Replace
//!    fields, the All pages and Layer names boxes, the layer-type menu, the
//!    Find and Replace all buttons, the result rows, and the Previous match,
//!    Next match and Replace footer.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/dialogs/find.rs` is the specification, and
//! `crates/ui-egui/src/find_results_tests.rs` names the behaviour it must keep:
//! stepping selects each match in turn and frames it, Replace changes only the
//! picked text results in one undo step, another file or another query drops
//! the results and picks found for the old one, and All pages searches every
//! page and goes to a result's page when stepping to it.
//!
//! # The engine, not a second matcher
//!
//! The matching is the engine's: `edit.findReplace` walks the pages, matches
//! case-insensitively, filters by layer type, builds the excerpt with the match
//! at `at`, and returns one result per layer as
//! `{id, name, page, pageName, field, text, at}`. This dialog never re-derives
//! a match; it sends the query and shows what came back.
//!
//! # Where this differs from figcraft, and why
//!
//! - **The excerpt is elided at the end, not around the match.** figcraft
//!   re-elides the text around the match when it does not fit. GPUI has no
//!   measuring elide helper here, so the row truncates at the end. The engine's
//!   excerpt keeps only 16 characters before the match, so the match stays near
//!   the front and stays visible in practice.
//! - **The result rows are clicked, not tabbed to.** GPUI's custom rows have no
//!   tab stop here, so the keyboard path of figcraft's list (Tab to a row,
//!   Enter to step, Space on its box to pick) is not ported. The two query
//!   fields and Enter keep their keyboard behaviour.

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{json, Value};

// ═══════════════════════════════════════════════════════════════════════════
// The words and the types
// ═══════════════════════════════════════════════════════════════════════════

/// Find and replace's layer types: the `edit.findReplace` `type` and its label.
///
/// The engine's own list (`FIND_TYPES` in `cmd/edit/props.rs`), in the order
/// figcraft's menu shows it, with the empty id for "All types".
pub const FIND_TYPES: [(&str, &str); 10] = [
    ("", "All types"),
    ("text", "Text"),
    ("frame", "Frame"),
    ("group", "Group"),
    ("section", "Section"),
    ("component", "Component"),
    ("instance", "Instance"),
    ("image", "Image"),
    ("shape", "Shape"),
    ("vector", "Vector"),
];

/// The label of a layer type, or "All types" for one the menu does not hold.
pub fn find_type_label(kind: &str) -> &'static str {
    FIND_TYPES
        .iter()
        .find(|(id, _)| *id == kind)
        .map_or("All types", |(_, label)| label)
}

/// How many matches, in words.
///
/// figcraft's `trn("{n} matches", n)`: the count is the only thing that
/// changes, and one match is a match.
pub fn matches_label(n: usize) -> String {
    if n == 1 {
        "1 match".to_owned()
    } else {
        format!("{n} matches")
    }
}

/// Whether a search also selects its matches.
///
/// An enum rather than a `bool`: a call site that reads `true` says nothing
/// about what is true, and the engine's own `select` parameter has exactly two
/// meanings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectMatches {
    /// Select every match, the way pressing Find does.
    Yes,
    /// Leave the selection alone, the way refreshing the list does.
    No,
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One match of the last search, as `edit.findReplace` lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct FindResult {
    /// The layer.
    pub id: NodeId,
    /// The page the layer is on.
    pub page: Option<NodeId>,
    /// The layer's name.
    pub name: String,
    /// The page's name.
    pub page_name: String,
    /// `text` (the layer's text matched) or `name` (only its name did).
    pub field: String,
    /// The matched text with a little context.
    pub text: String,
    /// Where the match starts in `text` (a char index).
    pub at: usize,
}

impl FindResult {
    /// Read one result out of the engine's JSON.
    ///
    /// The engine's own shape: `{id, name, page, pageName, field, text, at}`,
    /// with `page` and `at` optional so an older answer still reads.
    pub fn from_value(value: &Value) -> Option<Self> {
        Some(Self {
            id: NodeId(value.get("id")?.as_u64()?),
            page: value.get("page").and_then(Value::as_u64).map(NodeId),
            name: value.get("name")?.as_str()?.to_owned(),
            page_name: value.get("pageName")?.as_str()?.to_owned(),
            field: value.get("field")?.as_str()?.to_owned(),
            text: value.get("text")?.as_str()?.to_owned(),
            at: usize::try_from(value.get("at").and_then(Value::as_u64).unwrap_or(0))
                .unwrap_or(0),
        })
    }

    /// Whether the layer's text matched, so Replace has something to change.
    pub fn is_text_match(&self) -> bool {
        self.field == "text"
    }

    /// What a screen reader and the tooltip say for the row: the matched text,
    /// the layer, the page.
    pub fn describe(&self) -> String {
        format!("{} · {} · {}", self.text, self.name, self.page_name)
    }
}

/// The Find dialog's fields and its results list.
///
/// figcraft's `FindUi`, with the same fields and the same meaning: `searched`
/// is the query `results` are for, and `scope` is the file and page they were
/// found in, because layer ids are only unique within a file.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FindModel {
    /// The query as typed.
    pub find: String,
    /// The query `results` are for: editing Find drops them, so Replace never
    /// acts on picks made for another query.
    pub searched: String,
    /// The file (its uid) and page `results` are from.
    pub scope: Option<(u64, NodeId)>,
    /// The replacement text.
    pub replace: String,
    /// The matches of the last search.
    pub results: Vec<FindResult>,
    /// The results Replace changes.
    pub picked: Vec<NodeId>,
    /// The result stepped to last.
    pub current: Option<usize>,
    /// Search every page of the file, not only the one in front.
    pub all_pages: bool,
    /// Match text only: layer names neither match nor get renamed.
    pub text_only: bool,
    /// The layer type searched (an `edit.findReplace` `type`); empty for all.
    pub kind: &'static str,
}

impl FindModel {
    /// The `edit.findReplace` search this dialog runs.
    ///
    /// The engine's own parameter names: the query, whether names match, the
    /// pages, and the layer type. Find and Replace all both run it, so Replace
    /// all changes what Find lists.
    pub fn query(&self) -> Value {
        json!({
            "find": self.find,
            "layerNames": !self.text_only,
            "scope": if self.all_pages { "all" } else { "page" },
            "type": self.kind,
        })
    }

    /// Drop the results, the picks and the current result.
    pub fn forget(&mut self) {
        self.results.clear();
        self.picked.clear();
        self.current = None;
    }

    /// The picked results whose text matched: the ones Replace changes.
    ///
    /// Text only, like Replace all: a name match has nothing to replace, and a
    /// pick made for another query is not a pick for this one.
    pub fn picked_text(&self) -> Vec<NodeId> {
        if self.find != self.searched {
            return Vec::new();
        }
        self.results
            .iter()
            .filter(|r| r.is_text_match() && self.picked.contains(&r.id))
            .map(|r| r.id)
            .collect()
    }

    /// Drop the results, picks and current result when Find no longer says what
    /// they were found for, or the file or page in front is not the one they
    /// were found in (any page of that file, for a search of every page).
    pub fn forget_stale(&mut self, scope: Option<(u64, NodeId)>) {
        let moved = match (scope, self.scope) {
            (Some((file, _)), Some((was, _))) if self.all_pages => file != was,
            (now, was) => now != was,
        };
        if self.find != self.searched || moved {
            self.forget();
        }
    }
}

/// The file and page in front: where a search looks and where its result ids
/// mean something.
pub fn scope_of(session: &Session) -> Option<(u64, NodeId)> {
    session.ds().ok().map(|ds| (ds.uid, ds.page))
}

/// Pick `id`, or unpick it when picked.
pub fn toggle(picked: &mut Vec<NodeId>, id: NodeId) {
    if let Some(at) = picked.iter().position(|i| *i == id) {
        picked.remove(at);
    } else {
        picked.push(id);
    }
}

/// The result a step goes to, wrapping at both ends.
///
/// figcraft's rule: from nothing, Next is the first and Previous the last;
/// otherwise the current index moves and wraps. `n` must not be zero.
pub fn next_result(current: Option<usize>, step: isize, n: usize) -> usize {
    debug_assert!(n > 0, "a step needs a result to go to");
    let n = n.max(1);
    current.map_or_else(
        || if step > 0 { 0 } else { n - 1 },
        |c| (c as isize + step).rem_euclid(n as isize) as usize,
    )
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// Search again, keeping the picks that are still results.
///
/// The engine's own command and answer: `edit.findReplace` returns `results`
/// in its own shape, and the model keeps them with the query and the scope
/// they were found for.
pub fn search(session: &mut Session, model: &mut FindModel, select: SelectMatches) {
    let mut params = model.query();
    params["select"] = json!(select == SelectMatches::Yes);
    let Ok(value) = session.execute("edit.findReplace", &params) else {
        return;
    };
    model.results = value["results"]
        .as_array()
        .map(|rows| rows.iter().filter_map(FindResult::from_value).collect())
        .unwrap_or_default();
    model.searched = model.find.clone();
    model.scope = scope_of(session);
    model
        .picked
        .retain(|id| model.results.iter().any(|r| r.id == *id));
    model.current = None;
}

/// Replace in the picked results only, in one undo step, then refresh the list.
pub fn replace_picked(session: &mut Session, model: &mut FindModel) {
    model.forget_stale(scope_of(session));
    let picked = model.picked_text();
    if picked.is_empty() {
        return;
    }
    // Picked results are text matches: their text changes, their names stay.
    let mut params = model.query();
    params["layerNames"] = json!(false);
    params["replace"] = json!(model.replace);
    params["picked"] = json!(picked);
    let _ = session.execute("edit.findReplace", &params);
    search(session, model, SelectMatches::No);
}

/// Replace every match Find lists, in one undo step, then refresh the list.
///
/// Returns how many matches the engine changed, for the dialog's message.
pub fn replace_all(session: &mut Session, model: &mut FindModel) -> usize {
    let mut params = model.query();
    params["replace"] = json!(model.replace);
    let replaced = session
        .execute("edit.findReplace", &params)
        .ok()
        .and_then(|value| value["matches"].as_array().map(Vec::len))
        .unwrap_or(0);
    search(session, model, SelectMatches::No);
    replaced
}

/// Select result `k` and frame it, going to its page first.
pub fn step_to(session: &mut Session, model: &mut FindModel, k: usize) {
    model.forget_stale(scope_of(session));
    let Some(result) = model.results.get(k).cloned() else {
        return;
    };
    let page = result.page.filter(|page| {
        scope_of(session).is_some_and(|(_, shown)| shown != *page)
    });
    if let Some(page) = page {
        let _ = session.execute("page.select", &json!({ "id": page }));
    }
    let _ = session.execute("select.set", &json!({ "ids": [result.id] }));
    let _ = session.execute("view.zoomSelection", &json!({}));
    model.current = Some(k);
}
