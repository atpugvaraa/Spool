//! Spool's mind map outline: a GPUI port of figcraft's
//! `crates/ui-egui/src/panels/mind_outline.rs`.
//!
//! The Outline section of a board's side panel: the selected mind map node's map as an indented
//! list. A row shows its node's text and edits it (`text.set`); the selected node's row is
//! highlighted and editing a row selects its node; Enter adds the next topic and a list pasted in
//! a row adds a topic per line after it (`board.mindMapPaste`); Tab and Shift+Tab indent and
//! outdent, Alt+Up and Alt+Down reorder, and a row dragged by its grip lands beside the row it is
//! dropped above (`board.mindMapMove`). A row with children shows a disclosure triangle, and
//! clicking it folds or opens the row's children (`board.mindMapFold`).
//!
//! What was ported, and from where:
//!
//! | figcraft (egui) | here (GPUI) |
//! |---|---|
//! | `mind_outline::section` | [`MindOutlinePanel`] (`Render`) |
//! | `mind_outline::keys` | [`MindOutlinePanel::handle_key`] + [`outline_key`] |
//! | `mind_outline::add` / `move_to` | [`add_params`] / [`move_params`] |
//! | `list_drag::ListDrag` + `outline_drop` | [`drop_gap`] / [`drop_target`] |
//! | `widgets::text_field_inline` | [`crate::engine::layers::TextField`] |
//!
//! Everything that changes the document goes through [`Session::execute`] with a real command id
//! from the engine's board commands. The panel keeps no second copy of the tree: the rows are
//! [`mind_outline`]'s, the selection is the engine's, and the fold state is the document's.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{BoardItem, Document, NodeId};
use figcraft_engine::board::{
    mind_outline, outline_drop, outline_step, owner_of_text, pasted_topics, text_of, OutlineRow,
    OutlineStep,
};
use figcraft_engine::Session;
use gpui::{
    div, px, rgb, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement, IntoElement,
    Keystroke, Modifiers, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
};
use serde_json::{json, Value};

use crate::engine::layers::TextField;
use crate::theme;

// ---------------------------------------------------------------------------
// Layout constants
// ---------------------------------------------------------------------------

/// A row's height. figcraft's `mind_outline::ROW_H`.
pub const ROW_H: f32 = 28.0;
/// How far each level is indented. figcraft's `mind_outline::INDENT`.
pub const INDENT: f32 = 16.0;
/// The outline's inset from the panel's edges.
pub const PAD: f32 = 8.0;
/// The Outline header.
pub const HEADER_H: f32 = 32.0;
/// The strip under the last row a drag can be let go in: the end of the list.
pub const TAIL_H: f32 = 16.0;

// ---------------------------------------------------------------------------
// The model: rows, keys and the commands they run
// ---------------------------------------------------------------------------

/// The outline's first node: the selected node, or the node whose text is selected.
pub fn outline_root(doc: &Document, selection: &[NodeId]) -> Option<NodeId> {
    let first = selection.first().copied()?;
    Some(owner_of_text(doc, first).unwrap_or(first))
}

/// The rows of the outline for `selection`, empty when it isn't in a mind map.
pub fn outline_rows(doc: &Document, selection: &[NodeId]) -> Vec<OutlineRow> {
    outline_root(doc, selection)
        .map(|node| mind_outline(doc, node))
        .unwrap_or_default()
}

/// Whether row `i` has rows under it: its children, listed.
pub fn has_children(rows: &[OutlineRow], i: usize) -> bool {
    let Some(row) = rows.get(i) else {
        return false;
    };
    rows.get(i + 1).is_some_and(|next| next.depth > row.depth)
}

/// Whether `id`'s children are folded away in the document.
pub fn is_folded(doc: &Document, id: NodeId) -> bool {
    matches!(
        doc.node(id).and_then(|n| n.board.as_ref()),
        Some(BoardItem::MindNode { folded: true, .. })
    )
}

