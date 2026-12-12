//! The menu panel: the Inspector's section and property menus.
//!
//! Ported from figcraft's `ui-egui/src/panels/right/menu.rs`. That module is the right
//! panel's menu toolkit: popup placement, rows with checks and shortcuts, separators,
//! submenus and the blend-mode menu. GPUI has no popup-menu widget, so this module is the
//! whole popup: a [`Menu`] is the rows as data, [`MenuState`] is which menu is open, where
//! it is anchored and which row is hovered, and [`menu_popup`] draws it.
//!
//! Everything the Inspector decides is in the model, so the rules are testable without a
//! window:
//!
//! - one [`MenuCommand`] per row, so a row can never run two things or none;
//! - [`Check`] is the check column: a mark, a blank that lines up with it, or none;
//! - a row is [`MenuItem::enabled`] or not: a disabled row draws muted and runs nothing;
//! - [`place`] keeps the popup inside the window, below the anchor or above it when there
//!   is no room, which is the one bit of layout that has to happen before GPUI lays out.
//!
//! Not ported from the reference: its egui popup memory and scroll fitting, the
//! accessibility tree, keyboard focus (Shift+F10, the arrow keys, Enter), RTL mirroring,
//! and the icon column (Spool has no icon set for these menus yet).

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::color::BlendMode;
use gpui::SharedString;
use serde_json::Value;

/// The smallest width a popup menu is measured in (see [`Menu::size`]).
pub const MENU_MIN_W: f32 = 48.0;

/// A menu row's inset either side.
pub const MENU_PAD: f32 = 8.0;

/// The gap between a row's label and the shortcut or chevron at its end.
pub const MENU_GAP: f32 = 24.0;

/// The width of a check column: the mark, or nothing, so labels line up.
pub const CHECK_COL: f32 = 14.0;

/// The height of one menu row.
pub const MENU_ROW_H: f32 = 26.0;

/// The inset of the popup's rows from its own edge.
pub const MENU_INSET: f32 = 4.0;

/// The height a separator takes, line and margins.
pub const SEPARATOR_H: f32 = 9.0;

/// The gap between the anchor and the popup.
pub const MENU_OFFSET: f32 = 2.0;

/// The gap a menu keeps from the window's edges.
pub const MENU_WINDOW_GAP: f32 = 8.0;

/// The label size, in px.
pub const LABEL_PX: f32 = 11.5;

/// The shortcut size, in px.
pub const SHORTCUT_PX: f32 = 11.0;

/// The chevron a submenu row ends with.
const CHEVRON: &str = "›";

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// A rectangle in the Inspector's coordinate space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// A zero-size anchor at a point, for a context menu opened at the pointer.
    pub const fn at(x: f32, y: f32) -> Self {
        Self::new(x, y, 0.0, 0.0)
    }

    pub fn max_x(self) -> f32 {
        self.x + self.width
    }

    pub fn max_y(self) -> f32 {
        self.y + self.height
    }
}

/// A width and a height.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The one command a menu row runs.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuCommand {
    /// The command id, as the engine or the shell knows it.
    pub id: SharedString,
    /// The command's parameters.
    pub params: Value,
}

impl MenuCommand {
    pub fn new(id: impl Into<SharedString>, params: Value) -> Self {
        Self {
            id: id.into(),
            params,
        }
    }

    /// A command with no parameters.
    pub fn bare(id: impl Into<SharedString>) -> Self {
        Self::new(id, Value::Object(Default::default()))
    }
}

/// A menu row's check column.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Check {
    /// No check column: the label starts at the row's inset.
    #[default]
    None,
    /// A check column with no mark, so the label lines up with the checked rows.
    Blank,
    /// A check column with a mark.
    Mark,
}

impl Check {
    /// Whether the row has a check column at all.
    pub fn column(self) -> bool {
        !matches!(self, Check::None)
    }

    /// Whether the column holds a mark.
    pub fn mark(self) -> bool {
        matches!(self, Check::Mark)
    }
}

