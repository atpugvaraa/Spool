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

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, FocusHandle, SharedString, Stateful};
use serde_json::{json, Value};

use crate::theme;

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
            at: usize::try_from(value.get("at").and_then(Value::as_u64).unwrap_or(0)).unwrap_or(0),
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
    let page = result
        .page
        .filter(|page| scope_of(session).is_some_and(|(_, shown)| shown != *page));
    if let Some(page) = page {
        let _ = session.execute("page.select", &json!({ "id": page }));
    }
    let _ = session.execute("select.set", &json!({ "ids": [result.id] }));
    let _ = session.execute("view.zoomSelection", &json!({}));
    model.current = Some(k);
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the Find dialog must be able to do.
///
/// The dialog draws and searches; the surface owns the engine session and the
/// window around it. It never touches the document itself, so the engine's
/// command surface stays the one operation boundary.
pub trait FindHost: Sized + 'static {
    /// Close the dialog.
    fn close_find(&mut self, cx: &mut Context<Self>);
    /// Show a short message over the canvas.
    fn toast_find(&mut self, message: &str, cx: &mut Context<Self>);
}

/// The dialog's own state: the model, and the presentation around it.
///
/// Presentation only: never in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct FindState {
    /// The fields and the results.
    pub model: FindModel,
    /// Whether the layer-type menu is open.
    pub kind_menu: bool,
    /// The keyboard focus of the Find field, made once.
    find_focus: Option<FocusHandle>,
    /// The keyboard focus of the Replace field, made once.
    replace_focus: Option<FocusHandle>,
}

impl Default for FindState {
    fn default() -> Self {
        Self {
            model: FindModel::default(),
            kind_menu: false,
            find_focus: None,
            replace_focus: None,
        }
    }
}

impl FindState {
    /// The state a dialog starts in, over a model.
    pub fn new(model: FindModel) -> Self {
        Self {
            model,
            ..Self::default()
        }
    }
}

/// The shared state a surface holds for the dialog.
pub type FindHandle = Rc<RefCell<FindState>>;

/// Which query field takes the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FindField {
    /// The Find field.
    Find,
    /// The Replace with field.
    Replace,
}

/// The keyboard focus of one field.
///
/// Made once, when the field is first drawn: a focus handle belongs to the
/// window it was made in, so a new one on every frame would lose the focus the
/// user had.
fn field_focus<T: FindHost>(
    state: &FindHandle,
    field: FindField,
    cx: &mut Context<T>,
) -> Option<FocusHandle> {
    let mut state = state.borrow_mut();
    let slot = match field {
        FindField::Find => &mut state.find_focus,
        FindField::Replace => &mut state.replace_focus,
    };
    if slot.is_none() {
        *slot = Some(cx.focus_handle());
    }
    slot.clone()
}

/// Search from the Find field or button, and say how many matches came back.
fn run_search<T: FindHost>(
    host: &mut T,
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) {
    let n = {
        let mut state = state.borrow_mut();
        if state.model.find.is_empty() {
            return;
        }
        let mut session = session.borrow_mut();
        search(&mut session, &mut state.model, SelectMatches::Yes);
        state.model.results.len()
    };
    host.toast_find(&matches_label(n), cx);
    cx.notify();
}

/// Replace every match Find lists, and say how many changed.
fn run_replace_all<T: FindHost>(
    host: &mut T,
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) {
    let n = {
        let mut state = state.borrow_mut();
        if state.model.find.is_empty() {
            return;
        }
        let mut session = session.borrow_mut();
        replace_all(&mut session, &mut state.model)
    };
    host.toast_find(&matches_label(n), cx);
    cx.notify();
}

/// Step to the next or previous result, wrapping at both ends.
fn run_step(
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    step: isize,
    cx: &mut Context<impl FindHost>,
) {
    let mut state = state.borrow_mut();
    let n = state.model.results.len();
    if n == 0 {
        return;
    }
    let k = next_result(state.model.current, step, n);
    let mut session = session.borrow_mut();
    step_to(&mut session, &mut state.model, k);
    cx.notify();
}

/// Replace the picked results.
fn run_replace(
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<impl FindHost>,
) {
    let mut state = state.borrow_mut();
    let mut session = session.borrow_mut();
    replace_picked(&mut session, &mut state.model);
    cx.notify();
}