/// What a row's disclosure triangle shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disclosure {
    /// No triangle: a leaf.
    None,
    /// Open: the children are the rows under it.
    Open,
    /// Folded: the children are hidden.
    Folded,
}

/// The triangle row `i` shows: folded when the document says so, open when its children are
/// listed, none for a leaf.
pub fn disclosure(doc: &Document, rows: &[OutlineRow], i: usize) -> Disclosure {
    let Some(row) = rows.get(i) else {
        return Disclosure::None;
    };
    if is_folded(doc, row.id) {
        Disclosure::Folded
    } else if has_children(rows, i) {
        Disclosure::Open
    } else {
        Disclosure::None
    }
}

/// The gap a row let go over row `over` lands in: the rows above the pointer once the dragged
/// row is gone. figcraft's `if to < from { to } else { to + 1 }`.
pub fn drop_gap(from: usize, over: usize) -> usize {
    if over < from {
        over
    } else {
        over + 1
    }
}

/// Where row `from` lands when it is let go over row `over` (`rows.len()`: below the last row):
/// its new parent and its place among that parent's children (`None`: the end). `None` for a drop
/// that changes nothing, on or above the first node, or into its own rows.
pub fn drop_target(
    rows: &[OutlineRow],
    from: usize,
    over: usize,
) -> Option<(NodeId, Option<usize>)> {
    outline_drop(rows, from, drop_gap(from, over))
}

/// The relation a new topic takes from the depth of the row it is added beside: the first node
/// takes children, every other row takes siblings.
pub fn relation_for(depth: usize) -> &'static str {
    if depth == 0 {
        "child"
    } else {
        "sibling"
    }
}

/// What a key in an editing row does before the field sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutlineKey {
    /// Tab, Shift+Tab, Alt+Up, Alt+Down: move the row.
    Step(OutlineStep),
    /// Enter: add the next topic.
    Add,
}

/// The outline's own keys: Tab and Shift+Tab indent and outdent, Alt+Up and Alt+Down reorder,
/// plain Enter adds the next topic. `None` is the field's.
pub fn outline_key(key: &str, modifiers: Modifiers) -> Option<OutlineKey> {
    match key {
        // Tab with a chord modifier belongs to the system or the editor, not the field.
        "tab" if modifiers.alt || modifiers.control || modifiers.platform => None,
        "tab" if modifiers.shift => Some(OutlineKey::Step(OutlineStep::Out)),
        "tab" => Some(OutlineKey::Step(OutlineStep::In)),
        "up" if modifiers.alt => Some(OutlineKey::Step(OutlineStep::Up)),
        "down" if modifiers.alt => Some(OutlineKey::Step(OutlineStep::Down)),
        "enter"
            if !modifiers.shift && !modifiers.alt && !modifiers.control && !modifiers.platform =>
        {
            Some(OutlineKey::Add)
        }
        _ => None,
    }
}

/// Whether pasted `text` is a list of topics rather than one line: two topics or more.
pub fn pasted_list(text: &str) -> bool {
    pasted_topics(text).is_some()
}

/// `board.mindMapAdd` of a topic beside `node`.
pub fn add_params(node: NodeId, relation: &str) -> Value {
    json!({"id": node, "relation": relation})
}

/// `board.mindMapMove` of `node` to `(parent, index)` (no index: the end).
pub fn move_params(node: NodeId, (parent, index): (NodeId, Option<usize>)) -> Value {
    let mut params = json!({"id": node, "parent": parent});
    if let Some(index) = index {
        params["index"] = json!(index);
    }
    params
}

/// `board.mindMapPaste` of a pasted list beside `node`.
pub fn paste_params(node: NodeId, relation: &str, text: &str) -> Value {
    json!({"id": node, "relation": relation, "text": text})
}

/// `board.mindMapFold`: flip `node`'s fold.
pub fn fold_params(node: NodeId) -> Value {
    json!({"id": node})
}

