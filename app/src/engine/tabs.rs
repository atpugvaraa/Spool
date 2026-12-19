//! The editor's tabs: the open documents, their order and their switching.
//!
//! Ported from figcraft's `ui-egui/src/tabs.rs`.
//!
//! # What this module owns
//!
//! 1. [`TabsModel`] -- the open tabs as the engine's session has them: id,
//!    title, kind, the active one, the unsaved mark and the order. Nothing is
//!    invented here: [`TabsModel::read`] copies the fields the strip draws.
//! 2. [`TabAction`] -- a click turned into the engine command it asks for
//!    (`doc.switch`, `file.close`, `file.moveTab`, `file.new`). A change made
//!    from the strip and a change made from the CLI are the same change.
//! 3. [`TabsState`] -- the strip's own state: the hovered tab, the tab being
//!    dragged, the one being renamed and whether the overflow list is open.
//! 4. [`tabs_strip`] -- the drawing: the active fill, the file mark, the
//!    unsaved dot, the close button, the new-tab button and the overflow list.
//!
//! # The engine owns the documents
//!
//! The strip never closes or reorders a tab itself: it returns a
//! [`TabCommand`] to its [`TabsHost`], which runs it through the engine. The
//! engine's close command is `file.close` (there is no `doc.close`); the
//! engine also decides which tab becomes active after a close, and
//! [`TabsModel::after_close`] mirrors that choice so the strip can keep the
//! active tab sensible.
//!
//! # Not ported
//!
//! The window chrome the reference shares the strip with (Home, the window
//! buttons, the notifications bell and theme toggle), presentation tabs,
//! detaching a tab into a new window, the tab context menu, live-session
//! marks and the upload bar, the open animation, and right-to-left layout.
//! The reference's shrink-before-overflow width math is replaced by GPUI's
//! flex shrink (down to [`MIN_TAB_WIDTH`]) plus a scrolling strip and an
//! overflow list, because an element's available width is not known while it
//! is built.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::Session;
use gpui::{div, prelude::*, px, rgb, Context, Div, MouseButton, SharedString};
use serde_json::{json, Value};

use crate::theme;

/// The strip's height, as the reference's `HEIGHT`.
pub const TAB_HEIGHT: f32 = 40.0;
/// The narrowest a tab shrinks to before the strip scrolls.
pub const MIN_TAB_WIDTH: f32 = 96.0;
/// The widest a tab grows to.
pub const MAX_TAB_WIDTH: f32 = 220.0;
/// The size of the new-tab and overflow buttons.
const BAR_BUTTON: f32 = 32.0;
/// The size of a tab's close cross.
const CLOSE_ICON: f32 = 24.0;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// What a tab shows: a design file or a board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Design,
    Board,
}

impl TabKind {
    /// The mark drawn before the name, standing in for the reference's icon.
    pub fn mark(self) -> crate::engine::icons::Icon {
        match self {
            Self::Design => crate::engine::icons::Icon::PenNib,
            Self::Board => crate::engine::icons::Icon::Board,
        }
    }
}

/// One open tab, as the strip draws it.
///
/// A copy of the engine's [`DocState`](figcraft_engine::DocState) fields the
/// strip needs: the document itself stays in the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    /// The document's session uid.
    pub id: u64,
    /// The file's name.
    pub title: String,
    pub kind: TabKind,
    /// The tab in front.
    pub active: bool,
    /// The file has unsaved changes.
    pub dirty: bool,
    /// The tab shows a branch of another file.
    pub branch: bool,
}

impl Tab {
    /// The mark before the name: a branch glyph for a branch tab, else the
    /// file kind's.
    pub fn mark(&self) -> crate::engine::icons::Icon {
        if self.branch {
            crate::engine::icons::Icon::Branch
        } else {
            self.kind.mark()
        }
    }

    /// The unsaved-changes mark after the name: the reference's dot.
    pub fn dirty_mark(&self) -> &'static str {
        if self.dirty {
            "•"
        } else {
            ""
        }
    }
}