/// One small text button: quiet until hovered, dimmed when disabled.
fn button<T: FindHost>(
    id: &'static str,
    label: &str,
    enabled: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let mut out = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .bg(rgb(theme::tokens_now().field))
        .child(label.to_owned());
    if enabled {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)));
    }
    out
}

/// One box and its label.
fn checkbox<T: FindHost>(
    id: String,
    checked: bool,
    label: String,
    on_toggle: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id.clone())
        .flex()
        .items_center()
        .gap_1()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .child(if checked { "☑" } else { "☐" })
        .child(label)
        .on_click(cx.listener(move |host, _, _, cx| on_toggle(host, cx)))
}

/// One query field: its text or its hint, and the keys it takes.
fn text_field<T: FindHost>(
    id: &'static str,
    focus: Option<&FocusHandle>,
    text: &str,
    placeholder: &str,
    on_key: impl Fn(&mut T, &str, Option<&str>, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let empty = text.is_empty();
    let mut field = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .child(if empty {
            placeholder.to_owned()
        } else {
            text.to_owned()
        });
    if let Some(focus) = focus {
        field = field.track_focus(focus);
        field = field.on_key_down(cx.listener(
            move |host, event: &gpui::KeyDownEvent, _window, cx| {
                let key = event.keystroke.key.as_str();
                let typed =
                    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                        None
                    } else {
                        // The character the key produced, when the platform says which
                        // one it was. A key that is a single character and carries none
                        // is that character: the named keys all have longer names.
                        event.keystroke.key_char.clone().or_else(|| {
                            if key.chars().count() == 1 {
                                Some(key.to_owned())
                            } else {
                                None
                            }
                        })
                    };
                on_key(host, key, typed.as_deref(), cx);
            },
        ));
    }
    field
}

/// One result: the layer and its page, then the matched text that steps to it.
fn result_row<T: FindHost>(
    k: usize,
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    current: Option<usize>,
    cx: &mut Context<T>,
) -> AnyElement {
    let (id, name, page_name, text, is_text, picked) = {
        let state = state.borrow();
        let result = &state.model.results[k];
        (
            result.id,
            result.name.clone(),
            result.page_name.clone(),
            result.text.clone(),
            result.is_text_match(),
            state.model.picked.contains(&result.id),
        )
    };
    // First line: the box that picks a text result for Replace (a name match
    // has nothing to replace) with the layer name, and the page in its own
    // space.
    let mut head = div().flex().items_center().gap_1();
    if is_text {
        let toggle_state = Rc::clone(state);
        head = head.child(
            div()
                .id(SharedString::from(format!("find-result-{k}-pick")))
                .debug_selector(move || format!("find-result-{k}-pick"))
                .flex()
                .flex_1()
                .min_w(px(0.0))
                .items_center()
                .gap_1()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_pointer()
                .child(if picked { "☑" } else { "☐" })
                .child(div().truncate().child(name))
                .on_click(cx.listener(move |_host, _, _, cx| {
                    // The box picks; the row under it steps.
                    cx.stop_propagation();
                    toggle(&mut toggle_state.borrow_mut().model.picked, id);
                    cx.notify();
                })),
        );
    } else {
        head = head.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(name),
        );
    }
    head = head.child(
        div()
            .w(px(90.0))
            .flex_none()
            .truncate()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .child(page_name),
    );
    // Second line: the matched text, which steps to the result.
    let row_state = Rc::clone(state);
    let row_session = Rc::clone(session);
    div()
        .id(SharedString::from(format!("find-result-{k}")))
        .debug_selector(move || format!("find-result-{k}"))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .px(px(3.0))
        .py(px(2.0))
        .rounded_sm()
        .when(current == Some(k), |row| {
            row.bg(rgb(theme::tokens_now().selected_row))
        })
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(head)
        .child(
            div()
                .text_xs()
                .text_color(rgb(if current == Some(k) {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_secondary
                }))
                .truncate()
                .child(text),
        )
        .on_click(cx.listener(move |_host, _, _, cx| {
            let mut state = row_state.borrow_mut();
            let mut session = row_session.borrow_mut();
            step_to(&mut session, &mut state.model, k);
            cx.notify();
        }))
        .into_any_element()
}