/// `text` split at `caret` characters in, for drawing the caret between the halves.
pub fn split_at_char(text: &str, caret: usize) -> (&str, &str) {
    let at = text
        .char_indices()
        .nth(caret)
        .map(|(byte, _)| byte)
        .unwrap_or(text.len());
    text.split_at(at)
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

/// The Outline section: the selected mind map's rows, their editing and their reordering.
///
/// The engine is held as `Rc<RefCell<Session>>`, the same handle the Layers panel and the canvas
/// share, so one editor has one session. Every borrow is statement-scoped: read the value out,
/// drop the borrow, then act.
pub struct MindOutlinePanel {
    session: Rc<RefCell<Session>>,
    focus: FocusHandle,
    /// The row being edited, and its buffer.
    editing: Option<NodeId>,
    field: Option<TextField>,
    /// A row that takes the keyboard once it is drawn: a topic just added.
    pending: Option<NodeId>,
    /// The row a grip drag started on.
    drag: Option<usize>,
    /// The rows of the last frame, so a pointer handler maps a release back to a row without
    /// walking the map again.
    rows: Vec<OutlineRow>,
    /// The keystroke observer: a key whose binding was answered never reaches the key-down
    /// listeners, but it does reach this. Held for its `Drop`.
    _observer: Subscription,
}

impl MindOutlinePanel {
    /// A panel over a session handle something else owns.
    pub fn new(session: Rc<RefCell<Session>>, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        // THE PANEL ANSWERS THE KEY, AND THE SHORTCUT MUST NOT RUN.
        //
        // GPUI dispatches a key binding before any key-down handler runs, and an answered
        // action stops the key there: Enter (`select.children`), Tab (`select.next`), Shift+Tab
        // (`select.previous`), Escape (`select.none`), Delete (`edit.delete`) and Cmd+V
        // (`edit.paste`) would act on the canvas instead of the row being edited. The panel's
        // action listener answers those bindings first -- it is deeper in the tree than the
        // shell's -- and this observer then hands the key to the panel, because a key whose
        // binding was answered never reaches the key-down listeners.
        let observer = {
            let focus = focus.clone();
            cx.observe_keystrokes(move |panel, event, window, cx| {
                if !focus.is_focused(window) || panel.editing.is_none() {
                    return;
                }
                panel.handle_key(&event.keystroke, cx);
            })
        };
        Self {
            session,
            focus,
            editing: None,
            field: None,
            pending: None,
            drag: None,
            rows: Vec::new(),
            _observer: observer,
        }
    }

    /// The session handle the panel reads and acts through.
    pub fn session(&self) -> Rc<RefCell<Session>> {
        Rc::clone(&self.session)
    }

    /// The panel's keyboard focus handle.
    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Run an engine command. The only way this panel changes the document.
    fn run(&mut self, id: &str, params: Value) -> bool {
        self.session.borrow_mut().execute(id, &params).is_ok()
    }

    /// The active document, cloned so it can be read without holding the session borrowed.
    fn doc_arc(&self) -> Option<Arc<Document>> {
        self.session.borrow().ds().ok().map(|ds| ds.doc.clone())
    }

    /// `board.mindMapAdd` from `node` as `relation`; the new row takes the keyboard when shown.
    fn add(&mut self, node: NodeId, relation: &str) {
        let made = self
            .session
            .borrow_mut()
            .execute("board.mindMapAdd", &add_params(node, relation))
            .ok();
        if let Some(new) = made.as_ref().and_then(|value| value["id"].as_u64()) {
            self.pending = Some(NodeId(new));
        }
    }

    /// `board.mindMapMove` of `node` to `(parent, index)` (no index: the end).
    fn move_to(&mut self, node: NodeId, target: (NodeId, Option<usize>)) {
        self.run("board.mindMapMove", move_params(node, target));
    }

    /// Write the editing row's text back to its label (`text.set`), keeping the row edited.
    fn commit_text(&mut self) {
        let Some(id) = self.editing else {
            return;
        };
        let Some(text) = self.field.as_ref().map(|field| field.text.clone()) else {
            return;
        };
        let Some(doc) = self.doc_arc() else {
            return;
        };
        if let Some(label) = text_of(&doc, id) {
            self.run("text.set", json!({"id": label, "characters": text}));
        }
    }

    /// Open row `id` for editing over `text`, committing whatever was edited before it.
    fn start_edit(&mut self, id: NodeId, text: &str) {
        if self.editing == Some(id) {
            return;
        }
        self.stop_edit();
        self.editing = Some(id);
        self.field = Some(TextField::new(text, false));
    }

    /// Commit the editing row and let the keyboard go.
    fn stop_edit(&mut self) {
        self.commit_text();
        self.editing = None;
        self.field = None;
    }

    /// Paste `text` into the editing row: a list becomes the next topics, one line becomes text.
    fn paste(&mut self, text: &str, node: NodeId, depth: usize) {
        if pasted_list(text) {
            let relation = relation_for(depth);
            self.run("board.mindMapPaste", paste_params(node, relation, text));
            // The new topics are selected; the row lets go of the keyboard so they stay so.
            self.stop_edit();
        } else if let Some(field) = self.field.as_mut() {
            for c in text.chars().filter(|c| !matches!(c, '\n' | '\r')) {
                field.insert(c);
            }
        }
    }

    /// What the panel does with one keystroke while a row is edited.
    fn handle_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(editing) = self.editing else {
            return false;
        };
        let rows = self.rows.clone();
        let Some(i) = rows.iter().position(|row| row.id == editing) else {
            return false;
        };
        let depth = rows.get(i).map_or(0, |row| row.depth);

        // The outline's own keys first: they are the row's, not the field's.
        if let Some(action) = outline_key(&ks.key, ks.modifiers) {
            match action {
                OutlineKey::Step(step) => {
                    self.commit_text();
                    if let Some(target) = outline_step(&rows, i, step) {
                        self.move_to(editing, target);
                    }
                }
                OutlineKey::Add => {
                    self.commit_text();
                    self.stop_edit();
                    self.add(editing, relation_for(depth));
                }
            }
            cx.notify();
            return true;
        }

        let chord = ks.modifiers.control || ks.modifiers.platform;
        let handled = match ks.key.as_str() {
            "escape" => {
                self.stop_edit();
                true
            }
            "v" if chord => {
                if let Some(text) = read_clipboard(cx) {
                    self.paste(&text, editing, depth);
                }
                true
            }
            "backspace" | "delete" | "left" | "right" | "home" | "end" => {
                if let Some(field) = self.field.as_mut() {
                    match ks.key.as_str() {
                        "backspace" => field.backspace(),
                        "delete" => field.delete(),
                        "left" => field.move_caret(-1),
                        "right" => field.move_caret(1),
                        "home" => field.home(),
                        _ => field.end(),
                    }
                }
                true
            }
            _ if !chord && !ks.modifiers.alt => {
                if let (Some(text), Some(field)) = (ks.key_char.as_deref(), self.field.as_mut()) {
                    for c in text.chars() {
                        field.insert(c);
                    }
                }
                true
            }
            _ => false,
        };
        if handled {
            cx.notify();
        }
        handled
    }

    /// Whether a command is the panel's while a row is edited, and so must not reach the editor.
    ///
    /// The answer is by command rather than by key, because that is what the engine's keymap
    /// dispatches. The outline's keys are claimed by id, and the character commands -- the ones
    /// bound to a bare key -- are the letters a field would rather have as text.
    fn owns_command(&self, id: &str) -> bool {
        if self.editing.is_none() {
            return false;
        }
        matches!(
            id,
            "select.children"
                | "select.next"
                | "select.previous"
                | "select.none"
                | "edit.paste"
                | "edit.delete"
        ) || is_character_command(id)
    }
}

