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

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the Batch rename dialog must be able to do.
///
/// The surface owns the engine session and the window around it; the dialog
/// never renames layers itself, so every rename goes through
/// `object.batchRename` on the host's session.
pub trait BatchRenameHost: Sized + 'static {
    /// Close the dialog.
    fn close_batch_rename(&mut self, cx: &mut Context<Self>);
    /// Run the rename the fields describe, through `object.batchRename`.
    fn run_batch_rename(&mut self, params: Value, cx: &mut Context<Self>);
}

/// The dialog's own state: the model, and the focus of its fields.
///
/// Presentation only: never in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct BatchRenameState {
    /// The fields and the layers.
    pub model: BatchRenameModel,
    /// The keyboard focus of the Match field, made once.
    find_focus: Option<FocusHandle>,
    /// The keyboard focus of the Rename to field, made once.
    to_focus: Option<FocusHandle>,
    /// The keyboard focus of the start number, made once.
    start_focus: Option<FocusHandle>,
}

impl Default for BatchRenameState {
    fn default() -> Self {
        Self {
            model: BatchRenameModel::default(),
            find_focus: None,
            to_focus: None,
            start_focus: None,
        }
    }
}

impl BatchRenameState {
    /// The state a dialog starts in, over a model.
    pub fn new(model: BatchRenameModel) -> Self {
        Self {
            model,
            ..Self::default()
        }
    }
}

/// The shared state a surface holds for the dialog.
pub type BatchRenameHandle = Rc<RefCell<BatchRenameState>>;

/// Which field takes the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    /// The Match field.
    Find,
    /// The Rename to field.
    To,
    /// The start number.
    Start,
}

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// A secondary action.
    Quiet,
    /// The dialog's main action.
    Primary,
}

/// The keyboard focus of one field.
///
/// Made once, when the field is first drawn: a focus handle belongs to the
/// window it was made in, so a new one on every frame would lose the focus the
/// user had.
fn field_focus<T: BatchRenameHost>(
    state: &BatchRenameHandle,
    field: Field,
    cx: &mut Context<T>,
) -> Option<FocusHandle> {
    let mut state = state.borrow_mut();
    let slot = match field {
        Field::Find => &mut state.find_focus,
        Field::To => &mut state.to_focus,
        Field::Start => &mut state.start_focus,
    };
    if slot.is_none() {
        *slot = Some(cx.focus_handle());
    }
    slot.clone()
}

/// Type into, delete from, or clear one text field.
fn edit_field<T: BatchRenameHost>(
    state: &BatchRenameHandle,
    field: Field,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    let text = match field {
        Field::Find => &mut state.model.find,
        Field::To => &mut state.model.to,
        Field::Start => return,
    };
    match key {
        "backspace" => {
            text.pop();
        }
        "escape" => text.clear(),
        _ => match typed.filter(|typed| typed.chars().count() == 1) {
            Some(typed) => text.push_str(typed),
            None => return,
        },
    }
    cx.notify();
}

/// The key handler of one text field.
fn typing_key<T: BatchRenameHost>(
    state: &BatchRenameHandle,
    field: Field,
) -> impl Fn(&mut T, &str, Option<&str>, &mut Context<T>) + 'static {
    let state = Rc::clone(state);
    move |_host, key, typed, cx| edit_field(&state, field, key, typed, cx)
}

/// Run the rename the fields describe, then close the dialog.
fn run_rename<T: BatchRenameHost>(host: &mut T, state: &BatchRenameHandle, cx: &mut Context<T>) {
    let params = {
        let state = state.borrow();
        if !state.model.ready() {
            return;
        }
        state.model.params()
    };
    host.run_batch_rename(params, cx);
    host.close_batch_rename(cx);
}

/// One small text button: quiet until hovered, dimmed when it has no action.
///
/// `on_click` is the action, or `None` for a disabled button: a button with
/// nothing to do says so by having nothing to call, not by a flag.
fn button<T: BatchRenameHost>(
    id: &'static str,
    label: &str,
    tone: Tone,
    on_click: Option<impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let enabled = on_click.is_some();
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
        .bg(rgb(match tone {
            Tone::Quiet => theme::tokens_now().field,
            Tone::Primary => theme::tokens_now().selected_row,
        }))
        .child(label.to_owned());
    if let Some(on_click) = on_click {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)));
    }
    out
}

/// One text field: its text or its hint, and the keys it takes.
fn text_field<T: BatchRenameHost>(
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
        field = field.on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            let typed = if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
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
        }));
    }
    field
}