/// Find and replace: Find lists the matches (layer, page, matched text);
/// Previous and Next step through them, selecting and framing each; Replace
/// changes the picked results, Replace all every match Find lists. All pages,
/// Layer names and the layer type say what is searched.
pub fn find_dialog<T: FindHost>(
    state: &FindHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // The results belong to the query and the file that found them.
    {
        let scope = session.borrow().ds().ok().map(|ds| (ds.uid, ds.page));
        state.borrow_mut().model.forget_stale(scope);
    }
    let find_focus = field_focus(state, FindField::Find, cx);
    let replace_focus = field_focus(state, FindField::Replace, cx);
    let (find, replace, all_pages, text_only, kind, kind_menu, n, current, can_replace) = {
        let state = state.borrow();
        let model = &state.model;
        (
            model.find.clone(),
            model.replace.clone(),
            model.all_pages,
            model.text_only,
            model.kind,
            state.kind_menu,
            model.results.len(),
            model.current,
            !model.picked_text().is_empty(),
        )
    };

    let find_key = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| match key {
            "enter" => run_search(host, &state, &session, cx),
            "backspace" => {
                state.borrow_mut().model.find.pop();
                cx.notify();
            }
            "escape" => {
                state.borrow_mut().model.find.clear();
                cx.notify();
            }
            _ => {
                if let Some(typed) = typed.filter(|t| t.chars().count() == 1) {
                    state.borrow_mut().model.find.push_str(typed);
                    cx.notify();
                }
            }
        }
    };
    let replace_key = {
        let state = Rc::clone(state);
        move |_host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| match key {
            "backspace" => {
                state.borrow_mut().model.replace.pop();
                cx.notify();
            }
            "escape" => {
                state.borrow_mut().model.replace.clear();
                cx.notify();
            }
            _ => {
                if let Some(typed) = typed.filter(|t| t.chars().count() == 1) {
                    state.borrow_mut().model.replace.push_str(typed);
                    cx.notify();
                }
            }
        }
    };
    let all_pages_toggle = {
        let state = Rc::clone(state);
        move |_: &mut T, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            let all_pages = state.model.all_pages;
            state.model.all_pages = !all_pages;
            // Another page scope is another search: its results go.
            state.model.forget();
            cx.notify();
        }
    };
    let layer_names_toggle = {
        let state = Rc::clone(state);
        move |_: &mut T, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            let text_only = state.model.text_only;
            state.model.text_only = !text_only;
            state.model.forget();
            cx.notify();
        }
    };
    let kind_toggle = {
        let state = Rc::clone(state);
        move |_: &mut T, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            state.kind_menu = !state.kind_menu;
            cx.notify();
        }
    };
    let find_click = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| run_search(host, &state, &session, cx)
    };
    let replace_all_click = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| run_replace_all(host, &state, &session, cx)
    };

    let mut card = div()
        .id("find-dialog")
        .debug_selector(|| "find-dialog".to_owned())
        .absolute()
        .left(px(260.0))
        .top(px(120.0))
        .w(px(280.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Find and replace"),
            )
            .child(
                div()
                    .id("find-close")
                    .debug_selector(|| "find-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                    .child("×")
                    .on_click(cx.listener(|host, _, _, cx| host.close_find(cx))),
            ),
    );
    card = card.child(text_field(
        "find-query",
        find_focus.as_ref(),
        &find,
        "Find",
        find_key,
        cx,
    ));
    card = card.child(text_field(
        "find-replace-field",
        replace_focus.as_ref(),
        &replace,
        "Replace with",
        replace_key,
        cx,
    ));
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(checkbox(
                "find-all-pages".to_owned(),
                all_pages,
                "All pages".to_owned(),
                all_pages_toggle,
                cx,
            ))
            .child(checkbox(
                "find-layer-names".to_owned(),
                !text_only,
                "Layer names".to_owned(),
                layer_names_toggle,
                cx,
            )),
    );
    // The layer type, in a menu of the engine's own types.
    let mut kind_row = div().flex().flex_col().gap_1().child(
        div()
            .id("find-kind")
            .debug_selector(|| "find-kind".to_owned())
            .flex()
            .items_center()
            .justify_between()
            .h(px(22.0))
            .px(px(8.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().field))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child(find_type_label(kind))
            .child(if kind_menu { "▾" } else { "▸" })
            .on_click(cx.listener(move |host, _, _, cx| kind_toggle(host, cx))),
    );
    if kind_menu {
        let mut menu = div()
            .id("find-kind-menu")
            .debug_selector(|| "find-kind-menu".to_owned())
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(4.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for (id, label) in FIND_TYPES {
            let selected = kind == id;
            let item_state = Rc::clone(state);
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("find-kind-{id}")))
                    .debug_selector(move || format!("find-kind-{id}"))
                    .px(px(6.0))
                    .py(px(3.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(if selected {
                        theme::tokens_now().text
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child(if selected {
                        format!("✓ {label}")
                    } else {
                        label.to_owned()
                    })
                    .on_click(cx.listener(move |_host, _, _, cx| {
                        let mut state = item_state.borrow_mut();
                        if state.model.kind != id {
                            state.model.kind = id;
                            // Another layer type is another search: its results go.
                            state.model.forget();
                        }
                        state.kind_menu = false;
                        cx.notify();
                    })),
            );
        }
        kind_row = kind_row.child(menu);
    }
    card = card.child(kind_row);
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(button("find-button", "Find", true, find_click, cx))
            .child(button(
                "find-replace-all",
                "Replace all",
                true,
                replace_all_click,
                cx,
            )),
    );
    // figcraft's empty state: no matches, no list and no footer, only the
    // fields and the two ways to search again.
    if n > 0 {
        card = card.child(
            div()
                .mt(px(6.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(matches_label(n)),
        );
        let mut list = div()
            .id("find-results")
            .debug_selector(|| "find-results".to_owned())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(220.0))
            .overflow_y_scroll();
        for k in 0..n {
            list = list.child(result_row(k, state, session, current, cx));
        }
        card = card.child(list);
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(button(
                    "find-previous",
                    "Previous match",
                    true,
                    {
                        let state = Rc::clone(state);
                        let session = Rc::clone(session);
                        move |_host: &mut T, cx: &mut Context<T>| run_step(&state, &session, -1, cx)
                    },
                    cx,
                ))
                .child(button(
                    "find-next",
                    "Next match",
                    true,
                    {
                        let state = Rc::clone(state);
                        let session = Rc::clone(session);
                        move |_host: &mut T, cx: &mut Context<T>| run_step(&state, &session, 1, cx)
                    },
                    cx,
                ))
                .child(button(
                    "find-replace",
                    "Replace",
                    can_replace,
                    {
                        let state = Rc::clone(state);
                        let session = Rc::clone(session);
                        move |_host: &mut T, cx: &mut Context<T>| run_replace(&state, &session, cx)
                    },
                    cx,
                )),
        );
    }
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{point, size, Entity, Render, VisualTestContext};

    // ── The engine's own fixtures ────────────────────────────────────────────

    /// Five text layers that match "cat".
    fn five() -> (Session, Vec<NodeId>) {
        let mut session = Session::new();
        let ids = (0..5)
            .map(|k| {
                NodeId(
                    session
                        .execute(
                            "text.create",
                            &json!({ "text": format!("cat {k}"), "x": 0, "y": k * 40 }),
                        )
                        .expect("a text layer")["id"]
                        .as_u64()
                        .expect("an id"),
                )
            })
            .collect();
        (session, ids)
    }

    /// One text layer's characters.
    fn chars(session: &Session, id: NodeId) -> String {
        session
            .doc()
            .expect("the document")
            .node(id)
            .expect("the layer")
            .kind
            .text()
            .expect("a text layer")
            .characters
            .clone()
    }

    /// A node id from a command's answer.
    fn id_of(value: &Value) -> NodeId {
        NodeId(value["id"].as_u64().expect("an id"))
    }

    // ── The model ────────────────────────────────────────────────────────────

    #[test]
    fn the_query_is_the_engines_own_params() {
        let model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        let query = model.query();
        assert_eq!(query["find"], json!("cat"));
        assert_eq!(query["layerNames"], json!(true), "names match by default");
        assert_eq!(query["scope"], json!("page"));
        assert_eq!(query["type"], json!(""));

        let model = FindModel {
            find: "cat".to_owned(),
            all_pages: true,
            text_only: true,
            kind: "frame",
            ..FindModel::default()
        };
        let query = model.query();
        assert_eq!(
            query["layerNames"],
            json!(false),
            "text only keeps names out"
        );
        assert_eq!(query["scope"], json!("all"));
        assert_eq!(query["type"], json!("frame"));
    }

    #[test]
    fn next_and_previous_wrap_through_the_matches() {
        assert_eq!(next_result(None, 1, 5), 0, "Next from nothing is the first");
        assert_eq!(
            next_result(None, -1, 5),
            4,
            "Previous from nothing is the last"
        );
        assert_eq!(next_result(Some(4), 1, 5), 0, "Next wraps to the first");
        assert_eq!(next_result(Some(0), -1, 5), 4, "Previous wraps to the last");
        assert_eq!(next_result(Some(2), -1, 5), 1);
    }

    #[test]
    fn only_text_matches_of_the_searched_query_are_replaced() {
        let mut session = Session::new();
        let text = id_of(
            &session
                .execute("text.create", &json!({ "text": "cat", "x": 0, "y": 0 }))
                .expect("a text layer"),
        );
        let _frame = id_of(
            &session
                .execute(
                    "frame.create",
                    &json!({ "x": 0, "y": 80, "width": 50, "height": 50, "name": "cat" }),
                )
                .expect("a frame"),
        );
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        assert_eq!(model.results.len(), 2, "the text and the frame's name");
        model.picked = model.results.iter().map(|r| r.id).collect();
        assert_eq!(
            model.picked_text(),
            vec![text],
            "a name match has nothing to replace"
        );

        model.find = "ca".to_owned();
        assert!(
            model.picked_text().is_empty(),
            "picks made for another query are not picks for this one"
        );
    }

    // ── The commands ────────────────────────────────────────────────────────

    #[test]
    fn stepping_selects_each_match_and_replace_changes_only_the_picked_ones() {
        let (mut session, ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        assert_eq!(
            model.results.iter().map(|r| r.id).collect::<Vec<_>>(),
            ids,
            "the engine lists the matches in its own order"
        );
        for (k, id) in ids.iter().enumerate() {
            step_to(&mut session, &mut model, k);
            assert_eq!(
                session.selection(),
                vec![*id],
                "step {k} selects its match alone"
            );
            assert_eq!(model.current, Some(k));
        }

        let picked = vec![ids[1], ids[3]];
        model.picked = picked.clone();
        model.replace = "dog".to_owned();
        replace_picked(&mut session, &mut model);
        for id in &ids {
            assert_eq!(
                chars(&session, *id).starts_with("dog"),
                picked.contains(id),
                "only the picked results changed: {id:?}"
            );
        }
        assert!(
            model.picked_text().is_empty(),
            "the replaced results no longer match by their text"
        );
        session.undo().expect("an undo step");
        assert!(
            ids.iter().all(|id| chars(&session, *id).starts_with("cat")),
            "one undo step restores both"
        );
    }

    #[test]
    fn replace_all_changes_every_match_find_lists() {
        let (mut session, ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            replace: "dog".to_owned(),
            ..FindModel::default()
        };
        let replaced = replace_all(&mut session, &mut model);
        assert_eq!(replaced, 5);
        assert!(ids.iter().all(|id| chars(&session, *id).starts_with("dog")));
        assert!(
            model.results.is_empty(),
            "the refreshed list has no matches"
        );
    }

    #[test]
    fn another_file_drops_the_results_and_picks_of_the_file_they_were_found_in() {
        let (mut session, ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        model.picked = vec![ids[1]];
        model.replace = "dog".to_owned();
        // The second file uses the same layer ids, so only the scope tells the
        // two apart.
        session.execute("file.new", &json!({})).expect("a file");
        let other: Vec<NodeId> = (0..5)
            .map(|k| {
                id_of(
                    &session
                        .execute(
                            "text.create",
                            &json!({ "text": format!("cat {k}"), "x": 0, "y": k * 40 }),
                        )
                        .expect("a text layer"),
                )
            })
            .collect();
        assert_eq!(other, ids, "the two files use the same layer ids");
        session
            .execute("select.none", &json!({}))
            .expect("no selection");

        // The results and the pick are from the first file; the second is in front.
        replace_picked(&mut session, &mut model);
        step_to(&mut session, &mut model, 1);
        assert!(
            other
                .iter()
                .all(|id| chars(&session, *id).starts_with("cat")),
            "Replace changes nothing in the other file"
        );
        assert!(
            session.selection().is_empty(),
            "stepping selects nothing in the other file"
        );
        assert!(
            model.results.is_empty() && model.picked.is_empty() && model.current.is_none(),
            "the dialog drops them too"
        );

        session.active = 0;
        assert!(
            ids.iter().all(|id| chars(&session, *id).starts_with("cat")),
            "nor in the first"
        );
    }

    #[test]
    fn editing_the_query_drops_the_results_and_picks_of_the_old_one() {
        for query in ["ca", ""] {
            let (mut session, ids) = five();
            let mut model = FindModel {
                find: "cat".to_owned(),
                ..FindModel::default()
            };
            search(&mut session, &mut model, SelectMatches::No);
            model.picked = vec![ids[1]];
            model.replace = "dog".to_owned();
            // "ca" still matches every layer: Replace must not act on picks
            // made for "cat".
            model.find = query.to_owned();
            let mut stale = model.clone();
            replace_picked(&mut session, &mut stale);
            assert!(
                ids.iter().all(|id| chars(&session, *id).starts_with("cat")),
                "{query:?}: Replace changes nothing"
            );
            model.forget_stale(scope_of(&session));
            assert!(
                model.results.is_empty() && model.picked.is_empty() && model.current.is_none(),
                "{query:?}: the old results are gone"
            );
        }
    }

    #[test]
    fn all_pages_results_step_across_pages() {
        let mut session = Session::new();
        let a = id_of(
            &session
                .execute("text.create", &json!({ "text": "cat", "x": 0, "y": 0 }))
                .expect("a text layer"),
        );
        session
            .execute("page.add", &json!({ "name": "Two" }))
            .expect("a page");
        let b = id_of(
            &session
                .execute("text.create", &json!({ "text": "a cat", "x": 0, "y": 0 }))
                .expect("a text layer"),
        );
        let pages = session.doc().expect("the document").pages.clone();

        let mut model = FindModel {
            find: "cat".to_owned(),
            all_pages: true,
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        assert_eq!(
            model.results.iter().map(|r| r.id).collect::<Vec<_>>(),
            vec![a, b]
        );
        for (k, id) in [a, b].into_iter().enumerate() {
            step_to(&mut session, &mut model, k);
            assert_eq!(
                session.selection(),
                vec![id],
                "step {k} goes to its page and selects it"
            );
            assert_eq!(session.page().expect("a page"), pages[k]);
            assert_eq!(model.results.len(), 2, "the list outlives the page change");
        }
    }

    // ── The dialog, in a real window ────────────────────────────────────────

    /// A surface for the dialog to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: FindHandle,
        session: Rc<RefCell<Session>>,
        closed: Rc<RefCell<bool>>,
        toasts: Rc<RefCell<Vec<String>>>,
    }

    impl FindHost for Host {
        fn close_find(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn toast_find(&mut self, message: &str, cx: &mut Context<Self>) {
            self.toasts.borrow_mut().push(message.to_owned());
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            find_dialog(&self.state, &self.session, cx)
        }
    }

    /// Open a window with the dialog in it.
    fn open(
        cx: &mut gpui::TestAppContext,
        session: Session,
        model: FindModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(FindState::new(model)));
        let session = Rc::new(RefCell::new(session));
        let closed = Rc::new(RefCell::new(false));
        let toasts = Rc::new(RefCell::new(Vec::new()));
        cx.add_window_view(|_, _| Host {
            state,
            session,
            closed,
            toasts,
        })
    }

    /// Draw the dialog in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(700.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the dialog draws.
    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dialog draws {selector}"))
    }

    /// Press one key.
    fn press(window: &mut VisualTestContext, keystroke: &str) {
        let keystroke = gpui::Keystroke::parse(keystroke).expect("a keystroke");
        window.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
        window.run_until_parked();
    }

    /// Type text into whatever has the focus.
    fn type_text(window: &mut VisualTestContext, text: &str) {
        for character in text.chars() {
            press(window, &character.to_string());
        }
    }

    #[gpui::test]
    fn the_dialog_draws_the_results_and_their_empty_state(cx: &mut gpui::TestAppContext) {
        let (mut session, _ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        assert_eq!(model.results.len(), 5);
        let (root, window) = open(cx, session, model);
        draw(&root, window);

        assert!(bounds(window, "find-dialog").size.height > px(0.0));
        assert!(bounds(window, "find-query").size.height > px(0.0));
        assert!(bounds(window, "find-replace-field").size.height > px(0.0));
        assert!(bounds(window, "find-result-0").size.height > px(0.0));
        assert!(bounds(window, "find-result-4").size.height > px(0.0));
        assert!(bounds(window, "find-results").size.height > px(0.0));
        assert!(bounds(window, "find-next").size.height > px(0.0));
        assert!(bounds(window, "find-previous").size.height > px(0.0));

        // No matches: the list and the footer are gone, the fields stay.
        let (session, _ids) = five();
        let model = FindModel {
            find: "no such text".to_owned(),
            ..FindModel::default()
        };
        let (root, window) = open(cx, session, model);
        draw(&root, window);
        assert!(bounds(window, "find-query").size.height > px(0.0));
        assert!(window.debug_bounds("find-results").is_none());
        assert!(window.debug_bounds("find-next").is_none());
    }

    #[gpui::test]
    fn clicking_a_result_steps_to_it(cx: &mut gpui::TestAppContext) {
        let (mut session, ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        let (root, window) = open(cx, session, model);
        draw(&root, window);

        let row = bounds(window, "find-result-2");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let selected = root.read_with(cx, |host, _| host.session.borrow().selection());
        assert_eq!(selected, vec![ids[2]]);
        let current = root.read_with(cx, |host, _| host.state.borrow().model.current);
        assert_eq!(current, Some(2));
    }

    #[gpui::test]
    fn clicking_a_results_box_picks_it_without_stepping(cx: &mut gpui::TestAppContext) {
        let (mut session, ids) = five();
        let mut model = FindModel {
            find: "cat".to_owned(),
            ..FindModel::default()
        };
        search(&mut session, &mut model, SelectMatches::No);
        let (root, window) = open(cx, session, model);
        draw(&root, window);

        let pick = bounds(window, "find-result-1-pick");
        window.simulate_click(pick.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let picked = root.read_with(cx, |host, _| host.state.borrow().model.picked.clone());
        assert_eq!(picked, vec![ids[1]]);
        let current = root.read_with(cx, |host, _| host.state.borrow().model.current);
        assert_eq!(current, None, "the box picks; the row under it steps");
    }

    #[gpui::test]
    fn typing_in_the_find_field_and_pressing_enter_searches(cx: &mut gpui::TestAppContext) {
        let (session, ids) = five();
        let (root, window) = open(cx, session, FindModel::default());
        draw(&root, window);

        let field = bounds(window, "find-query");
        window.simulate_click(field.center(), gpui::Modifiers::none());
        window.run_until_parked();
        type_text(window, "cat");
        press(window, "enter");
        draw(&root, window);

        assert!(
            window.debug_bounds("find-result-0").is_some(),
            "the results are on screen"
        );
        let selected = root.read_with(cx, |host, _| host.session.borrow().selection());
        assert_eq!(
            selected, ids,
            "Find selects every match, as figcraft's does"
        );
        let toasts = root.read_with(cx, |host, _| host.toasts.borrow().clone());
        assert_eq!(toasts, vec!["5 matches".to_owned()]);
    }

    #[gpui::test]
    fn the_close_button_asks_the_host_to_close(cx: &mut gpui::TestAppContext) {
        let (session, _ids) = five();
        let (root, window) = open(cx, session, FindModel::default());
        draw(&root, window);

        let close = bounds(window, "find-close");
        window.simulate_click(close.center(), gpui::Modifiers::none());
        window.run_until_parked();

        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }
}
