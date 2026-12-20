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
use gpui::{div, px, rgb, AnyElement, Context, Div, SharedString, Stateful};
use serde_json::{json, Value};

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
        [] => {}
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

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the Check designs dialog must be able to do.
///
/// The dialog draws and lists; the surface owns the engine session and the
/// window around it. It never touches the document itself, so the engine's
/// command surface stays the one operation boundary.
pub trait CheckDesignsHost: Sized + 'static {
    /// Close the dialog.
    fn close_check_designs(&mut self, cx: &mut Context<Self>);
    /// Show a short message over the canvas.
    fn toast_check_designs(&mut self, message: &str, cx: &mut Context<Self>);
    /// Select a layer and bring it into view.
    fn reveal_layer(&mut self, layer: NodeId, cx: &mut Context<Self>);
}

/// The shared state a surface holds for the dialog.
pub type CheckDesignsHandle = Rc<RefCell<Shown>>;

/// What one row draws, copied out of the state first so the closures do not
/// hold a borrow.
struct RowView {
    k: usize,
    node: NodeId,
    name: String,
    property: String,
    value: String,
    colour: Option<u32>,
    picked: String,
    picked_index: usize,
    matches: Vec<String>,
    near: bool,
    menu: bool,
    left: bool,
}

impl RowView {
    fn of(k: usize, row: &Row, left: bool, menu: bool) -> Self {
        let picked = row.picked_match();
        Self {
            k,
            node: row.node,
            name: row.name.clone(),
            property: property_label(&row.property).to_owned(),
            value: value_text(&row.value),
            colour: colour_of(&row.value),
            picked: picked.map(match_label).unwrap_or_default(),
            picked_index: row.picked(),
            matches: row.matches.iter().map(match_label).collect(),
            near: picked.is_some_and(|m| m["exact"] == false),
            menu,
            left,
        }
    }
}

/// Check designs: the hard-coded values that match a variable or style, each
/// with its matches and an Apply, and an Apply to all in the footer.
pub fn check_designs_dialog<T: CheckDesignsHost>(
    state: &CheckDesignsHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let listing = {
        let mut session = session.borrow_mut();
        let mut shown = state.borrow_mut();
        list_when_changed(&mut session, &mut shown)
    };
    let (open, stale, n, layers, views) = {
        let shown = state.borrow();
        let left: Vec<bool> = shown
            .rows
            .iter()
            .map(|r| left_by_apply_all(&shown.rows, r))
            .collect();
        let views: Vec<RowView> = shown
            .rows
            .iter()
            .enumerate()
            .map(|(k, r)| RowView::of(k, r, left[k], shown.menu == Some(k)))
            .collect();
        let mut nodes: Vec<NodeId> = shown.rows.iter().map(|r| r.node).collect();
        nodes.sort_unstable();
        nodes.dedup();
        (
            shown.open,
            shown.stale,
            shown.rows.len(),
            nodes.len(),
            views,
        )
    };
    if matches!(listing, Listing::NoFile) || !open {
        return div().into_any_element();
    }
    let any_rows = !views.is_empty();

    let mut card = div()
        .id("check-designs")
        .debug_selector(|| "check-designs".to_owned())
        .absolute()
        .right(px(252.0))
        .top(px(52.0))
        .w(px(380.0))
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
                    .child("Check designs"),
            )
            .child({
                let state = Rc::clone(state);
                div()
                    .id("check-designs-close-top")
                    .debug_selector(|| "check-designs-close-top".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                    .child("×")
                    .on_click(cx.listener(move |host, _, _, cx| {
                        state.borrow_mut().open = false;
                        host.close_check_designs(cx);
                        cx.notify();
                    }))
            }),
    );
    if stale {
        card = card.child(
            div()
                .id("check-designs-stale")
                .debug_selector(|| "check-designs-stale".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Waiting for the edit to finish…"),
        );
    }
    if views.is_empty() {
        if !stale {
            card = card.child(
                div()
                    .id("check-designs-empty")
                    .debug_selector(|| "check-designs-empty".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(
                        "Nothing found: no hard-coded value on this page matches a \
                         variable or style.",
                    ),
            );
        }
    } else {
        card = card.child(
            div()
                .id("check-designs-intro")
                .debug_selector(|| "check-designs-intro".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(format!(
                    "Hard-coded values that match a variable or style: {n}"
                )),
        );
        let mut list = div()
            .id("check-designs-list")
            .debug_selector(|| "check-designs-list".to_owned())
            .flex()
            .flex_col()
            .gap(px(2.0))
            .max_h(px(320.0))
            .overflow_y_scroll();
        for view in views {
            list = list.child(draw_row(view, state, session, !stale, cx));
        }
        card = card.child(list);
    }

    let close_click = {
        let state = Rc::clone(state);
        move |host: &mut T, cx: &mut Context<T>| {
            state.borrow_mut().open = false;
            host.close_check_designs(cx);
            cx.notify();
        }
    };
    let all_click = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| {
            let steps: Vec<Value> = {
                let shown = state.borrow();
                shown
                    .rows
                    .iter()
                    .filter(|r| !left_by_apply_all(&shown.rows, r))
                    .map(Row::step)
                    .collect()
            };
            let mut session = session.borrow_mut();
            apply(host, &mut session, steps, cx);
            cx.notify();
        }
    };
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(button(
                "check-designs-close".to_owned(),
                "Close",
                true,
                close_click,
                cx,
            ))
            .child(button(
                "check-designs-apply-all".to_owned(),
                "Apply to all",
                any_rows && !stale,
                all_click,
                cx,
            ))
            .child(div().flex_1())
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(format!("{n} values · {layers} layers")),
            ),
    );
    card.into_any_element()
}