/// How wide a tab wants to be: its name, the unsaved dot and the close
/// button, shrunk or grown into the reference's bounds.
pub fn preferred_width(tab: &Tab) -> f32 {
    let name = tab.title.chars().count() as f32 * 7.2;
    let dot = if tab.dirty { 12.0 } else { 0.0 };
    (name + 64.0 + dot).clamp(MIN_TAB_WIDTH, MAX_TAB_WIDTH)
}

/// The open tabs, in the engine's order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabsModel {
    pub tabs: Vec<Tab>,
}

impl TabsModel {
    /// Read the tabs from the engine's session.
    pub fn read(session: &Session) -> Self {
        let tabs = session
            .docs
            .iter()
            .enumerate()
            .map(|(index, doc)| Tab {
                id: doc.uid,
                title: doc.doc.name.clone(),
                kind: if doc.doc.kind.is_design() {
                    TabKind::Design
                } else {
                    TabKind::Board
                },
                active: index == session.active,
                dirty: doc.is_dirty(),
                branch: doc.branch_of.is_some(),
            })
            .collect();
        Self { tabs }
    }

    pub fn len(&self) -> usize {
        self.tabs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    /// The tab in front, if any.
    pub fn active(&self) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.active)
    }

    /// The position of the tab in front, if any.
    pub fn active_index(&self) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.active)
    }

    /// The tab with the document's session uid `id`.
    pub fn tab(&self, id: u64) -> Option<&Tab> {
        self.tabs.iter().find(|tab| tab.id == id)
    }

    /// The position of the tab with uid `id`.
    pub fn position(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }

    /// The index that should be in front after tab `index` closes, when the
    /// engine keeps the active tab sensible:
    ///
    /// - closing the active tab activates the tab that takes its place (the
    ///   next one, or the previous one when it was last);
    /// - closing a tab before the active one moves it down one;
    /// - closing one after it leaves it where it is;
    /// - closing the last tab leaves none.
    pub fn after_close(&self, index: usize) -> Option<usize> {
        if index >= self.tabs.len() {
            return None;
        }
        let active = self.active_index()?;
        let remaining = self.tabs.len() - 1;
        if remaining == 0 {
            return None;
        }
        if index < active {
            Some(active - 1)
        } else if index > active {
            Some(active)
        } else {
            Some(index.min(remaining - 1))
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// An engine command the strip asks its host to run.
#[derive(Clone, Debug, PartialEq)]
pub struct TabCommand {
    /// The engine's command id.
    pub id: &'static str,
    /// The engine's parameters, in the engine's own spelling.
    pub params: Value,
}

impl TabCommand {
    pub fn new(id: &'static str, params: Value) -> Self {
        Self { id, params }
    }
}

/// What a click on the strip can ask for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabAction {
    /// Bring the tab at this index to the front.
    Switch(usize),
    /// Close the tab at this index, asking first when it has unsaved changes.
    Close(usize),
    /// Close the tab at this index, dropping its unsaved changes.
    Discard(usize),
    /// Move the tab at `from` to `to`.
    Reorder { from: usize, to: usize },
    /// Open a new design file.
    New,
}

impl TabAction {
    /// The engine command this action asks for.
    pub fn command(&self) -> TabCommand {
        match self {
            Self::Switch(index) => TabCommand::new("doc.switch", json!({ "index": index })),
            Self::Close(index) => TabCommand::new("file.close", json!({ "index": index })),
            Self::Discard(index) => {
                TabCommand::new("file.close", json!({ "index": index, "force": true }))
            }
            Self::Reorder { from, to } => {
                TabCommand::new("file.moveTab", json!({ "from": from, "to": to }))
            }
            Self::New => TabCommand::new("file.new", json!({})),
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The strip's own state
// ═══════════════════════════════════════════════════════════════════════════

/// A tab being dragged: where it came from and which tab it is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabDrag {
    pub tab: u64,
    pub from: usize,
    pub over: Option<usize>,
}

/// A tab's name being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabRename {
    pub tab: u64,
    pub draft: String,
}

/// The strip's own state: a cell the surface hosting the strip owns, so the
/// hover, the drag, the rename and the overflow list survive repaints.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabsState {
    /// The tab under the pointer.
    pub hovered: Option<u64>,
    /// The tab being dragged, if any.
    pub drag: Option<TabDrag>,
    /// The tab being renamed, if any.
    pub rename: Option<TabRename>,
    /// The list of every open tab is open.
    pub overflow_open: bool,
}

impl TabsState {
    /// Note the tab under the pointer; whether that changed.
    pub fn hover(&mut self, id: u64) -> bool {
        if self.hovered == Some(id) {
            return false;
        }
        self.hovered = Some(id);
        true
    }

    /// Forget the tab under the pointer.
    pub fn clear_hover(&mut self) -> bool {
        self.hovered.take().is_some()
    }

    /// Start dragging the tab with uid `id` from position `from`.
    pub fn begin_drag(&mut self, id: u64, from: usize) {
        self.drag = Some(TabDrag {
            tab: id,
            from,
            over: Some(from),
        });
    }

    /// Note that a dragged tab is over position `index`; whether that changed.
    pub fn drag_over(&mut self, index: usize) -> bool {
        let Some(drag) = self.drag.as_mut() else {
            return false;
        };
        if drag.over == Some(index) {
            return false;
        }
        drag.over = Some(index);
        true
    }

    /// End a drag, returning the reorder it asks for when the tab landed on
    /// another position. A drag that did not move asks for nothing, so the
    /// caller may treat it as a click.
    pub fn finish_drag(&mut self) -> Option<TabAction> {
        let drag = self.drag.take()?;
        let to = drag.over.filter(|to| *to != drag.from);
        to.map(|to| TabAction::Reorder {
            from: drag.from,
            to,
        })
    }

    /// Give a drag up; whether there was one.
    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    /// Start renaming the tab with uid `id`, from its current title.
    pub fn begin_rename(&mut self, id: u64, title: &str) {
        self.rename = Some(TabRename {
            tab: id,
            draft: title.to_owned(),
        });
    }

    /// Add a character to the name being edited.
    pub fn rename_push(&mut self, ch: char) {
        if let Some(rename) = self.rename.as_mut() {
            rename.draft.push(ch);
        }
    }

    /// Remove the last character of the name being edited.
    pub fn rename_backspace(&mut self) {
        if let Some(rename) = self.rename.as_mut() {
            rename.draft.pop();
        }
    }

    /// The name being edited, if any.
    pub fn rename_text(&self) -> Option<&str> {
        self.rename.as_ref().map(|rename| rename.draft.as_str())
    }

    /// Give up editing and take the draft, if any.
    pub fn take_rename(&mut self) -> Option<TabRename> {
        self.rename.take()
    }

    /// Open or close the overflow list; whether it is now open.
    pub fn toggle_overflow(&mut self) -> bool {
        self.overflow_open = !self.overflow_open;
        self.overflow_open
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The host
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the tab strip must be able to do.
///
/// The strip draws and asks; the surface owns the engine and runs the command.
pub trait TabsHost: Sized + 'static {
    /// Run a command through the engine.
    fn run_tab_command(&mut self, command: TabCommand, cx: &mut Context<Self>);
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// The tab strip: one tab per open document, the new-tab button, the
/// overflow button and, when it is open, the list of every tab.
pub fn tabs_strip<T: TabsHost>(
    model: &TabsModel,
    state: &Rc<RefCell<TabsState>>,
    cx: &mut Context<T>,
) -> Div {
    let bar_state = Rc::clone(state);
    let mut bar = div()
        .id("tabs-bar")
        .debug_selector(|| "tabs-bar".to_owned())
        .flex()
        .items_center()
        .h(px(TAB_HEIGHT))
        .w_full()
        .overflow_x_scroll()
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |_host, _event, _window, cx| {
                // A press that ended outside a tab leaves no drag behind.
                if bar_state.borrow_mut().cancel_drag() {
                    cx.notify();
                }
            }),
        );
    for (index, tab) in model.tabs.iter().enumerate() {
        bar = bar.child(tab_element(tab, index, state, cx));
    }
    bar = bar.child(new_tab_button(cx));
    // ponytail: the reference shows the chevron only when the tabs overflow; the
    // strip does not measure itself, so it shows once they pass ~1000 pt.
    let wide: f32 = model.tabs.iter().map(preferred_width).sum();
    if wide > 1000.0 || state.borrow().overflow_open {
        bar = bar.child(overflow_button(state, cx));
    }

    let mut strip = div().flex().flex_col().w_full();
    strip = strip.child(bar);
    if state.borrow().overflow_open {
        strip = strip.child(overflow_list(model, state, cx));
    }
    strip
}

/// One document tab: its mark, its name, its unsaved dot and its close
/// button. A press that does not move switches; a drag that lands elsewhere
/// reorders; a middle click closes.
fn tab_element<T: TabsHost>(
    tab: &Tab,
    index: usize,
    state: &Rc<RefCell<TabsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let id = tab.id;
    let selector = format!("tab-{id}");
    let close_selector = format!("tab-close-{id}");
    let renaming = state
        .borrow()
        .rename
        .as_ref()
        .filter(|rename| rename.tab == id)
        .map(|rename| rename.draft.clone());
    let label = renaming.unwrap_or_else(|| tab.title.clone());
    let hovered = state.borrow().hovered == Some(id);
    // The reference's fills: the active tab, else the hovered one, else none.
    let background = if tab.active {
        Some(theme::tokens_now().tab_active)
    } else if hovered {
        Some(theme::tokens_now().hover)
    } else {
        None
    };
    let show_close = tab.active || hovered;
    let down_state = Rc::clone(state);
    let move_state = Rc::clone(state);
    let up_state = Rc::clone(state);
    let middle_state = Rc::clone(state);
    let close_state = Rc::clone(state);
    let mark = tab.mark();
    let dirty_mark = tab.dirty_mark();

    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex_none()
        .flex()
        .items_center()
        .h(px(TAB_HEIGHT))
        .w(px(preferred_width(tab)))
        .min_w(px(MIN_TAB_WIDTH))
        .max_w(px(MAX_TAB_WIDTH))
        .pl(px(7.0))
        .pr(px(6.0))
        .gap(px(5.0))
        .cursor_pointer()
        .when_some(background, |tab, fill| tab.bg(rgb(fill)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |_host, _event, _window, cx| {
                down_state.borrow_mut().begin_drag(id, index);
                cx.notify();
            }),
        )
        .on_mouse_move(cx.listener(move |_host, _event, _window, cx| {
            let changed = {
                let mut state = move_state.borrow_mut();
                let hovered = state.hover(id);
                let dragged = state.drag_over(index);
                hovered || dragged
            };
            if changed {
                cx.notify();
            }
        }))
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |host, _event, _window, cx| {
                let action = up_state
                    .borrow_mut()
                    .finish_drag()
                    .unwrap_or(TabAction::Switch(index));
                host.run_tab_command(action.command(), cx);
                cx.notify();
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |host, _event, _window, cx| {
                let action = middle_state.borrow_mut().cancel_drag();
                if action {
                    host.run_tab_command(TabAction::Close(index).command(), cx);
                }
            }),
        )
        .child(
            div()
                .debug_selector(move || format!("tab-mark-{id}"))
                .flex_none()
                .child(crate::engine::icons::icon(
                    mark,
                    20.0,
                    rgb(theme::ACCENT).into(),
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(label),
        )
        .child(
            div()
                .debug_selector(move || format!("tab-dirty-{id}"))
                .flex_none()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(dirty_mark),
        )
        .child(
            div()
                .id(SharedString::from(close_selector.clone()))
                .debug_selector(move || close_selector.clone())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(20.0))
                .rounded(px(4.0))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().pressed)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_host, _event, _window, cx| {
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|_host, _event, _window, cx| {
                        cx.stop_propagation();
                    }),
                )
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    cx.stop_propagation();
                    let action = close_state.borrow_mut().cancel_drag();
                    if action {
                        host.run_tab_command(TabAction::Close(index).command(), cx);
                    }
                }))
                .when(show_close, |close| {
                    close.child(crate::engine::icons::icon(
                        crate::engine::icons::Icon::Close,
                        CLOSE_ICON,
                        rgb(theme::tokens_now().icon_secondary).into(),
                    ))
                }),
        )
}