/// Rename layers: Match, Rename to with buttons for the current name and
/// numbers, where numbers start, a preview of the first new names, then one
/// `object.batchRename` through the host.
pub fn batch_rename_dialog<T: BatchRenameHost>(
    state: &BatchRenameHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let find_focus = field_focus(state, Field::Find, cx);
    let to_focus = field_focus(state, Field::To, cx);
    let start_focus = field_focus(state, Field::Start, cx);

    let preview = {
        let session = session.borrow();
        let state = state.borrow();
        session
            .doc()
            .map_or_else(|_| Vec::new(), |doc| state.model.preview(doc))
    };
    let (find, to, regex, start, n, ready, error) = {
        let state = state.borrow();
        let model = &state.model;
        (
            model.find.clone(),
            model.to.clone(),
            model.regex,
            model.start,
            model.ids.len(),
            model.ready(),
            model.rename().err(),
        )
    };

    let find_key = typing_key(state, Field::Find);
    let to_key = {
        let state = Rc::clone(state);
        move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| {
            // Enter renames, as figcraft's Rename to field does.
            if key == "enter" {
                run_rename(host, &state, cx);
                return;
            }
            edit_field(&state, Field::To, key, typed, cx);
        }
    };
    let start_key = {
        let state = Rc::clone(state);
        move |_host: &mut T, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            let start = &mut state.model.start;
            match event.keystroke.key.as_str() {
                "up" | "right" => *start = start.saturating_add(1).min(MAX_START),
                "down" | "left" => *start = start.saturating_sub(1),
                "backspace" => *start /= 10,
                _ => return,
            }
            cx.notify();
        }
    };
    let regex_toggle = {
        let state = Rc::clone(state);
        move |_: &mut T, _: &gpui::ClickEvent, _window: &mut Window, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            state.model.regex = !state.model.regex;
            cx.notify();
        }
    };
    let start_down = {
        let state = Rc::clone(state);
        move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            let start = &mut state.model.start;
            *start = start.saturating_sub(1);
            cx.notify();
        }
    };
    let start_up = {
        let state = Rc::clone(state);
        move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            let start = &mut state.model.start;
            *start = start.saturating_add(1).min(MAX_START);
            cx.notify();
        }
    };
    let cancel = move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.close_batch_rename(cx);
    };
    let apply = {
        let state = Rc::clone(state);
        move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            run_rename(host, &state, cx);
        }
    };

    // The three codes the Rename to field understands, appended to it.
    let mut codes = div().flex().items_center().gap_1();
    for (id, label, code) in [
        ("batch-rename-current-name", "Current name", "$&"),
        ("batch-rename-number-up", "Number ↑", "$n"),
        ("batch-rename-number-down", "Number ↓", "$N"),
    ] {
        let state = Rc::clone(state);
        let to_focus = to_focus.clone();
        codes = codes.child(button(
            id,
            label,
            Tone::Quiet,
            Some(move |_: &mut T, window: &mut Window, cx: &mut Context<T>| {
                state.borrow_mut().model.to.push_str(code);
                if let Some(focus) = &to_focus {
                    window.focus(focus, cx);
                }
                cx.notify();
            }),
            cx,
        ));
    }

    let mut start_field = div()
        .id("batch-rename-start")
        .debug_selector(|| "batch-rename-start".to_owned())
        .flex()
        .items_center()
        .justify_center()
        .h(px(22.0))
        .min_w(px(48.0))
        .px(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .cursor_text()
        .child(start.to_string());
    if let Some(focus) = start_focus.as_ref() {
        start_field = start_field
            .track_focus(focus)
            .on_key_down(cx.listener(start_key));
    }

    let mut card = div()
        .id("batch-rename-dialog")
        .debug_selector(|| "batch-rename-dialog".to_owned())
        .absolute()
        .left(px(260.0))
        .top(px(120.0))
        .w(px(320.0))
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
                    .child("Rename layers"),
            )
            .child(
                div()
                    .id("batch-rename-close")
                    .debug_selector(|| "batch-rename-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                    .child("×")
                    .on_click(cx.listener(|host, _, _, cx| host.close_batch_rename(cx))),
            ),
    );
    card = card.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(layers_label(n)),
    );
    card = card.child(text_field(
        "batch-rename-find",
        find_focus.as_ref(),
        &find,
        "Match (empty: the whole name)",
        find_key,
        cx,
    ));
    card = card.child(
        div()
            .id("batch-rename-regex")
            .debug_selector(|| "batch-rename-regex".to_owned())
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .child(if regex { "☑" } else { "☐" })
            .child("Regular expression")
            .on_click(cx.listener(regex_toggle)),
    );
    card = card.child(text_field(
        "batch-rename-to",
        to_focus.as_ref(),
        &to,
        "Rename to",
        to_key,
        cx,
    ));
    card = card.child(codes);
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child("Start ascending from / stop descending at"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(button(
                        "batch-rename-start-down",
                        "−",
                        Tone::Quiet,
                        Some(start_down),
                        cx,
                    ))
                    .child(start_field)
                    .child(button(
                        "batch-rename-start-up",
                        "+",
                        Tone::Quiet,
                        Some(start_up),
                        cx,
                    )),
            ),
    );
    let mut preview_list = div()
        .id("batch-rename-preview")
        .debug_selector(|| "batch-rename-preview".to_owned())
        .flex()
        .flex_col()
        .gap(px(2.0));
    if let Some(error) = error {
        card = card.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().accent))
                .child(error),
        );
    } else {
        for (old, new) in preview {
            preview_list = preview_list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child(old),
                    )
                    .child(
                        div()
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .child("→"),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(theme::tokens_now().text))
                            .child(new),
                    ),
            );
        }
        if ready && n > PREVIEW_ROWS {
            preview_list = preview_list.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(more_label(n - PREVIEW_ROWS)),
            );
        }
        card = card.child(preview_list);
    }
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .child(button(
                "batch-rename-cancel",
                "Cancel",
                Tone::Quiet,
                Some(cancel),
                cx,
            ))
            .child(button(
                "batch-rename-apply",
                "Rename",
                Tone::Primary,
                ready.then_some(apply),
                cx,
            )),
    );
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three text layers named `item 0`, `item 1`, `item 2`, bottom first.
    fn three() -> (Session, Vec<NodeId>) {
        let mut session = Session::new();
        let ids: Vec<NodeId> = (0..3)
            .map(|k| {
                let id = NodeId(
                    session
                        .execute(
                            "text.create",
                            &json!({ "text": format!("t{k}"), "x": 0, "y": k * 40 }),
                        )
                        .expect("a text layer")["id"]
                        .as_u64()
                        .expect("an id"),
                );
                session
                    .execute(
                        "object.rename",
                        &json!({ "ids": [id], "name": format!("item {k}") }),
                    )
                    .expect("a name");
                id
            })
            .collect();
        (session, ids)
    }

    /// A layer's name.
    fn name_of(doc: &Document, id: NodeId) -> String {
        doc.node(id).expect("the layer").name.clone()
    }

    // ── The model ────────────────────────────────────────────────────────────

    #[test]
    fn a_pattern_numbers_the_names() {
        let (session, ids) = three();
        let doc = session.doc().expect("the document");
        let model = BatchRenameModel {
            ids: ids.clone(),
            to: "Layer $n".to_owned(),
            ..BatchRenameModel::default()
        };
        assert_eq!(
            model.preview(doc),
            vec![
                ("item 0".to_owned(), "Layer 1".to_owned()),
                ("item 1".to_owned(), "Layer 2".to_owned()),
                ("item 2".to_owned(), "Layer 3".to_owned()),
            ],
            "numbers count up from the bottom"
        );

        let down = BatchRenameModel {
            to: "Layer $N".to_owned(),
            start: 5,
            ..model.clone()
        };
        assert_eq!(
            down.preview(doc)
                .into_iter()
                .map(|(_, new)| new)
                .collect::<Vec<_>>(),
            vec![
                "Layer 7".to_owned(),
                "Layer 6".to_owned(),
                "Layer 5".to_owned()
            ],
            "$N counts down to start"
        );

        let padded = BatchRenameModel {
            to: "L $nn".to_owned(),
            ..model
        };
        assert_eq!(padded.preview(doc)[0].1, "L 01", "$nn pads to two digits");
    }

    #[test]
    fn an_empty_match_renames_the_whole_name() {
        let (session, ids) = three();
        let doc = session.doc().expect("the document");
        let model = BatchRenameModel {
            ids,
            to: "Frame".to_owned(),
            ..BatchRenameModel::default()
        };
        assert_eq!(
            model
                .preview(doc)
                .iter()
                .map(|(_, new)| new.as_str())
                .collect::<Vec<_>>(),
            vec!["Frame", "Frame", "Frame"],
            "with no match the pattern is the whole name"
        );
    }

    #[test]
    fn an_empty_replacement_deletes_the_match() {
        let (session, ids) = three();
        let doc = session.doc().expect("the document");
        let model = BatchRenameModel {
            ids,
            find: "item ".to_owned(),
            ..BatchRenameModel::default()
        };
        assert_eq!(
            model.preview(doc)[0],
            ("item 0".to_owned(), "0".to_owned()),
            "the match goes, the rest stays"
        );
    }

    #[test]
    fn a_name_that_does_not_match_keeps_its_name() {
        let (session, ids) = three();
        let doc = session.doc().expect("the document");
        let model = BatchRenameModel {
            ids,
            find: "zzz".to_owned(),
            to: "x".to_owned(),
            ..BatchRenameModel::default()
        };
        let preview = model.preview(doc);
        assert_eq!(preview.len(), 3, "every layer is still previewed");
        for (old, new) in preview {
            assert_eq!(old, new, "nothing matched, so nothing changed");
        }
    }

    #[test]
    fn the_preview_is_the_first_five_layers_in_document_order() {
        let mut session = Session::new();
        let ids: Vec<NodeId> = (0..7)
            .map(|k| {
                let id = NodeId(
                    session
                        .execute(
                            "text.create",
                            &json!({ "text": format!("t{k}"), "x": 0, "y": k * 40 }),
                        )
                        .expect("a text layer")["id"]
                        .as_u64()
                        .expect("an id"),
                );
                session
                    .execute(
                        "object.rename",
                        &json!({ "ids": [id], "name": format!("item {k}") }),
                    )
                    .expect("a name");
                id
            })
            .collect();
        let doc = session.doc().expect("the document");
        // The dialog opens with the ids out of order: it sorts them itself.
        let reversed: Vec<NodeId> = ids.iter().rev().copied().collect();
        let model = BatchRenameModel {
            to: "L $n".to_owned(),
            ..BatchRenameModel::open(doc, &reversed)
        };
        assert_eq!(
            model.ids,
            z_sorted(doc, &ids),
            "the model is in document order"
        );

        let preview = model.preview(doc);
        assert_eq!(preview.len(), PREVIEW_ROWS, "only the first names show");
        let expected: Vec<String> = model
            .ids
            .iter()
            .take(PREVIEW_ROWS)
            .map(|id| name_of(doc, *id))
            .collect();
        assert_eq!(
            preview
                .iter()
                .map(|(old, _)| old.clone())
                .collect::<Vec<_>>(),
            expected,
            "old names follow the layers' order"
        );
        assert_eq!(
            more_label(7 - PREVIEW_ROWS),
            "and 2 more",
            "the rest are counted"
        );
    }

    #[test]
    fn rename_is_disabled_when_nothing_changes() {
        let (_session, ids) = three();
        let mut model = BatchRenameModel {
            ids,
            ..BatchRenameModel::default()
        };
        assert!(
            !model.ready(),
            "no match and no replacement changes nothing"
        );
        model.to = "Layer".to_owned();
        assert!(model.ready(), "a pattern renames every layer");
        model.find = "item".to_owned();
        model.to.clear();
        assert!(model.ready(), "deleting the match changes the names");
        model.find = "(".to_owned();
        model.regex = true;
        model.to = "x".to_owned();
        assert!(model.rename().is_err(), "an invalid regular expression");
        assert!(!model.ready(), "an invalid rename is not ready");
    }

    #[test]
    fn the_params_are_the_engines_own() {
        let (_session, ids) = three();
        let model = BatchRenameModel {
            ids: ids.clone(),
            find: "item".to_owned(),
            to: "thing".to_owned(),
            regex: true,
            start: 3,
        };
        let params = model.params();
        assert_eq!(params["ids"], json!(ids));
        assert_eq!(params["find"], json!("item"));
        assert_eq!(params["replace"], json!("thing"));
        assert_eq!(params["regex"], json!(true));
        assert_eq!(params["start"], json!(3));
        assert!(
            params.get("name").is_none(),
            "a match has no whole-name pattern"
        );

        let whole = BatchRenameModel {
            find: String::new(),
            ..model
        };
        let params = whole.params();
        assert_eq!(params["name"], json!("thing"));
        assert!(params.get("find").is_none());
        assert!(params.get("replace").is_none());
    }

    #[test]
    fn the_preview_is_what_the_command_renames() {
        let (mut session, ids) = three();
        let model = BatchRenameModel {
            ids,
            find: "item".to_owned(),
            to: "thing $n".to_owned(),
            ..BatchRenameModel::default()
        };
        let preview = model.preview(session.doc().expect("the document"));
        let answer = session
            .execute("object.batchRename", &model.params())
            .expect("a rename");
        let renamed: Vec<String> = answer["names"]
            .as_array()
            .expect("names")
            .iter()
            .map(|row| row["name"].as_str().expect("a name").to_owned())
            .collect();
        assert_eq!(
            renamed,
            preview.into_iter().map(|(_, new)| new).collect::<Vec<_>>(),
            "the dialog shows exactly what the command writes"
        );
    }
}