/// One value: a swatch for a colour, the layer, the property and value, the
/// match menu and Apply. `enabled`: Apply can run; `left`: Apply to all leaves
/// this text style row (see [`left_by_apply_all`]), which it says.
fn draw_row<T: CheckDesignsHost>(
    view: RowView,
    state: &CheckDesignsHandle,
    session: &Rc<RefCell<Session>>,
    enabled: bool,
    cx: &mut Context<T>,
) -> AnyElement {
    let RowView {
        k,
        node,
        name,
        property,
        value,
        colour,
        picked,
        picked_index,
        matches,
        near,
        menu,
        left,
    } = view;

    let swatch = div()
        .w(px(16.0))
        .h(px(16.0))
        .flex_none()
        .rounded_sm()
        .bg(rgb(colour.unwrap_or(theme::tokens_now().field)));

    let name_el = div()
        .id(SharedString::from(format!("check-designs-layer-{k}")))
        .debug_selector(move || format!("check-designs-layer-{k}"))
        .truncate()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.text_color(rgb(theme::tokens_now().accent)))
        .child(name)
        .on_click(cx.listener(move |host, _, _, cx| host.reveal_layer(node, cx)));
    let detail = div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .truncate()
        .child(format!("{property} · {value}"));
    let names = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w(px(0.0))
        .gap(px(1.0))
        .child(name_el)
        .child(detail);

    let match_button = div()
        .id(SharedString::from(format!("check-designs-match-{k}")))
        .debug_selector(move || format!("check-designs-match-{k}"))
        .w(px(150.0))
        .flex_none()
        .truncate()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(format!(
            "{}{picked} {}",
            if near { "≈ " } else { "" },
            if menu { "▴" } else { "▾" }
        ))
        .on_click(cx.listener({
            let state = Rc::clone(state);
            move |_host, _, _, cx| {
                let mut shown = state.borrow_mut();
                shown.menu = if shown.menu == Some(k) { None } else { Some(k) };
                cx.notify();
            }
        }));

    let apply_click = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| {
            let step = { state.borrow().rows.get(k).map(Row::step) };
            if let Some(step) = step {
                let mut session = session.borrow_mut();
                apply(host, &mut session, vec![step], cx);
            }
            cx.notify();
        }
    };
    let apply_button = button(
        format!("check-designs-apply-{k}"),
        "Apply",
        enabled,
        apply_click,
        cx,
    );

    let mut row = div()
        .id(SharedString::from(format!("check-designs-row-{k}")))
        .debug_selector(move || format!("check-designs-row-{k}"))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(4.0))
        .py(px(3.0))
        .rounded_sm()
        .when(menu, |row| row.bg(rgb(theme::tokens_now().selected_row)))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(swatch)
                .child(names)
                .child(match_button)
                .child(apply_button),
        );
    if menu {
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .p(px(4.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for (i, label) in matches.iter().enumerate() {
            let selected = i == picked_index;
            list = list.child(
                div()
                    .id(SharedString::from(format!("check-designs-match-{k}-{i}")))
                    .debug_selector(move || format!("check-designs-match-{k}-{i}"))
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
                        label.clone()
                    })
                    .on_click(cx.listener({
                        let state = Rc::clone(state);
                        move |_host, _, _, cx| {
                            let mut shown = state.borrow_mut();
                            if let Some(row) = shown.rows.get_mut(k) {
                                row.picked = i;
                            }
                            shown.menu = None;
                            cx.notify();
                        }
                    })),
            );
        }
        row = row.child(list);
    }
    if left {
        row = row.child(
            div()
                .id(SharedString::from(format!("check-designs-note-{k}")))
                .debug_selector(move || format!("check-designs-note-{k}"))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(
                    "Apply to all binds this layer's variables and leaves this style, \
                     which would drop them.",
                ),
        );
    }
    row.into_any_element()
}