/// The new-tab button after the last tab.
fn new_tab_button<T: TabsHost>(cx: &mut Context<T>) -> impl IntoElement {
    div()
        .id("tab-new")
        .debug_selector(|| "tab-new".to_owned())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(BAR_BUTTON))
        .ml(px(6.0))
        .rounded(px(5.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(|host, _event, _window, cx| {
            host.run_tab_command(TabAction::New.command(), cx);
        }))
        .child(crate::engine::icons::icon(
            crate::engine::icons::Icon::Plus,
            20.0,
            rgb(theme::tokens_now().icon).into(),
        ))
}

/// The chevron that opens the list of every open tab.
fn overflow_button<T: TabsHost>(
    state: &Rc<RefCell<TabsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let open = state.borrow().overflow_open;
    let toggle_state = Rc::clone(state);
    let mut button = div()
        .id("tab-overflow")
        .debug_selector(|| "tab-overflow".to_owned())
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .size(px(BAR_BUTTON))
        .rounded_md()
        .text_sm()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            toggle_state.borrow_mut().toggle_overflow();
            cx.notify();
        }));
    if open {
        button = button.bg(rgb(theme::tokens_now().hover));
    }
    button.child("▾")
}

/// The list of every open tab, for the tabs the strip has scrolled past.
fn overflow_list<T: TabsHost>(
    model: &TabsModel,
    state: &Rc<RefCell<TabsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut list = div()
        .id("tab-overflow-list")
        .debug_selector(|| "tab-overflow-list".to_owned())
        .flex()
        .flex_col()
        .w_full()
        .max_h(px(400.0))
        .overflow_y_scroll()
        .bg(rgb(theme::tokens_now().bg))
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border));
    for (index, tab) in model.tabs.iter().enumerate() {
        let selector = format!("tab-overflow-{}", tab.id);
        let row_state = Rc::clone(state);
        let label = if tab.dirty {
            format!("{} •", tab.title)
        } else {
            tab.title.clone()
        };
        let check = if tab.active { "✓" } else { " " };
        list = list.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .flex()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .py(px(5.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    row_state.borrow_mut().overflow_open = false;
                    host.run_tab_command(TabAction::Switch(index).command(), cx);
                    cx.notify();
                }))
                .child(check)
                .child(label),
        );
    }
    list
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tab(id: u64, title: &str, active: bool, dirty: bool) -> Tab {
        Tab {
            id,
            title: title.to_owned(),
            kind: TabKind::Design,
            active,
            dirty,
            branch: false,
        }
    }

    fn model_of(tabs: Vec<Tab>) -> TabsModel {
        TabsModel { tabs }
    }

    #[test]
    fn the_model_keeps_the_engines_order_and_marks_the_active_tab() {
        let model = model_of(vec![
            tab(3, "C", false, false),
            tab(1, "A", true, false),
            tab(2, "B", false, true),
        ]);
        let titles: Vec<&str> = model.tabs.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["C", "A", "B"]);
        assert_eq!(model.len(), 3);
        assert!(!model.is_empty());
        assert_eq!(model.active().map(|t| t.id), Some(1));
        assert_eq!(model.active_index(), Some(1));
        assert_eq!(model.position(2), Some(2));
        assert_eq!(model.tab(3).map(|t| t.title.as_str()), Some("C"));
        assert!(model.tab(9).is_none());
    }

    #[test]
    fn the_dirty_mark_and_width_follow_the_unsaved_changes() {
        let clean = tab(1, "Ten letters", true, false);
        let dirty = tab(1, "Ten letters", true, true);
        assert_eq!(clean.dirty_mark(), "");
        assert_eq!(dirty.dirty_mark(), "•");
        assert!(preferred_width(&dirty) > preferred_width(&clean));
        assert!(preferred_width(&clean) >= MIN_TAB_WIDTH);
        let long = tab(2, &"x".repeat(200), false, false);
        assert_eq!(preferred_width(&long), MAX_TAB_WIDTH);
    }

    #[test]
    fn every_action_builds_the_engines_own_command_and_params() {
        let switch = TabAction::Switch(2).command();
        assert_eq!(switch.id, "doc.switch");
        assert_eq!(switch.params, json!({ "index": 2 }));

        let close = TabAction::Close(1).command();
        assert_eq!(close.id, "file.close");
        assert_eq!(close.params, json!({ "index": 1 }));

        let discard = TabAction::Discard(1).command();
        assert_eq!(discard.id, "file.close");
        assert_eq!(discard.params, json!({ "index": 1, "force": true }));

        let reorder = TabAction::Reorder { from: 0, to: 2 }.command();
        assert_eq!(reorder.id, "file.moveTab");
        assert_eq!(reorder.params, json!({ "from": 0, "to": 2 }));

        let new = TabAction::New.command();
        assert_eq!(new.id, "file.new");
        assert_eq!(new.params, json!({}));
    }

    #[test]
    fn closing_a_tab_leaves_a_sensible_active_tab() {
        let model = model_of(vec![
            tab(1, "A", false, false),
            tab(2, "B", true, false),
            tab(3, "C", false, false),
            tab(4, "D", false, false),
        ]);
        // The active tab closes: the next one takes its place.
        assert_eq!(model.after_close(1), Some(1));
        // A tab before it closes: it moves down one.
        assert_eq!(model.after_close(0), Some(0));
        // A tab after it closes: it stays.
        assert_eq!(model.after_close(3), Some(1));
        // A position that is not a tab asks for nothing.
        assert_eq!(model.after_close(9), None);

        let last_active = model_of(vec![tab(1, "A", false, false), tab(2, "B", true, false)]);
        assert_eq!(last_active.after_close(1), Some(0));

        let only = model_of(vec![tab(1, "A", true, false)]);
        assert_eq!(only.after_close(0), None);
    }

    #[test]
    fn a_drag_that_lands_elsewhere_asks_for_a_reorder_and_a_click_does_not() {
        let mut state = TabsState::default();
        state.begin_drag(5, 1);
        assert_eq!(
            state.drag,
            Some(TabDrag {
                tab: 5,
                from: 1,
                over: Some(1)
            })
        );
        assert!(state.drag_over(3));
        assert!(!state.drag_over(3));
        assert_eq!(
            state.finish_drag(),
            Some(TabAction::Reorder { from: 1, to: 3 })
        );
        assert_eq!(state.finish_drag(), None);

        state.begin_drag(5, 1);
        state.drag_over(1);
        assert_eq!(state.finish_drag(), None);
        assert!(!state.cancel_drag());
    }

    #[test]
    fn the_hover_and_the_rename_are_the_strips_own_state() {
        let mut state = TabsState::default();
        assert!(state.hover(9));
        assert!(!state.hover(9));
        assert!(state.clear_hover());
        assert!(!state.clear_hover());

        state.begin_rename(7, "Alpha");
        assert_eq!(state.rename_text(), Some("Alpha"));
        state.rename_push('!');
        assert_eq!(state.rename_text(), Some("Alpha!"));
        state.rename_backspace();
        assert_eq!(
            state.take_rename(),
            Some(TabRename {
                tab: 7,
                draft: "Alpha".to_owned()
            })
        );
        assert_eq!(state.rename_text(), None);

        assert!(state.toggle_overflow());
        assert!(!state.toggle_overflow());
    }
}