/// One row of a menu that runs a command.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: SharedString,
    /// The key shown at the row's end, already formatted for the platform.
    pub shortcut: Option<SharedString>,
    pub check: Check,
    /// A disabled row draws muted and runs nothing.
    pub enabled: bool,
    pub command: MenuCommand,
    /// The blend mode this row previews on the canvas while hovered, if any.
    pub preview: Option<BlendMode>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>, command: MenuCommand) -> Self {
        Self {
            label: label.into(),
            shortcut: None,
            check: Check::None,
            enabled: true,
            command,
            preview: None,
        }
    }
}

/// A row of a menu: an item, a separator, or a submenu.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
    Submenu {
        label: SharedString,
        items: Vec<MenuEntry>,
    },
}

/// A popup menu's rows, as data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Menu {
    entries: Vec<MenuEntry>,
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[MenuEntry] {
        &self.entries
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn push(&mut self, entry: MenuEntry) {
        self.entries.push(entry);
    }

    /// Add an item with no shortcut and no check column.
    pub fn item(mut self, label: impl Into<SharedString>, command: MenuCommand) -> Self {
        self.push(MenuEntry::Item(MenuItem::new(label, command)));
        self
    }

    /// Add an item with a shortcut (`""` for none).
    pub fn item_with_shortcut(
        mut self,
        label: impl Into<SharedString>,
        shortcut: &str,
        command: MenuCommand,
    ) -> Self {
        let mut item = MenuItem::new(label, command);
        item.shortcut = shortcut_text(shortcut);
        self.push(MenuEntry::Item(item));
        self
    }

    /// Add an item with a check mark when `on`; the unchecked row keeps the column.
    pub fn check(
        mut self,
        on: bool,
        label: impl Into<SharedString>,
        shortcut: &str,
        command: MenuCommand,
    ) -> Self {
        let mut item = MenuItem::new(label, command);
        item.check = if on { Check::Mark } else { Check::Blank };
        item.shortcut = shortcut_text(shortcut);
        self.push(MenuEntry::Item(item));
        self
    }

    /// Add a plain item lined up with the check items above or below it.
    pub fn item_beside_checks(
        mut self,
        label: impl Into<SharedString>,
        shortcut: &str,
        command: MenuCommand,
    ) -> Self {
        let mut item = MenuItem::new(label, command);
        item.check = Check::Blank;
        item.shortcut = shortcut_text(shortcut);
        self.push(MenuEntry::Item(item));
        self
    }

    pub fn separator(mut self) -> Self {
        self.push(MenuEntry::Separator);
        self
    }

    pub fn submenu(mut self, label: impl Into<SharedString>, menu: Menu) -> Self {
        self.push(MenuEntry::Submenu {
            label: label.into(),
            items: menu.entries,
        });
        self
    }

    /// The popup's size: as wide as its widest row and at least [`MENU_MIN_W`], and as
    /// tall as its rows and inset.
    ///
    /// GPUI lays the popup out for real; this measure exists because [`place`] needs the
    /// size before the rows exist. Text width is estimated from the character count, so
    /// the estimate is what keeps a row's shortcut on one line with its label.
    pub fn size(&self) -> Size {
        Size {
            width: (rows_width(&self.entries) + 2.0 * MENU_INSET)
                .max(MENU_MIN_W)
                .ceil(),
            height: rows_height(&self.entries) + 2.0 * MENU_INSET,
        }
    }
}

/// The width a line of `text` needs at `size` px, estimated: the average advance of the
/// UI font is a little over half an em.
fn text_width(text: &str, size: f32) -> f32 {
    text.chars().count() as f32 * size * 0.55
}

/// The shortcut as a row shows it: nothing for an empty string.
fn shortcut_text(shortcut: &str) -> Option<SharedString> {
    (!shortcut.is_empty()).then(|| SharedString::from(shortcut.to_owned()))
}