/// One small text button: quiet until hovered, dimmed when disabled.
fn button<T: CheckDesignsHost>(
    id: String,
    label: &str,
    enabled: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let mut out = div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id.clone())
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

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// A match as its menu shows it: its name, whether it is a style or a variable
/// (and its collection), its library's name, and a near match's value.
pub fn match_label(m: &Value) -> String {
    let name = m["name"].as_str().unwrap_or_default();
    let mut s = match (
        m["type"].as_str(),
        m.get("collection").and_then(Value::as_str),
    ) {
        (Some("style"), _) => format!("{name} · Style"),
        (_, Some(c)) => format!("{name} · Variable in {c}"),
        _ => format!("{name} · Variable"),
    };
    if let Some(lib) = m.get("libraryName").and_then(Value::as_str) {
        s = format!("{s} · {lib}");
    }
    if m["exact"] == false {
        if let Some(v) = m.get("value") {
            s = format!("{s} ({})", value_text(v));
        }
    }
    s
}

/// A value as the panels show it: a colour's hex digits, a number, a text's font
/// and size.
pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(hex) => hex.trim_start_matches('#').to_uppercase(),
        Value::Number(x) => number_text(x.as_f64().unwrap_or_default()),
        Value::Object(o) => {
            let field = |k: &str| o.get(k).map(value_text).unwrap_or_default();
            format!(
                "{} {} {}",
                field("fontFamily"),
                field("fontStyle"),
                field("fontSize")
            )
            .trim()
            .to_owned()
        }
        _ => String::new(),
    }
}

