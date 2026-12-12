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
use gpui::{div, prelude::*, px, rgb, Context, Div, FontWeight, MouseButton, SharedString};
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
    pub fn mark(self) -> &'static str {
        match self {
            Self::Design => "◻",
            Self::Board => "▦",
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
    pub fn mark(&self) -> &'static str {
        if self.branch {
            "⑂"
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
    pub fn begin_drag(&mut self, id: u64, from: usize) -> bool {
        self.drag = Some(TabDrag {
            tab: id,
            from,
            over: Some(from),
        });
        true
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

