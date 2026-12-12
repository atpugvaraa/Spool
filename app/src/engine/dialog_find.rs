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
            theme::TEXT
        } else {
            theme::TEXT_MUTED
        }))
        .bg(rgb(theme::SURFACE_RAISED))
        .child(label.to_owned());
    if enabled {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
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
        .text_color(rgb(theme::TEXT_SECONDARY))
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
        .bg(rgb(theme::WINDOW))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(if empty {
            theme::TEXT_MUTED
        } else {
            theme::TEXT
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
                .text_color(rgb(theme::TEXT_SECONDARY))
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
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(name),
        );
    }
    head = head.child(
        div()
            .w(px(90.0))
            .flex_none()
            .truncate()
            .text_xs()
            .text_color(rgb(theme::TEXT_MUTED))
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
        .when(current == Some(k), |row| row.bg(rgb(theme::ACCENT_WASH)))
        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
        .cursor_pointer()
        .child(head)
        .child(
            div()
                .text_xs()
                .text_color(rgb(if current == Some(k) {
                    theme::TEXT
                } else {
                    theme::TEXT_SECONDARY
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
        .bg(rgb(theme::WINDOW))
        .border_1()
        .border_color(rgb(theme::BORDER));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT))
                    .child("Find and replace"),
            )
            .child(
                div()
                    .id("find-close")
                    .debug_selector(|| "find-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::TEXT)))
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
            .bg(rgb(theme::SURFACE_RAISED))
            .text_xs()
            .text_color(rgb(theme::TEXT_SECONDARY))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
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
            .bg(rgb(theme::SURFACE_RAISED))
            .border_1()
            .border_color(rgb(theme::BORDER));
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
                        theme::TEXT
                    } else {
                        theme::TEXT_SECONDARY
                    }))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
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
                .text_color(rgb(theme::TEXT_SECONDARY))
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