/// What a clipboard read gives the editing row: its text, if the clipboard holds a string.
fn read_clipboard(cx: &mut Context<MindOutlinePanel>) -> Option<String> {
    let item = cx.read_from_clipboard()?;
    item.entries.into_iter().find_map(|entry| match entry {
        gpui::ClipboardEntry::String(string) => Some(string.text),
        _ => None,
    })
}

/// Whether a command is one of the editor's CHARACTER commands.
///
/// The engine's keymap binds letters as tool shortcuts and digits as camera commands, and a
/// character typed into a field is a character and not a shortcut. The engine's own table is
/// where it says so: a command with a chord that is one bare key is a character command.
fn is_character_command(id: &str) -> bool {
    let platform = figcraft_engine::keymap::Platform::current();
    figcraft_engine::keymap::KEYS
        .iter()
        .filter(|binding| binding.id == id)
        .any(|binding| {
            binding
                .keys(platform)
                .iter()
                .any(|spec| is_character_chord(spec))
        })
}

/// Whether a chord is one character: one key, and nothing but the shift.
fn is_character_chord(spec: &str) -> bool {
    let Some((mods, key)) = figcraft_engine::keymap::parse(spec) else {
        return false;
    };
    !mods.alt && !mods.cmd && !mods.ctrl && key.chars().count() == 1
}