fn entry_width(entry: &MenuEntry) -> f32 {
    match entry {
        MenuEntry::Separator => 0.0,
        MenuEntry::Item(item) => {
            let mut width = 2.0 * MENU_PAD + text_width(&item.label, LABEL_PX);
            if item.check.column() {
                width += CHECK_COL;
            }
            if let Some(shortcut) = &item.shortcut {
                width += MENU_GAP + text_width(shortcut, SHORTCUT_PX);
            }
            width
        }
        MenuEntry::Submenu { label, .. } => {
            2.0 * MENU_PAD
                + text_width(label, LABEL_PX)
                + MENU_GAP
                + text_width(CHEVRON, SHORTCUT_PX)
        }
    }
}

fn rows_width(entries: &[MenuEntry]) -> f32 {
    entries
        .iter()
        .map(entry_width)
        .fold(0.0_f32, |widest, width| widest.max(width))
}

fn rows_height(entries: &[MenuEntry]) -> f32 {
    entries
        .iter()
        .map(|entry| match entry {
            MenuEntry::Separator => SEPARATOR_H,
            MenuEntry::Item(_) | MenuEntry::Submenu { .. } => MENU_ROW_H,
        })
        .sum()
}

// ---------------------------------------------------------------------------
// The selection's menus
// ---------------------------------------------------------------------------

/// What the Inspector knows about the current selection when it builds a menu.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MenuSelection {
    /// How many objects are selected.
    pub count: usize,
    /// Whether every selected object is a layer: only layers blend through.
    pub pass_through: bool,
}

impl MenuSelection {
    /// Whether there is anything to act on.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// The blend modes as menu rows in groups, as the reference's `blend_menu`: pass-through
/// only for layers, a separator after each group, and each row previews its mode on the
/// canvas while hovered. `command` builds the one command a row runs, so the caller
/// decides which ids and params the mode goes to.
pub fn blend_menu(
    selection: &MenuSelection,
    mut command: impl FnMut(BlendMode) -> MenuCommand,
) -> Menu {
    let mut menu = Menu::new();
    for blend in BlendMode::ALL
        .into_iter()
        .filter(|blend| selection.pass_through || *blend != BlendMode::PassThrough)
    {
        let mut item = MenuItem::new(blend.label(), command(blend));
        item.enabled = !selection.is_empty();
        item.preview = Some(blend);
        menu.push(MenuEntry::Item(item));
        if matches!(
            blend,
            BlendMode::Normal
                | BlendMode::ColorBurn
                | BlendMode::ColorDodge
                | BlendMode::HardLight
                | BlendMode::Exclusion
        ) {
            menu.push(MenuEntry::Separator);
        }
    }
    menu
}

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// The open menu: its id and the rect it hangs from.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenMenu {
    pub id: SharedString,
    /// The anchor in the Inspector's coordinate space: the row the menu opens under, or a
    /// zero-size rect at the pointer for a context menu.
    pub anchor: Rect,
}

/// Which menu is open, where it is anchored, and which row is hovered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    open: Option<OpenMenu>,
    hovered: Option<usize>,
}

impl MenuState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Open `id` under `anchor`, closing whatever was open.
    pub fn open(&mut self, id: impl Into<SharedString>, anchor: Rect) {
        self.open = Some(OpenMenu {
            id: id.into(),
            anchor,
        });
        self.hovered = None;
    }

    /// Open `id`, or close it when it is the open menu already.
    pub fn toggle(&mut self, id: impl Into<SharedString>, anchor: Rect) {
        let id = id.into();
        if self.is_open(&id) {
            self.close();
        } else {
            self.open(id, anchor);
        }
    }

    pub fn close(&mut self) {
        self.open = None;
        self.hovered = None;
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.open.as_ref().is_some_and(|open| open.id == id)
    }

    pub fn open_menu(&self) -> Option<&OpenMenu> {
        self.open.as_ref()
    }

    pub fn anchor(&self) -> Option<Rect> {
        self.open.as_ref().map(|open| open.anchor)
    }

    pub fn hovered(&self) -> Option<usize> {
        self.hovered
    }

    /// Hover the row at `index`, or clear the hover with `None`. A closed menu has no
    /// hovered row.
    pub fn hover(&mut self, index: Option<usize>) {
        if self.open.is_some() {
            self.hovered = index;
        }
    }
}