/// A number without a pointless `.0`.
fn number_text(x: f64) -> String {
    if x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// The name of property `key` as the Design panel calls it.
pub fn property_label(key: &str) -> &str {
    match key.split('/').next().unwrap_or(key) {
        "fills" => "Fill",
        "strokes" => "Stroke",
        "gap" => "Gap",
        "crossGap" => "Row gap",
        "paddingTop" => "Top padding",
        "paddingRight" => "Right padding",
        "paddingBottom" => "Bottom padding",
        "paddingLeft" => "Left padding",
        "cornerRadius" => "Corner radius",
        "topLeftRadius" => "Top left radius",
        "topRightRadius" => "Top right radius",
        "bottomRightRadius" => "Bottom right radius",
        "bottomLeftRadius" => "Bottom left radius",
        "fontSize" => "Font size",
        "lineHeight" => "Line height",
        "letterSpacing" => "Letter spacing",
        "textStyle" => "Text style",
        _ => key,
    }
}

/// The colour a value names, for the row's swatch: a hex string's RGB.
fn colour_of(value: &Value) -> Option<u32> {
    let hex = value.as_str()?.trim_start_matches('#');
    u32::from_str_radix(hex.get(..6)?, 16).ok()
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{point, size, Entity, Render, VisualTestContext};

    // ── The engine's own fixtures ────────────────────────────────────────────

    fn ex(session: &mut Session, command: &str, params: Value) -> Value {
        session
            .execute(command, &params)
            .unwrap_or_else(|e| panic!("{command} {params}: {e}"))
    }

    fn rect(session: &mut Session, props: Value) -> NodeId {
        NodeId(
            ex(
                session,
                "shape.rectangle",
                json!({"x": 0, "y": 0, "width": 10, "height": 10, "props": props}),
            )["id"]
                .as_u64()
                .expect("an id"),
        )
    }

    fn collection(session: &mut Session) {
        let _ = ex(session, "variable.createCollection", json!({"name": "T"}));
    }

    fn row_of(node: u64, property: &str, matches: Value) -> Row {
        Row::of(&json!({
            "node": node,
            "name": "Box",
            "property": property,
            "value": "#FF0000",
            "matches": matches,
        }))
        .expect("a row")
    }

    // ── The model ────────────────────────────────────────────────────────────

    #[test]
    fn a_row_reads_a_suggestion_and_defaults_to_the_nearest_match() {
        let value = json!({
            "node": 7,
            "name": "Box",
            "property": "fills/0/color",
            "value": "#FF0000",
            "matches": [
                {"type": "variable", "id": "VariableID:1", "name": "red"},
                {"type": "variable", "id": "VariableID:2", "name": "near red", "exact": false, "value": "#FC0000"},
            ],
        });
        let mut row = Row::of(&value).expect("a row");
        assert_eq!(row.node, NodeId(7));
        assert_eq!(row.name, "Box");
        assert_eq!(row.property, "fills/0/color");
        assert_eq!(row.value, json!("#FF0000"));
        assert_eq!(row.matches.len(), 2);
        assert_eq!(row.picked, 0, "the nearest match is picked first");
        assert_eq!(row.picked_match().expect("a match")["name"], json!("red"));
        row.picked = 1;
        assert_eq!(
            row.picked_match().expect("a match")["name"],
            json!("near red")
        );
        assert!(
            Row::of(&json!({"node": 1, "matches": []})).is_none(),
            "a suggestion without matches is not a row"
        );
    }

    #[test]
    fn a_picked_match_is_kept_by_its_library_not_only_its_id() {
        let m = |library: &str| json!({"type": "variable", "id": "VariableID:1", "name": "red", "library": library});
        let row = |picked| Row {
            node: NodeId(7),
            name: "Box".into(),
            property: "fills/0/color".into(),
            value: json!("#FF0000"),
            matches: vec![m("a"), m("b")],
            picked,
        };
        let before = [row(1)];
        let mut after = [row(0)];
        keep_picks(&before, &mut after);
        assert_eq!(
            after[0].picked, 1,
            "library b's variable stays picked, not a's of the same id"
        );
    }

    // ── The commands ────────────────────────────────────────────────────────

    #[test]
    fn a_variable_step_binds_the_picked_match_to_the_property() {
        let row = row_of(
            7,
            "cornerRadius",
            json!([{"type": "variable", "id": "VariableID:1", "name": "space"}]),
        );
        let step = row.step();
        assert_eq!(step["command"], json!("variable.bind"));
        assert_eq!(step["params"]["ids"], json!([7]));
        assert_eq!(step["params"]["field"], json!("cornerRadius"));
        assert_eq!(step["params"]["variable"], json!("VariableID:1"));
        assert!(
            step["params"].get("library").is_none(),
            "a file's variable names no library"
        );
    }

    #[test]
    fn a_style_step_targets_the_list_the_colour_is_in() {
        let style = || json!({"type": "style", "id": "StyleID:1", "name": "Brand"});
        let fill = row_of(7, "fills/0/color", json!([style()]));
        assert_eq!(fill.step()["command"], json!("style.apply"));
        assert_eq!(fill.step()["params"]["target"], json!("fill"));
        let stroke = row_of(7, "strokes/0/color", json!([style()]));
        assert_eq!(stroke.step()["params"]["target"], json!("stroke"));
        let text = row_of(7, "textStyle", json!([style()]));
        assert_eq!(text.step()["command"], json!("style.apply"));
        assert!(
            text.step()["params"].get("target").is_none(),
            "a text style needs no target"
        );
    }

    #[test]
    fn a_library_match_names_its_library_in_the_step() {
        let row = row_of(
            7,
            "cornerRadius",
            json!([{"type": "variable", "id": "VariableID:1", "name": "space", "library": "lib-1"}]),
        );
        let step = row.step();
        assert_eq!(step["command"], json!("library.bindVariable"));
        assert_eq!(step["params"]["library"], json!("lib-1"));
    }

    #[test]
    fn apply_to_all_leaves_the_text_style_that_would_drop_a_bound_variable() {
        let style = || json!([{"type": "style", "id": "StyleID:1", "name": "Body"}]);
        let size = || json!([{"type": "variable", "id": "VariableID:1", "name": "size"}]);
        let text_style = row_of(7, "textStyle", style());
        let font_size = row_of(7, "fontSize", size());
        let other_style = row_of(8, "textStyle", style());
        assert!(
            left_by_apply_all(&[text_style.clone(), font_size.clone()], &text_style),
            "the style would drop the font size's binding"
        );
        assert!(
            !left_by_apply_all(std::slice::from_ref(&text_style), &text_style),
            "no variable row for the style to drop"
        );
        assert!(
            !left_by_apply_all(&[other_style.clone(), font_size], &other_style),
            "another layer's font size does not count"
        );
    }

    // ── The list ────────────────────────────────────────────────────────────

    #[test]
    fn the_list_follows_the_engine_and_a_bound_layer_leaves_it() {
        let mut session = Session::new();
        collection(&mut session);
        let _ = ex(
            &mut session,
            "variable.create",
            json!({"collection": "T", "name": "space", "type": "number", "value": 16}),
        );
        let a = rect(&mut session, json!({"cornerRadius": 16}));
        let mut shown = Shown::open();
        assert_eq!(list_when_changed(&mut session, &mut shown), Listing::Listed);
        assert_eq!(shown.rows.len(), 1, "a radius the variable can stand for");
        assert_eq!(shown.rows[0].node, a);
        assert_eq!(shown.rows[0].property, "cornerRadius");

        // Bind the row the way the dialog's Apply does; the list follows the file.
        let step = shown.rows[0].step();
        let _ = ex(&mut session, "variable.bind", step["params"].clone());
        assert_eq!(list_when_changed(&mut session, &mut shown), Listing::Listed);
        assert!(shown.rows.is_empty(), "a bound layer leaves the list");

        session.undo().expect("an undo step");
        assert_eq!(list_when_changed(&mut session, &mut shown), Listing::Listed);
        assert_eq!(shown.rows.len(), 1, "listed again after undo");
    }

    #[test]
    fn a_drag_waits_for_the_list_and_a_cancelled_edit_lets_it_apply_again() {
        let mut session = Session::new();
        collection(&mut session);
        let _ = ex(
            &mut session,
            "variable.create",
            json!({"collection": "T", "name": "space", "type": "number", "value": 16}),
        );
        let a = rect(&mut session, json!({"cornerRadius": 16}));
        let mut shown = Shown::open();
        assert_eq!(list_when_changed(&mut session, &mut shown), Listing::Listed);
        assert_eq!(shown.rows.len(), 1);

        session.begin_interaction("Edit").expect("an interaction");
        let _ = ex(
            &mut session,
            "node.set",
            json!({"id": a, "props": {"name": "Moved"}}),
        );
        assert_eq!(
            list_when_changed(&mut session, &mut shown),
            Listing::Waiting
        );
        assert!(shown.stale, "the list waits for the edit");

        session.cancel_interaction().expect("a cancel");
        assert_eq!(list_when_changed(&mut session, &mut shown), Listing::Listed);
        assert!(
            !shown.stale,
            "back at the listed version, the rows hold again"
        );
        assert_eq!(shown.rows.len(), 1);
    }

    // ── The dialog, in a real window ────────────────────────────────────────

    /// A surface for the dialog to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: CheckDesignsHandle,
        session: Rc<RefCell<Session>>,
        closed: Rc<RefCell<bool>>,
        toasts: Rc<RefCell<Vec<String>>>,
        revealed: Rc<RefCell<Vec<NodeId>>>,
    }

    impl CheckDesignsHost for Host {
        fn close_check_designs(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn toast_check_designs(&mut self, message: &str, cx: &mut Context<Self>) {
            self.toasts.borrow_mut().push(message.to_owned());
            cx.notify();
        }

        fn reveal_layer(&mut self, layer: NodeId, cx: &mut Context<Self>) {
            self.revealed.borrow_mut().push(layer);
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            check_designs_dialog(&self.state, &self.session, cx)
        }
    }

    /// Open a window with the dialog in it.
    fn open(
        cx: &mut gpui::TestAppContext,
        session: Rc<RefCell<Session>>,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let state: CheckDesignsHandle = Rc::new(RefCell::new(Shown::open()));
        crate::engine::ui::test_window(cx, |_, _| Host {
            state,
            session,
            closed: Rc::new(RefCell::new(false)),
            toasts: Rc::new(RefCell::new(Vec::new())),
            revealed: Rc::new(RefCell::new(Vec::new())),
        })
    }

    /// Draw the dialog in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(900.0), px(800.0)),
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

    #[gpui::test]
    fn the_dialog_draws_a_row_and_applies_it(cx: &mut gpui::TestAppContext) {
        let mut session = Session::new();
        collection(&mut session);
        let _ = ex(
            &mut session,
            "variable.create",
            json!({"collection": "T", "name": "space", "type": "number", "value": 16}),
        );
        let a = rect(&mut session, json!({"cornerRadius": 16}));
        let session = Rc::new(RefCell::new(session));
        let probe = Rc::clone(&session);
        let (root, window) = open(cx, session);
        draw(&root, window);
        let _ = bounds(window, "check-designs");
        let _ = bounds(window, "check-designs-row-0");
        let apply = bounds(window, "check-designs-apply-0");
        window.simulate_click(apply.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let bound = probe
            .borrow()
            .doc()
            .expect("the document")
            .node(a)
            .expect("the layer")
            .bound
            .contains_key("cornerRadius");
        assert!(bound, "Apply bound the radius to the variable");
    }

    #[gpui::test]
    fn an_empty_list_says_nothing_was_found(cx: &mut gpui::TestAppContext) {
        let mut session = Session::new();
        let _ = rect(&mut session, json!({"cornerRadius": 16}));
        let session = Rc::new(RefCell::new(session));
        let (root, window) = open(cx, session);
        draw(&root, window);
        let _ = bounds(window, "check-designs-empty");
        assert!(
            window.debug_bounds("check-designs-row-0").is_none(),
            "nothing to list"
        );
    }
}