impl MindOutlinePanel {
    /// One row: its disclosure triangle, its text (with the caret while edited), and its grip.
    fn render_row(
        &mut self,
        i: usize,
        row: &OutlineRow,
        rows: &[OutlineRow],
        doc: &Document,
        selection: &[NodeId],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = row.id;
        let depth = row.depth;
        let selected = selection.contains(&id);
        let editing = self.editing == Some(id);
        let text = if editing {
            match self.field.as_ref() {
                Some(field) => {
                    let (before, after) = split_at_char(&field.text, field.caret);
                    format!("{before}\u{258f}{after}")
                }
                None => row.text.clone(),
            }
        } else {
            row.text.clone()
        };

        let triangle: AnyElement = match disclosure(doc, rows, i) {
            Disclosure::None => div().w(px(14.0)).into_any_element(),
            shown => {
                let glyph = if shown == Disclosure::Folded {
                    "\u{25b8}"
                } else {
                    "\u{25be}"
                };
                div()
                    .id(SharedString::from(format!("mind-outline-fold-{i}")))
                    .w(px(14.0))
                    .h(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.0))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _e, _w, cx| {
                            cx.stop_propagation();
                            this.run("board.mindMapFold", fold_params(id));
                            cx.notify();
                        }),
                    )
                    .child(glyph)
                    .into_any_element()
            }
        };

        let grip = div()
            .id(SharedString::from(format!("mind-outline-grip-{i}")))
            .w(px(16.0))
            .h(px(ROW_H))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    cx.stop_propagation();
                    this.drag = Some(i);
                    cx.notify();
                }),
            )
            .child("\u{283f}");

        let row_text = row.text.clone();
        let mut el = div()
            .id(SharedString::from(format!("mind-outline-row-{i}")))
            .h(px(ROW_H))
            .w_full()
            .flex()
            .items_center()
            .pl(px(PAD + depth as f32 * INDENT))
            .pr(px(PAD))
            .rounded(px(5.0))
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _e, window, cx| {
                    this.focus.focus(window, cx);
                    this.start_edit(id, &row_text);
                    let selected = this.session.borrow().selection().as_slice() == [id];
                    if !selected {
                        this.run("select.set", json!({"ids": [id]}));
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _e, _w, cx| {
                    let Some(from) = this.drag.take() else {
                        return;
                    };
                    let rows = this.rows.clone();
                    if let Some(target) = drop_target(&rows, from, i) {
                        if let Some(row) = rows.get(from) {
                            this.move_to(row.id, target);
                        }
                    }
                    cx.notify();
                }),
            )
            .child(triangle)
            .child(div().flex_1().min_w_0().truncate().text_sm().child(text))
            .child(grip);
        if selected {
            el = el.bg(rgb(theme::tokens_now().selected_row));
        }
        el.into_any_element()
    }
}

impl Render for MindOutlinePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(doc) = self.doc_arc() else {
            return div().into_any_element();
        };
        let selection = self.session.borrow().selection();
        let rows = outline_rows(&doc, &selection);
        if rows.is_empty() {
            self.rows.clear();
            return div().into_any_element();
        }

        // A row that was just added takes the keyboard when it is first shown.
        if let Some(pending) = self.pending.take() {
            if let Some(row) = rows.iter().find(|row| row.id == pending) {
                self.start_edit(row.id, &row.text);
                self.focus.focus(window, cx);
            }
        }
        // A row that left the outline cannot stay edited.
        if let Some(id) = self.editing {
            if !rows.iter().any(|row| row.id == id) {
                self.stop_edit();
            }
        }
        self.rows = rows.clone();

        let root = rows[0].id;
        let header = div()
            .h(px(HEADER_H))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .pl(px(16.0))
            .pr(px(8.0))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Outline"),
            )
            .child(
                div()
                    .id("mind-outline-add")
                    // A test looks the outline up by this. A no-op in a release build.
                    .debug_selector(|| "mind-outline-add".to_owned())
                    .w(px(24.0))
                    .h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .on_click(cx.listener(move |this, _e, _w, cx| {
                        this.add(root, "child");
                        cx.notify();
                    }))
                    .child("+"),
            );

        let mut list = div()
            .id("mind-outline-list")
            .flex_col()
            .w_full()
            .overflow_y_scroll();
        for (i, row) in rows.iter().enumerate() {
            list = list.child(self.render_row(i, row, &rows, &doc, &selection, cx));
        }
        list = list.child(
            div()
                .id("mind-outline-tail")
                .h(px(TAIL_H))
                .w_full()
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _e, _w, cx| {
                        let Some(from) = this.drag.take() else {
                            return;
                        };
                        let rows = this.rows.clone();
                        if let Some(target) = drop_target(&rows, from, rows.len()) {
                            if let Some(row) = rows.get(from) {
                                this.move_to(row.id, target);
                            }
                        }
                        cx.notify();
                    }),
                ),
        );

        div()
            .id("mind-outline-panel")
            .flex()
            .flex_col()
            .w_full()
            .bg(rgb(theme::tokens_now().panel))
            .text_color(rgb(theme::tokens_now().text))
            .track_focus(&self.focus)
            .on_action({
                // THE PANEL'S OWN ANSWER TO THE ENGINE'S COMMANDS, asked before the shell's.
                let panel = cx.entity().downgrade();
                move |action: &crate::engine::keymap::RunCommand, window, cx| {
                    let Some(panel) = panel.upgrade() else {
                        return;
                    };
                    let owns = {
                        let panel = panel.read(cx);
                        panel.focus.is_focused(window) && panel.owns_command(&action.id)
                    };
                    if owns {
                        cx.stop_propagation();
                    }
                }
            })
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e, _w, _cx| {
                    this.drag = None;
                }),
            )
            .child(header)
            .child(list)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map's outline: the first node, two children, a grandchild, a deeper child and one more.
    ///
    /// ```text
    /// 0 root
    /// 1   a
    /// 2     a1
    /// 3     a2
    /// 4   b
    /// 5   c
    /// ```
    fn rows() -> Vec<OutlineRow> {
        [(0u64, 0usize), (1, 1), (2, 2), (3, 2), (4, 1), (5, 1)]
            .into_iter()
            .map(|(id, depth)| OutlineRow {
                id: NodeId(id),
                depth,
                text: format!("n{id}"),
            })
            .collect()
    }

    fn mods(shift: bool, alt: bool, platform: bool) -> Modifiers {
        Modifiers {
            shift,
            alt,
            platform,
            ..Modifiers::default()
        }
    }

    #[test]
    fn the_first_node_takes_children_and_the_rest_siblings() {
        assert_eq!(relation_for(0), "child");
        assert_eq!(relation_for(1), "sibling");
        assert_eq!(relation_for(9), "sibling");
    }

    #[test]
    fn tab_indents_and_alt_arrows_reorder() {
        let plain = mods(false, false, false);
        assert_eq!(
            outline_key("tab", plain),
            Some(OutlineKey::Step(OutlineStep::In))
        );
        assert_eq!(
            outline_key("tab", mods(true, false, false)),
            Some(OutlineKey::Step(OutlineStep::Out))
        );
        assert_eq!(
            outline_key("up", mods(false, true, false)),
            Some(OutlineKey::Step(OutlineStep::Up))
        );
        assert_eq!(
            outline_key("down", mods(false, true, false)),
            Some(OutlineKey::Step(OutlineStep::Down))
        );
        assert_eq!(outline_key("enter", plain), Some(OutlineKey::Add));
    }

    #[test]
    fn chords_and_letters_are_the_fields() {
        assert_eq!(outline_key("enter", mods(false, false, true)), None);
        assert_eq!(outline_key("up", mods(false, false, false)), None);
        assert_eq!(outline_key("a", mods(false, false, false)), None);
        assert_eq!(outline_key("tab", mods(false, true, false)), None);
    }

    #[test]
    fn a_row_has_children_when_the_next_row_is_deeper() {
        let rows = rows();
        assert!(has_children(&rows, 0));
        assert!(has_children(&rows, 1));
        assert!(!has_children(&rows, 2));
        assert!(!has_children(&rows, 3));
        assert!(!has_children(&rows, 4));
        assert!(!has_children(&rows, 5));
        assert!(!has_children(&rows, 6));
    }

    #[test]
    fn a_drop_over_a_later_row_lands_after_it() {
        let rows = rows();
        // `b` (4) let go over `c` (5): after `c`, the third child.
        assert_eq!(drop_target(&rows, 4, 5), Some((NodeId(0), Some(2))));
        // `a` (1) let go over `b` (4): just above `b`, the second child.
        assert_eq!(drop_target(&rows, 1, 4), Some((NodeId(0), Some(1))));
    }

    #[test]
    fn a_drop_on_itself_or_into_its_own_rows_changes_nothing() {
        let rows = rows();
        assert_eq!(drop_target(&rows, 4, 4), None);
        assert_eq!(drop_target(&rows, 1, 2), None);
        assert_eq!(drop_target(&rows, 2, 2), None);
        assert_eq!(drop_target(&rows, 4, 0), None);
    }

    #[test]
    fn the_caret_splits_on_characters_not_bytes() {
        assert_eq!(split_at_char("héllo", 2), ("hé", "llo"));
        assert_eq!(split_at_char("", 0), ("", ""));
        assert_eq!(split_at_char("ab", 9), ("ab", ""));
    }

    #[test]
    fn a_pasted_list_is_more_than_one_topic() {
        assert!(pasted_list("Design\nBuild\nShip"));
        assert!(pasted_list("- Design\n  - Build"));
        assert!(!pasted_list("one line"));
        assert!(!pasted_list(""));
    }

    #[test]
    fn the_command_params_are_the_engines() {
        assert_eq!(
            add_params(NodeId(7), "child"),
            json!({"id": 7, "relation": "child"})
        );
        assert_eq!(
            move_params(NodeId(3), (NodeId(1), Some(2))),
            json!({"id": 3, "parent": 1, "index": 2})
        );
        assert_eq!(
            move_params(NodeId(3), (NodeId(1), None)),
            json!({"id": 3, "parent": 1})
        );
        assert_eq!(
            paste_params(NodeId(3), "sibling", "A\nB"),
            json!({"id": 3, "relation": "sibling", "text": "A\nB"})
        );
        assert_eq!(fold_params(NodeId(3)), json!({"id": 3}));
    }
}
