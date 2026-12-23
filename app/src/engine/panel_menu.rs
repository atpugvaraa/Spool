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
use std::collections::BTreeMap;
use std::rc::Rc;

use figcraft_doc::color::BlendMode;
use figcraft_doc::{Document, NodeId};
use gpui::{
    canvas, div, px, rgb, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled,
};
use serde_json::Value;

use crate::theme;

/// The smallest width a popup menu is measured in (see [`Menu::size`]).
pub const MENU_MIN_W: f32 = 48.0;

/// A menu row's inset either side.
pub const MENU_PAD: f32 = 8.0;

/// The gap between a row's label and the shortcut or chevron at its end.
pub const MENU_GAP: f32 = 24.0;

/// The width of a check column: the mark, or nothing, so labels line up.
pub const CHECK_COL: f32 = 14.0;

/// The indent of one level of a nested list in a menu row.
pub const INDENT: f32 = 12.0;

/// The deepest layer tree a Select layer menu walks: a malformed document cannot
/// recurse past this.
const MAX_DEPTH: usize = 64;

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

    /// Whether `p` is inside, edges included.
    pub fn contains(self, p: gpui::Point<f32>) -> bool {
        p.x >= self.x && p.x <= self.max_x() && p.y >= self.y && p.y <= self.max_y()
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
    /// How many levels of a nested list the label sits under: the row is indented by it.
    pub indent: usize,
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
            indent: 0,
        }
    }

    /// Indent the row by `depth` levels of a nested list.
    pub fn indented(mut self, depth: usize) -> Self {
        self.indent = depth;
        self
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
            width += item.indent as f32 * INDENT;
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

/// A row's height.
fn entry_height(entry: &MenuEntry) -> f32 {
    match entry {
        MenuEntry::Separator => SEPARATOR_H,
        MenuEntry::Item(_) | MenuEntry::Submenu { .. } => MENU_ROW_H,
    }
}

fn rows_height(entries: &[MenuEntry]) -> f32 {
    entries.iter().map(entry_height).sum()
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
    // A separator goes between groups, never after the last one: it is put
    // before the next mode when the one before ended a group.
    let mut separate = false;
    for blend in BlendMode::ALL
        .into_iter()
        .filter(|blend| selection.pass_through || *blend != BlendMode::PassThrough)
    {
        if separate {
            menu.push(MenuEntry::Separator);
        }
        let mut item = MenuItem::new(blend.label(), command(blend));
        item.enabled = !selection.is_empty();
        item.preview = Some(blend);
        menu.push(MenuEntry::Item(item));
        separate = matches!(
            blend,
            BlendMode::Normal
                | BlendMode::ColorBurn
                | BlendMode::ColorDodge
                | BlendMode::HardLight
                | BlendMode::Exclusion
        );
    }
    menu
}

// ---------------------------------------------------------------------------
// The Select layer menu
// ---------------------------------------------------------------------------

/// One layer of a page, as the Select layer submenu lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LayerRow {
    /// The layer's id: what its row selects.
    id: NodeId,
    /// Its name, or its type's when it has none.
    name: SharedString,
    /// How deep under the page it sits: its row is indented by this.
    depth: usize,
}

/// The layers of `page`, front-most first, each container followed by its children.
///
/// This is the canvas's stacking order, so the submenu reads like the canvas looks: the
/// top layer first, nested ones under their parent. The page itself is not a layer, and
/// a child the document does not have is skipped.
fn page_layers(doc: &Document, page: NodeId) -> Vec<LayerRow> {
    fn collect(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<LayerRow>) {
        let Some(node) = doc.node(id) else { return };
        if depth > MAX_DEPTH {
            return;
        }
        for child in node.children.iter().rev() {
            let Some(child_node) = doc.node(*child) else {
                continue;
            };
            let name = if child_node.name.is_empty() {
                child_node.kind.label()
            } else {
                child_node.name.as_str()
            };
            out.push(LayerRow {
                id: *child,
                name: SharedString::from(name.to_owned()),
                depth,
            });
            collect(doc, *child, depth + 1, out);
        }
    }
    let mut rows = Vec::new();
    collect(doc, page, 0, &mut rows);
    rows
}

/// The Select layer submenu (figcraft's `menus/select_layer.rs`): every layer of `page`
/// by name, nested ones indented, the selected ones checked. Picking a row runs
/// `select.set` with that layer's id.
///
/// The menu catalog's `Object/Select layer` rows are `select.children`, `select.parent`,
/// `select.next` and `select.previous` -- selection navigation, not this dynamic list --
/// and the engine command for the list's data is `select.layersAt`, which needs a pointer.
/// Listing the page from the document needs no new command id.
pub fn select_layer_menu(doc: &Document, page: NodeId, selection: &[NodeId]) -> Menu {
    let mut menu = Menu::new();
    for layer in page_layers(doc, page) {
        let mut item = MenuItem::new(
            layer.name,
            MenuCommand::new("select.set", serde_json::json!({ "ids": [layer.id] })),
        );
        item.indent = layer.depth;
        item.check = if selection.contains(&layer.id) {
            Check::Mark
        } else {
            Check::Blank
        };
        menu.push(MenuEntry::Item(item));
    }
    menu
}

// ---------------------------------------------------------------------------
// The clipboard
// ---------------------------------------------------------------------------

/// The text of a selection made only of text layers, one layer per line (None for any
/// other selection, or when there is no text).
///
/// Ported from figcraft's `menus/clipboard.rs`, where the menu's copy mirrors text layers
/// to the system clipboard as plain text so another app pastes what they say. Spool's menu
/// runs `edit.copy`/`edit.paste` as engine commands and the shell mirrors the engine
/// clipboard (`mirror_clipboard`), so no menu path calls this yet.
#[cfg_attr(not(test), expect(dead_code))]
pub(crate) fn text_layers_text(doc: &Document, ids: &[NodeId]) -> Option<String> {
    let texts: Option<Vec<&str>> = ids
        .iter()
        .map(|id| {
            doc.node(*id)
                .and_then(|node| node.kind.text())
                .map(|text| text.characters.as_str())
        })
        .collect();
    texts
        .map(|texts| texts.join("\n"))
        .filter(|text| !text.is_empty())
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

/// What the aiming guard reads: the popup's window bounds as it laid them out, and the
/// pointer's last position on the way into the open submenu.
#[derive(Clone, Debug, Default, PartialEq)]
struct Aim {
    /// Each row's window bounds, by row id.
    rows: BTreeMap<String, Rect>,
    /// Each open level's panel window bounds, by the path that opened it ("" for the menu).
    panels: BTreeMap<String, Rect>,
    /// The pointer's last position counted as heading for the open submenu `key`.
    apex: Option<(String, gpui::Point<f32>)>,
}

/// Which menu is open, where it is anchored, and which row is hovered.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuState {
    open: Option<OpenMenu>,
    hovered: Option<usize>,
    /// The side the open menu settled on: kept while it is open, so a menu that shrinks or
    /// grows does not jump to the other side.
    side: Option<Side>,
    /// The submenu levels open under the menu, by path.
    tree: MenuTree,
    /// The bounds the popup laid out and the pointer's way into a submenu.
    aim: Aim,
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
        self.side = None;
        self.tree = MenuTree::default();
        self.aim = Aim::default();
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
        self.side = None;
        self.tree = MenuTree::default();
        self.aim = Aim::default();
    }

    /// The submenu levels open under the menu.
    pub fn tree(&self) -> &MenuTree {
        &self.tree
    }

    /// The submenu levels, to open or close one.
    pub fn tree_mut(&mut self) -> &mut MenuTree {
        &mut self.tree
    }

    /// The side the open menu of `menu` shows on beside `anchor` in `viewport`: decided the
    /// first time it draws and kept while it is open.
    pub fn side(&mut self, anchor: Rect, menu: Size, viewport: Size) -> Side {
        if let Some(side) = self.side {
            return side;
        }
        let side = side_for(anchor, menu, viewport);
        self.side = Some(side);
        side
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

    /// Record the window bounds of row `key`, as the popup laid it out.
    fn record_row(&mut self, key: &str, bounds: Rect) {
        self.aim.rows.insert(key.to_owned(), bounds);
    }

    /// Record the window bounds of level `path`'s panel, as the popup laid it out.
    fn record_panel(&mut self, path: &str, bounds: Rect) {
        self.aim.panels.insert(path.to_owned(), bounds);
    }

    /// Whether the pointer at `pointer` is on its way into the submenu open at the level
    /// `path`: while it is, the row under the pointer must not take the submenu over, so
    /// neither its hover nor its opening changes.
    ///
    /// Ported from figcraft's `menus/tree.rs` `aiming`, less its rest timing: the pointer
    /// stays aiming while each position is inside the triangle from the last one to the
    /// panel's near edge, and anything else ends the aim.
    fn aiming(&mut self, path: &str, pointer: gpui::Point<f32>) -> bool {
        let Some(open) = self.tree.open(path).map(str::to_owned) else {
            self.aim.apex = None;
            return false;
        };
        let Some(panel) = self.aim.panels.get(&open).copied() else {
            self.aim.apex = None;
            return false;
        };
        if self
            .aim
            .rows
            .get(&open)
            .is_some_and(|row| row.contains(pointer))
        {
            // On the submenu's own row: the way into it starts here.
            self.aim.apex = Some((open, pointer));
            return false;
        }
        if panel.contains(pointer) {
            self.aim.apex = None;
            return false;
        }
        let from = match &self.aim.apex {
            Some((key, from)) if *key == open => *from,
            _ => {
                self.aim.apex = None;
                return false;
            }
        };
        if heading_for(from, pointer, panel) {
            self.aim.apex = Some((open, pointer));
            true
        } else {
            self.aim.apex = None;
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Placement
// ---------------------------------------------------------------------------

/// The side of its anchor a menu shows on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Below the anchor.
    Below,
    /// Above it.
    Above,
}

/// The side a menu of `menu` shows on beside `anchor` in `viewport`: below when it fits there,
/// else whichever side has more room (the reference's rule).
pub fn side_for(anchor: Rect, menu: Size, viewport: Size) -> Side {
    let below = viewport.height - anchor.max_y();
    let above = anchor.y;
    if menu.height <= below || below >= above {
        Side::Below
    } else {
        Side::Above
    }
}

/// Where the popup goes: below `anchor` aligned to its start, or above it, and kept
/// [`MENU_WINDOW_GAP`] inside `viewport`.
///
/// egui keeps a popup in the window by moving it; this is that rule, done before GPUI lays
/// out because an absolutely positioned popup needs its position now.
pub fn place_on(anchor: Rect, menu: Size, viewport: Size, side: Side) -> Rect {
    let y = match side {
        Side::Below => anchor.max_y() + MENU_OFFSET,
        Side::Above => anchor.y - menu.height - MENU_OFFSET,
    };
    let max_x = (viewport.width - menu.width - MENU_WINDOW_GAP).max(MENU_WINDOW_GAP);
    let max_y = (viewport.height - menu.height - MENU_WINDOW_GAP).max(MENU_WINDOW_GAP);
    Rect::new(
        anchor.x.clamp(MENU_WINDOW_GAP, max_x),
        y.clamp(MENU_WINDOW_GAP, max_y),
        menu.width,
        menu.height,
    )
}

/// [`place_on`] on the side [`side_for`] picks.
pub fn place(anchor: Rect, menu: Size, viewport: Size) -> Rect {
    place_on(anchor, menu, viewport, side_for(anchor, menu, viewport))
}

/// One level of an open menu tree: which of its submenus is open.
#[derive(Clone, Debug, Default, PartialEq)]
struct Level {
    open: Option<String>,
}

/// The submenus open under a menu, by path: opening one closes the levels below it.
///
/// Ported from figcraft's `menus/tree.rs` `Tree` (the part that decides what stays open):
/// each level is keyed by the path that opened it, and replacing a level's open submenu
/// forgets everything under the old one, so a reopened branch starts closed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuTree {
    levels: BTreeMap<String, Level>,
}

impl MenuTree {
    /// Open (`Some(key)`) or close (`None`) the submenu `key` of the level at `path`; the
    /// levels below the one it replaces are forgotten.
    pub fn set_open(&mut self, path: &str, key: Option<&str>) {
        let level = self.levels.entry(path.to_owned()).or_default();
        if level.open.as_deref() == key {
            return;
        }
        let old = std::mem::replace(&mut level.open, key.map(str::to_owned));
        if let Some(old) = old {
            let below = format!("{old}-");
            self.levels
                .retain(|path, _| *path != old && !path.starts_with(&below));
        }
    }

    /// The submenu open at the level `path`, if one is.
    pub fn open(&self, path: &str) -> Option<&str> {
        self.levels.get(path)?.open.as_deref()
    }
}

/// How far past a panel's edge the aiming triangle reaches.
const AIM_EDGE_SLOP: f32 = 8.0;

/// Whether `p` is in the triangle `a`, `b`, `c` (either winding, edges included).
pub fn in_triangle(
    p: gpui::Point<f32>,
    a: gpui::Point<f32>,
    b: gpui::Point<f32>,
    c: gpui::Point<f32>,
) -> bool {
    let side = |u: gpui::Point<f32>, v: gpui::Point<f32>| {
        (v.x - u.x) * (p.y - u.y) - (v.y - u.y) * (p.x - u.x)
    };
    let (d1, d2, d3) = (side(a, b), side(b, c), side(c, a));
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}

/// Whether a pointer that moved from `from` to `p` is heading for `panel`: `p` is inside the
/// triangle from `from` to the panel's near edge, so it got nearer the panel without leaving
/// the rows' way to it. Straight up or down (or away) isn't.
///
/// Ported from figcraft's `menus/tree.rs`: an open submenu stays open while the pointer aims
/// at it across the rows between.
pub fn heading_for(from: gpui::Point<f32>, p: gpui::Point<f32>, panel: Rect) -> bool {
    if ![from.x, from.y, p.x, p.y].iter().all(|v| v.is_finite()) {
        return false;
    }
    let edge = if panel.x >= from.x {
        panel.x
    } else if panel.max_x() <= from.x {
        panel.max_x()
    } else {
        return false;
    };
    in_triangle(
        p,
        from,
        gpui::point(edge, panel.y - AIM_EDGE_SLOP),
        gpui::point(edge, panel.y + panel.height + AIM_EDGE_SLOP),
    )
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// What a surface hosting one of these menus must be able to do.
pub trait MenuHost: Sized + 'static {
    /// Run the one command a row carries: the Inspector's one operation boundary.
    fn run_menu_command(&mut self, command: MenuCommand, cx: &mut Context<Self>);

    /// Show `blend` on the selection while its row is hovered.
    fn preview_blend(&mut self, _blend: BlendMode, _cx: &mut Context<Self>) {}
}

/// A GPUI rectangle in window space as this module's [`Rect`].
fn rect_of(bounds: gpui::Bounds<gpui::Pixels>) -> Rect {
    Rect::new(
        bounds.origin.x.into(),
        bounds.origin.y.into(),
        bounds.size.width.into(),
        bounds.size.height.into(),
    )
}

/// A GPUI point in window space as the point [`in_triangle`] takes.
fn point_of(position: gpui::Point<gpui::Pixels>) -> gpui::Point<f32> {
    gpui::point(position.x.into(), position.y.into())
}

/// A canvas child that records row `key`'s window bounds in `state`, for the aiming guard.
fn row_bounds(state: Rc<RefCell<MenuState>>, key: String) -> impl IntoElement {
    canvas(
        move |bounds, _window, _app| {
            state.borrow_mut().record_row(&key, rect_of(bounds));
            bounds
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A canvas child that records level `path`'s panel window bounds in `state`, for the
/// aiming guard.
fn panel_bounds(state: Rc<RefCell<MenuState>>, path: String) -> impl IntoElement {
    canvas(
        move |bounds, _window, _app| {
            state.borrow_mut().record_panel(&path, rect_of(bounds));
            bounds
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// One level of the open menu tree, as drawn.
struct OpenLevel<'a> {
    /// The path that opened this level: "" for the menu itself, else the row that opened it.
    path: String,
    /// The rows this level shows.
    entries: &'a [MenuEntry],
    /// The level's panel in the popup's space.
    rect: Rect,
}

/// The id prefix of a level's rows: the menu's id at the top, else the path that opened it.
fn rows_id(menu_id: &str, path: &str) -> SharedString {
    SharedString::from(if path.is_empty() {
        menu_id.to_owned()
    } else {
        path.to_owned()
    })
}

/// The id of row `index` of the level whose rows are `rows`.
fn row_id(rows: &SharedString, index: usize) -> SharedString {
    SharedString::from(format!("{rows}-{index}"))
}

/// The height of a level's rows before `index`: a flyout opens at its row's top.
fn rows_before(entries: &[MenuEntry], index: usize) -> f32 {
    entries.iter().take(index).map(entry_height).sum()
}

/// The panel of the flyout beside `parent` at row `index`: right of the parent when
/// `viewport` has room, else over it, and kept inside the viewport like the menu itself.
fn flyout_rect(
    parent: Rect,
    index: usize,
    entries: &[MenuEntry],
    items: &[MenuEntry],
    viewport: Size,
) -> Rect {
    let size = Size {
        width: (rows_width(items) + 2.0 * MENU_INSET)
            .max(MENU_MIN_W)
            .ceil(),
        height: rows_height(items) + 2.0 * MENU_INSET,
    };
    let max_x = (viewport.width - size.width - MENU_WINDOW_GAP).max(MENU_WINDOW_GAP);
    let max_y = (viewport.height - size.height - MENU_WINDOW_GAP).max(MENU_WINDOW_GAP);
    Rect::new(
        parent.max_x().min(max_x),
        (parent.y + rows_before(entries, index)).clamp(MENU_WINDOW_GAP, max_y),
        size.width,
        size.height,
    )
}

/// The open levels of `menu` under `tree`, top first: the menu, then each submenu the tree
/// has open, each beside the row that opened it.
fn open_levels<'a>(
    menu: &'a Menu,
    tree: &MenuTree,
    root: Rect,
    menu_id: &str,
    viewport: Size,
) -> Vec<OpenLevel<'a>> {
    let mut levels = vec![OpenLevel {
        path: String::new(),
        entries: menu.entries(),
        rect: root,
    }];
    while let Some(parent) = levels.last() {
        let path = parent.path.clone();
        let entries = parent.entries;
        let rect = parent.rect;
        let Some(key) = tree.open(&path) else { break };
        let rows = rows_id(menu_id, &path);
        let mut next = None;
        for (index, entry) in entries.iter().enumerate() {
            let MenuEntry::Submenu { items, .. } = entry else {
                continue;
            };
            if row_id(&rows, index).as_ref() == key {
                next = Some(OpenLevel {
                    path: key.to_owned(),
                    entries: items,
                    rect: flyout_rect(rect, index, entries, items, viewport),
                });
                break;
            }
        }
        let Some(level) = next else { break };
        levels.push(level);
    }
    levels
}

/// Draw the open menu `id` over the Inspector, or nothing when it is not open.
///
/// `viewport` is the area the popup must stay inside, in the same coordinate space as the
/// anchor (the Inspector's root, not the window). Every level the tree has open is drawn as
/// its own panel, a flyout beside the level above it and at the row that opened it. The
/// popup sits over a full-size layer that closes the menu on a press outside it, the way
/// the reference's egui popups close on any outside click.
pub fn menu_popup<T: MenuHost>(
    id: impl Into<SharedString>,
    menu: &Menu,
    state: Rc<RefCell<MenuState>>,
    viewport: Size,
    cx: &mut Context<T>,
) -> Option<AnyElement> {
    let id = id.into();
    let anchor = {
        let state = state.borrow();
        if !state.is_open(&id) {
            return None;
        }
        state.anchor()?
    };
    let side = state.borrow_mut().side(anchor, menu.size(), viewport);
    let rect = place_on(anchor, menu.size(), viewport, side);
    let levels = {
        let state = state.borrow();
        open_levels(menu, state.tree(), rect, &id, viewport)
    };
    let mut popup = div()
        .id(SharedString::from(format!("{id}-press")))
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(rect.width))
        .h(px(rect.height))
        // A press on the menu is not outside it: it must not reach the layer
        // behind, which closes on any press it sees.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
    for level in &levels {
        let rows = rows_id(&id, &level.path);
        popup = popup.child(level_panel(
            &rows,
            level,
            gpui::point(level.rect.x - rect.x, level.rect.y - rect.y),
            &state,
            cx,
        ));
    }
    // The layer under the popup: a press outside the open menu closes it.
    let press_state = Rc::clone(&state);
    let layer_id = format!("{id}-layer");
    let debug = layer_id.clone();
    let layer = div()
        .id(SharedString::from(layer_id))
        .debug_selector(move || debug.clone())
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |_host, _event: &gpui::MouseDownEvent, _window, cx| {
                press_state.borrow_mut().close();
                cx.notify();
            }),
        );
    Some(
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .child(layer)
            .child(popup)
            .into_any_element(),
    )
}

/// One level's panel: its rows in a column, at `offset` in the popup. The menu's own level
/// is the popup; a flyout's level carries the id its row is looked up by (`"{row}-submenu"`).
fn level_panel<T: MenuHost>(
    rows: &SharedString,
    level: &OpenLevel<'_>,
    offset: gpui::Point<f32>,
    state: &Rc<RefCell<MenuState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let panel_id = if level.path.is_empty() {
        SharedString::from(format!("{rows}-popup"))
    } else {
        SharedString::from(format!("{}-submenu", level.path))
    };
    let debug = panel_id.clone();
    let mut panel = div()
        .absolute()
        .left(px(offset.x))
        .top(px(offset.y))
        .flex()
        .flex_col()
        .w(px(level.rect.width))
        .p(px(MENU_INSET))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .bg(rgb(theme::tokens_now().field))
        .shadow_lg()
        .text_size(px(LABEL_PX))
        .text_color(rgb(theme::tokens_now().text))
        // A press on any level is on the menu, not outside it: the layer behind
        // closes on what it sees, and a flyout lies beside the root's rect.
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .id(panel_id);
    // A test looks a level up by its id (the root's popup, or the row that opened
    // a flyout). A no-op in a release build.
    panel = panel.debug_selector(move || debug.to_string());
    // The panel is positioned, so its absolute child records its own window bounds.
    panel = panel.child(panel_bounds(state.clone(), level.path.clone()));
    for (index, entry) in level.entries.iter().enumerate() {
        let hover_index = level.path.is_empty().then_some(index);
        panel = panel.child(entry_row(
            &row_id(rows, index),
            hover_index,
            entry,
            state,
            cx,
            &level.path,
        ));
    }
    panel
}

/// One menu row. `hover_index` is the row the shared hover state tracks: `Some` for a
/// top-level row of the open menu, `None` for a row inside a submenu, which keeps its
/// submenu open but does not own the state.
fn entry_row<T: MenuHost>(
    id: &SharedString,
    hover_index: Option<usize>,
    entry: &MenuEntry,
    state: &Rc<RefCell<MenuState>>,
    cx: &mut Context<T>,
    path: &str,
) -> AnyElement {
    match entry {
        MenuEntry::Separator => div()
            .h(px(1.0))
            .my(px(4.0))
            .mx(px(MENU_PAD))
            .bg(rgb(theme::tokens_now().border))
            .into_any_element(),
        MenuEntry::Item(item) => item_row(id, hover_index, item, state, cx, path),
        MenuEntry::Submenu { label, .. } => submenu_row(id, hover_index, label, state, cx, path),
    }
}

fn item_row<T: MenuHost>(
    id: &SharedString,
    hover_index: Option<usize>,
    item: &MenuItem,
    state: &Rc<RefCell<MenuState>>,
    cx: &mut Context<T>,
    path: &str,
) -> AnyElement {
    let lit = hover_index.is_some_and(|index| state.borrow().hovered() == Some(index));
    let mut row = div()
        .flex()
        .items_center()
        .h(px(MENU_ROW_H))
        .pl(px(MENU_PAD + item.indent as f32 * INDENT))
        .pr(px(MENU_PAD))
        .rounded_md()
        .text_size(px(LABEL_PX))
        .text_color(rgb(if item.enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .id(id.clone())
        .relative();
    // A test looks a row up by its menu and index. A no-op in a release build.
    row = row.debug_selector({
        let id = id.clone();
        move || id.to_string()
    });
    row = row.child(row_bounds(state.clone(), id.to_string()));
    if lit && item.enabled {
        row = row.bg(rgb(theme::tokens_now().hover));
    } else if hover_index.is_none() {
        row = row.hover(|style| style.bg(rgb(theme::tokens_now().hover)));
    }
    if item.check.column() {
        let mut column = div().w(px(CHECK_COL)).flex_none();
        if item.check.mark() {
            column = column.child("✓");
        }
        row = row.child(column);
    }
    row = row.child(div().flex_1().overflow_hidden().child(item.label.clone()));
    if let Some(shortcut) = &item.shortcut {
        let color = if !item.enabled {
            theme::tokens_now().text_tertiary
        } else if lit {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        };
        row = row.child(
            div()
                .flex_none()
                .ml(px(MENU_GAP))
                .text_size(px(SHORTCUT_PX))
                .text_color(rgb(color))
                .child(shortcut.clone()),
        );
    }
    let key = id.to_string();
    let hover_path = path.to_owned();
    let hover_state = state.clone();
    let hover_key = key.clone();
    let preview = item.preview;
    row = row.on_hover(cx.listener(move |host, hovered: &bool, window, cx| {
        if *hovered {
            let pointer = point_of(window.mouse_position());
            if hover_state.borrow_mut().aiming(&hover_path, pointer) {
                return;
            }
            {
                let mut state = hover_state.borrow_mut();
                if let Some(index) = hover_index {
                    state.hover(Some(index));
                }
                // The row under the pointer is this level's open one: a submenu
                // opened before is forgotten with its levels.
                state.tree_mut().set_open(&hover_path, Some(&hover_key));
            }
            if let Some(blend) = preview {
                host.preview_blend(blend, cx);
            }
        } else if let Some(index) = hover_index {
            let mut state = hover_state.borrow_mut();
            if state.hovered() == Some(index) {
                state.hover(None);
            }
        }
        cx.notify();
    }));
    if item.enabled {
        let click_state = state.clone();
        let command = item.command.clone();
        row = row.on_click(cx.listener(move |host, _, _window, cx| {
            click_state.borrow_mut().close();
            host.run_menu_command(command.clone(), cx);
            cx.notify();
        }));
    }
    row.into_any_element()
}

fn submenu_row<T: MenuHost>(
    id: &SharedString,
    hover_index: Option<usize>,
    label: &SharedString,
    state: &Rc<RefCell<MenuState>>,
    cx: &mut Context<T>,
    path: &str,
) -> AnyElement {
    let key = id.to_string();
    // Open when the tree says this row's submenu is: a hovered row sets it.
    let lit = state.borrow().tree().open(path) == Some(key.as_str());
    let mut row = div()
        .flex()
        .items_center()
        .h(px(MENU_ROW_H))
        .px(px(MENU_PAD))
        .rounded_md()
        .text_size(px(LABEL_PX))
        .text_color(rgb(theme::tokens_now().text))
        .id(id.clone())
        .relative();
    // A test looks a row up by its menu and index. A no-op in a release build.
    row = row.debug_selector({
        let id = id.clone();
        move || id.to_string()
    });
    row = row.child(row_bounds(state.clone(), id.to_string()));
    if lit {
        row = row.bg(rgb(theme::tokens_now().hover));
    } else if hover_index.is_none() {
        row = row.hover(|style| style.bg(rgb(theme::tokens_now().hover)));
    }
    row = row
        .child(div().flex_1().overflow_hidden().child(label.clone()))
        .child(
            div()
                .flex_none()
                .ml(px(MENU_GAP))
                .text_size(px(SHORTCUT_PX))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(CHEVRON),
        );
    if let Some(index) = hover_index {
        let hover_state = state.clone();
        let hover_path = path.to_owned();
        let hover_key = id.to_string();
        row = row.on_hover(cx.listener(move |_host, hovered: &bool, window, cx| {
            if *hovered {
                let pointer = point_of(window.mouse_position());
                let mut state = hover_state.borrow_mut();
                if state.aiming(&hover_path, pointer) {
                    return;
                }
                state.hover(Some(index));
                state.tree_mut().set_open(&hover_path, Some(&hover_key));
                drop(state);
                cx.notify();
            }
        }));
    } else {
        let hover_state = state.clone();
        let hover_path = path.to_owned();
        let hover_key = key.clone();
        row = row.on_hover(cx.listener(move |_host, hovered: &bool, window, cx| {
            if *hovered {
                let pointer = point_of(window.mouse_position());
                let mut state = hover_state.borrow_mut();
                if state.aiming(&hover_path, pointer) {
                    return;
                }
                state.tree_mut().set_open(&hover_path, Some(&hover_key));
                drop(state);
                cx.notify();
            }
        }));
    }
    row.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;
    use gpui::{point, size, Render, TestAppContext, Window};
    use serde_json::json;

    fn items(menu: &Menu) -> Vec<&MenuItem> {
        fn walk<'a>(entries: &'a [MenuEntry], out: &mut Vec<&'a MenuItem>) {
            for entry in entries {
                match entry {
                    MenuEntry::Item(item) => out.push(item),
                    MenuEntry::Submenu { items, .. } => walk(items, out),
                    MenuEntry::Separator => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(menu.entries(), &mut out);
        out
    }

    fn separators(menu: &Menu) -> usize {
        fn walk(entries: &[MenuEntry], count: &mut usize) {
            for entry in entries {
                match entry {
                    MenuEntry::Separator => *count += 1,
                    MenuEntry::Submenu { items, .. } => walk(items, count),
                    MenuEntry::Item(_) => {}
                }
            }
        }
        let mut count = 0;
        walk(menu.entries(), &mut count);
        count
    }

    #[test]
    fn blend_menu_lists_every_mode_and_groups_it() {
        let selection = MenuSelection {
            count: 1,
            pass_through: false,
        };
        let menu = blend_menu(&selection, |blend| {
            MenuCommand::new("node.set", json!({"blend": blend.label()}))
        });
        let rows = items(&menu);
        assert_eq!(rows.len(), BlendMode::ALL.len() - 1);
        assert_eq!(rows[0].label, "Normal");
        assert!(!rows.iter().any(|row| row.label == "Pass through"));
        // The reference's group boundaries: after Normal, Color burn, Color dodge,
        // Hard light and Exclusion.
        assert_eq!(separators(&menu), 5);
        let mut last: Option<BlendMode> = None;
        for entry in menu.entries() {
            match entry {
                MenuEntry::Item(item) => last = item.preview,
                MenuEntry::Separator => assert!(matches!(
                    last,
                    Some(
                        BlendMode::Normal
                            | BlendMode::ColorBurn
                            | BlendMode::ColorDodge
                            | BlendMode::HardLight
                            | BlendMode::Exclusion
                    )
                )),
                MenuEntry::Submenu { .. } => panic!("a blend menu has no submenus"),
            }
        }
        assert!(
            !matches!(menu.entries().last(), Some(MenuEntry::Separator)),
            "no separator after the last group"
        );

        // Layers blend through, and it comes first.
        let layers = MenuSelection {
            count: 1,
            pass_through: true,
        };
        let menu = blend_menu(&layers, |blend| MenuCommand::bare(blend.label()));
        let rows = items(&menu);
        assert_eq!(rows.len(), BlendMode::ALL.len());
        assert_eq!(rows[0].label, "Pass through");
        assert_eq!(separators(&menu), 5);
    }

    #[test]
    fn every_blend_row_previews_its_mode_and_runs_one_command() {
        let selection = MenuSelection {
            count: 3,
            pass_through: true,
        };
        let menu = blend_menu(&selection, |blend| {
            MenuCommand::new("node.set", json!({"blend": blend.label()}))
        });
        let expected: Vec<BlendMode> = BlendMode::ALL.into_iter().collect();
        let rows = items(&menu);
        assert_eq!(rows.len(), expected.len());
        for (row, blend) in rows.iter().zip(expected) {
            assert_eq!(row.preview, Some(blend));
            assert_eq!(row.check, Check::None);
            assert_eq!(row.command.id, "node.set");
            assert_eq!(row.command.params["blend"], json!(blend.label()));
        }
    }

    #[test]
    fn a_blend_row_is_enabled_only_with_a_selection() {
        let empty = MenuSelection::default();
        assert!(empty.is_empty());
        let menu = blend_menu(&empty, |blend| MenuCommand::bare(blend.label()));
        assert!(items(&menu).iter().all(|row| !row.enabled));

        let selection = MenuSelection {
            count: 1,
            pass_through: false,
        };
        let menu = blend_menu(&selection, |blend| MenuCommand::bare(blend.label()));
        assert!(items(&menu).iter().all(|row| row.enabled));
    }

    #[test]
    fn checks_keep_their_column() {
        let menu = Menu::new()
            .check(true, "On", "", MenuCommand::bare("a"))
            .check(false, "Off", "", MenuCommand::bare("b"))
            .item_beside_checks("Beside", "", MenuCommand::bare("c"))
            .item("Free", MenuCommand::bare("d"));
        let checks: Vec<Check> = items(&menu).iter().map(|row| row.check).collect();
        assert_eq!(
            checks,
            [Check::Mark, Check::Blank, Check::Blank, Check::None]
        );
        assert!(checks[0].column() && checks[0].mark());
        assert!(checks[1].column() && !checks[1].mark());
        assert!(!checks[3].column());
    }

    #[test]
    fn a_shortcut_is_shown_only_when_there_is_one() {
        let menu = Menu::new()
            .item_with_shortcut("Save", "⌘S", MenuCommand::bare("file.save"))
            .item("Save as", MenuCommand::bare("file.saveAs"));
        let rows = items(&menu);
        assert_eq!(rows[0].shortcut.as_deref(), Some("⌘S"));
        assert_eq!(rows[1].shortcut, None);
    }

    #[test]
    fn every_row_carries_exactly_one_command() {
        fn commands(entries: &[MenuEntry], out: &mut Vec<MenuCommand>) {
            for entry in entries {
                match entry {
                    MenuEntry::Item(item) => out.push(item.command.clone()),
                    MenuEntry::Submenu { items, .. } => commands(items, out),
                    MenuEntry::Separator => {}
                }
            }
        }
        let menu = Menu::new()
            .item("Rename", MenuCommand::bare("edit.rename"))
            .check(true, "Locked", "⌘L", MenuCommand::bare("object.lock"))
            .item_beside_checks("Duplicate", "", MenuCommand::bare("edit.duplicate"))
            .separator()
            .submenu(
                "Blend",
                Menu::new().item("Normal", MenuCommand::bare("node.set")),
            );
        let mut out = Vec::new();
        commands(menu.entries(), &mut out);
        let ids: Vec<&str> = out.iter().map(|command| command.id.as_ref()).collect();
        assert_eq!(
            ids,
            ["edit.rename", "object.lock", "edit.duplicate", "node.set"]
        );
    }

    #[test]
    fn opening_replaces_the_menu_and_clears_the_hover() {
        let anchor = Rect::new(10.0, 20.0, 100.0, 20.0);
        let mut state = MenuState::new();
        assert!(!state.is_open("blend"));
        assert_eq!(state.anchor(), None);
        // Hover before a menu is open does nothing.
        state.hover(Some(1));
        assert_eq!(state.hovered(), None);

        state.open("blend", anchor);
        assert!(state.is_open("blend"));
        assert_eq!(state.anchor(), Some(anchor));
        state.hover(Some(1));
        assert_eq!(state.hovered(), Some(1));

        // Opening another menu closes the first and drops its hover.
        state.open("stroke", Rect::at(5.0, 6.0));
        assert!(!state.is_open("blend"));
        assert!(state.is_open("stroke"));
        assert_eq!(state.anchor(), Some(Rect::at(5.0, 6.0)));
        assert_eq!(state.hovered(), None);
    }

    #[test]
    fn toggle_opens_and_closes_and_close_clears_everything() {
        let anchor = Rect::new(0.0, 0.0, 20.0, 20.0);
        let mut state = MenuState::new();
        state.toggle("menu", anchor);
        assert!(state.is_open("menu"));
        state.toggle("menu", anchor);
        assert!(!state.is_open("menu"));
        state.toggle("menu", anchor);
        state.hover(Some(2));
        state.close();
        assert!(!state.is_open("menu"));
        assert_eq!(state.hovered(), None);
        assert_eq!(state.open_menu(), None);
    }

    #[test]
    fn the_side_is_below_unless_above_has_more_room() {
        let viewport = Size {
            width: 400.0,
            height: 300.0,
        };
        let menu = |height| Size {
            width: 120.0,
            height,
        };
        let top = Rect::new(10.0, 10.0, 100.0, 20.0);
        assert_eq!(
            side_for(top, menu(80.0), viewport),
            Side::Below,
            "it fits below"
        );
        let low = Rect::new(10.0, 250.0, 100.0, 20.0);
        assert_eq!(
            side_for(low, menu(80.0), viewport),
            Side::Above,
            "above has the room"
        );
        assert_eq!(
            side_for(low, menu(20.0), viewport),
            Side::Below,
            "it fits below after all"
        );
    }

    #[test]
    fn the_side_settles_while_the_menu_is_open() {
        let mut state = MenuState::new();
        let anchor = Rect::new(10.0, 250.0, 100.0, 20.0);
        let viewport = Size {
            width: 400.0,
            height: 300.0,
        };
        let menu = |height| Size {
            width: 120.0,
            height,
        };
        state.open("menu", anchor);
        assert_eq!(state.side(anchor, menu(80.0), viewport), Side::Above);
        assert_eq!(
            state.side(anchor, menu(20.0), viewport),
            Side::Above,
            "a shrinking menu stays on the side it opened on"
        );
        state.close();
        state.open("menu", anchor);
        assert_eq!(
            state.side(anchor, menu(20.0), viewport),
            Side::Below,
            "a fresh menu decides again"
        );
    }

    #[test]
    fn a_point_in_the_triangle_counts_either_winding() {
        let (a, b, c) = (
            gpui::point(0.0, 0.0),
            gpui::point(10.0, 0.0),
            gpui::point(0.0, 10.0),
        );
        assert!(in_triangle(gpui::point(1.0, 1.0), a, b, c));
        assert!(
            in_triangle(gpui::point(1.0, 1.0), a, c, b),
            "the other winding"
        );
        assert!(
            in_triangle(gpui::point(0.0, 5.0), a, b, c),
            "an edge counts"
        );
        assert!(!in_triangle(gpui::point(9.0, 9.0), a, b, c));
    }

    #[test]
    fn a_pointer_aiming_at_a_submenu_across_the_rows() {
        let panel = Rect::new(200.0, 0.0, 100.0, 100.0);
        let from = gpui::point(10.0, 50.0);
        // Heading right, through the panel's near edge: in.
        assert!(heading_for(from, gpui::point(190.0, 60.0), panel));
        // Straight up: out.
        assert!(!heading_for(from, gpui::point(100.0, 10.0), panel));
        // From inside the panel's x range the pointer already passed the edge.
        assert!(!heading_for(
            gpui::point(250.0, 50.0),
            gpui::point(260.0, 60.0),
            panel
        ));
        // A non-finite point never aims.
        assert!(!heading_for(from, gpui::point(f32::NAN, 60.0), panel));
    }

    #[test]
    fn opening_a_submenu_forgets_the_levels_below_it() {
        let mut tree = MenuTree::default();
        assert_eq!(tree.open(""), None, "nothing is open at first");
        tree.set_open("", Some("a"));
        tree.set_open("a", Some("b"));
        assert_eq!(tree.open(""), Some("a"));
        assert_eq!(tree.open("a"), Some("b"));
        // Opening another submenu at the top forgets a's levels.
        tree.set_open("", Some("c"));
        assert_eq!(tree.open(""), Some("c"));
        assert_eq!(tree.open("a"), None, "the old branch is forgotten");
        // Setting the same one again changes nothing.
        tree.set_open("", Some("c"));
        assert_eq!(tree.open(""), Some("c"));
        // Closing the level leaves nothing open.
        tree.set_open("", None);
        assert_eq!(tree.open(""), None);
    }

    #[test]
    fn placement_hangs_below_an_anchor_that_fits() {
        let anchor = Rect::new(10.0, 10.0, 100.0, 20.0);
        let menu = Size {
            width: 120.0,
            height: 80.0,
        };
        let viewport = Size {
            width: 400.0,
            height: 300.0,
        };
        let rect = place(anchor, menu, viewport);
        assert_eq!(rect, Rect::new(10.0, 32.0, 120.0, 80.0));
    }

    #[test]
    fn placement_flips_above_when_there_is_no_room_below() {
        let anchor = Rect::new(10.0, 250.0, 100.0, 20.0);
        let menu = Size {
            width: 120.0,
            height: 80.0,
        };
        let viewport = Size {
            width: 400.0,
            height: 300.0,
        };
        let rect = place(anchor, menu, viewport);
        // Below would end at 352 in a 300 px window; above starts at 250 - 80 - 2.
        assert_eq!(rect.y, 168.0);
        assert!(rect.max_y() <= anchor.y);
    }

    #[test]
    fn placement_keeps_the_menu_inside_the_window() {
        let menu = Size {
            width: 120.0,
            height: 80.0,
        };
        let viewport = Size {
            width: 400.0,
            height: 300.0,
        };
        // Past the right edge.
        let rect = place(Rect::new(380.0, 10.0, 10.0, 10.0), menu, viewport);
        assert_eq!(rect.x, 400.0 - 120.0 - MENU_WINDOW_GAP);
        // Past the left edge.
        let rect = place(Rect::at(2.0, 10.0), menu, viewport);
        assert_eq!(rect.x, MENU_WINDOW_GAP);
        // Bigger than the window: the top-left gap wins.
        let tiny = Size {
            width: 100.0,
            height: 100.0,
        };
        let big = Size {
            width: 200.0,
            height: 200.0,
        };
        let rect = place(Rect::at(10.0, 10.0), big, tiny);
        assert_eq!((rect.x, rect.y), (MENU_WINDOW_GAP, MENU_WINDOW_GAP));
    }

    #[test]
    fn a_menu_is_as_wide_as_its_widest_row() {
        let short = Menu::new().item("A", MenuCommand::bare("a"));
        assert!(short.size().width >= MENU_MIN_W);

        // Long enough that the minimum width is not what decides it.
        let label = "A label long enough to measure";
        let long = Menu::new().item(label, MenuCommand::bare("a"));
        assert!(long.size().width > short.size().width);

        let shortcut = Menu::new().item_with_shortcut(label, "⌘⇧S", MenuCommand::bare("a"));
        assert!(shortcut.size().width > long.size().width);

        let checked = Menu::new().check(true, label, "", MenuCommand::bare("a"));
        assert!(checked.size().width > long.size().width);

        // A separator is shorter than a row, and a second row is taller than one.
        let two_rows = Menu::new()
            .item("A", MenuCommand::bare("a"))
            .separator()
            .item("B", MenuCommand::bare("b"));
        assert!(two_rows.size().height > short.size().height + MENU_ROW_H);
    }

    struct MenuHostView {
        state: Rc<RefCell<MenuState>>,
        menu: Menu,
        ran: Vec<MenuCommand>,
    }

    impl MenuHost for MenuHostView {
        fn run_menu_command(&mut self, command: MenuCommand, _cx: &mut Context<Self>) {
            self.ran.push(command);
        }
    }

    impl Render for MenuHostView {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let popup = menu_popup(
                "test-menu",
                &self.menu,
                self.state.clone(),
                Size {
                    width: 300.0,
                    height: 200.0,
                },
                cx,
            )
            .unwrap_or_else(|| div().into_any_element());
            div().relative().w(px(300.0)).h(px(200.0)).child(popup)
        }
    }

    /// A menu of nested submenus, the shape the flyout tests look up.
    fn nested_menu() -> Menu {
        Menu::new().submenu(
            "Outer",
            Menu::new().submenu(
                "Inner",
                Menu::new().item("Leaf", MenuCommand::bare("select.all")),
            ),
        )
    }

    #[gpui::test]
    fn hovering_a_root_submenu_opens_it(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(MenuState::new()));
        state
            .borrow_mut()
            .open("test-menu", Rect::new(10.0, 10.0, 100.0, 20.0));
        let host_state = state.clone();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| MenuHostView {
            state: host_state,
            menu: nested_menu(),
            ran: Vec::new(),
        });
        let origin = point(px(0.0), px(0.0));
        let viewport = size(px(300.0), px(200.0));
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();
        let row = window
            .debug_bounds("test-menu-0")
            .expect("the submenu row draws");
        window.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();
        assert!(
            window.debug_bounds("test-menu-0-submenu").is_some(),
            "the flyout opens on hover"
        );
    }

    #[gpui::test]
    fn the_popup_draws_every_open_level_of_the_tree(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(MenuState::new()));
        state
            .borrow_mut()
            .open("test-menu", Rect::new(10.0, 10.0, 100.0, 20.0));
        state
            .borrow_mut()
            .tree_mut()
            .set_open("", Some("test-menu-0"));
        state
            .borrow_mut()
            .tree_mut()
            .set_open("test-menu-0", Some("test-menu-0-0"));
        let host_state = state.clone();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| MenuHostView {
            state: host_state,
            menu: nested_menu(),
            ran: Vec::new(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(200.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("test-menu-0-submenu").is_some(),
            "the first flyout draws"
        );
        assert!(
            window.debug_bounds("test-menu-0-0-submenu").is_some(),
            "and the one under it"
        );
    }

    #[gpui::test]
    fn an_outside_press_closes_the_menu_but_a_press_on_a_row_does_not(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(MenuState::new()));
        state
            .borrow_mut()
            .open("test-menu", Rect::new(10.0, 10.0, 100.0, 20.0));
        let menu = Menu::new()
            .item("Rename", MenuCommand::bare("edit.rename"))
            .item("Duplicate", MenuCommand::bare("edit.duplicate"));
        let host_state = state.clone();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| MenuHostView {
            state: host_state,
            menu,
            ran: Vec::new(),
        });
        let origin = point(px(0.0), px(0.0));
        let viewport = size(px(300.0), px(200.0));
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();

        let row = window
            .debug_bounds("test-menu-0")
            .expect("the first row draws");
        window.simulate_mouse_down(
            row.center(),
            gpui::MouseButton::Left,
            gpui::Modifiers::none(),
        );
        window.run_until_parked();
        assert!(
            state.borrow().is_open("test-menu"),
            "a press on a row does not close the menu"
        );

        let outside = point(px(280.0), px(180.0));
        let popup = window
            .debug_bounds("test-menu-popup")
            .expect("the popup draws");
        assert!(
            !popup.contains(&outside),
            "the second press is outside the popup: {popup:?}"
        );
        window.simulate_mouse_down(outside, gpui::MouseButton::Left, gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            !state.borrow().is_open("test-menu"),
            "a press outside closes the menu"
        );
    }

    #[gpui::test]
    fn aiming_at_a_submenu_keeps_it_open_across_the_rows(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(MenuState::new()));
        state
            .borrow_mut()
            .open("test-menu", Rect::new(10.0, 10.0, 100.0, 20.0));
        state
            .borrow_mut()
            .tree_mut()
            .set_open("", Some("test-menu-0"));
        // Tall enough that the way from the row to it runs beside the next row.
        let menu = Menu::new()
            .submenu(
                "Outer",
                Menu::new()
                    .item("One", MenuCommand::bare("select.all"))
                    .item("Two", MenuCommand::bare("select.none"))
                    .item("Three", MenuCommand::bare("select.invert")),
            )
            .item("Next", MenuCommand::bare("edit.rename"));
        let host_state = state.clone();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| MenuHostView {
            state: host_state,
            menu,
            ran: Vec::new(),
        });
        let origin = point(px(0.0), px(0.0));
        let viewport = size(px(300.0), px(200.0));
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();

        let row = window
            .debug_bounds("test-menu-0")
            .expect("the submenu's row draws");
        let next = window
            .debug_bounds("test-menu-1")
            .expect("the next row draws");
        assert!(
            window.debug_bounds("test-menu-0-submenu").is_some(),
            "the submenu is open to begin with"
        );

        // From the submenu's row across the next one, on the way to the flyout.
        window.simulate_mouse_move(row.center(), None, gpui::Modifiers::none());
        window.simulate_mouse_move(
            point(next.right() - px(1.0), next.center().y),
            None,
            gpui::Modifiers::none(),
        );
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();

        assert_eq!(
            state.borrow().hovered(),
            Some(0),
            "the crossed row did not take the hover"
        );
        assert!(
            window.debug_bounds("test-menu-0-submenu").is_some(),
            "and the flyout is still drawn"
        );
    }

    /// A page with a group holding a rectangle: two layers, the child one level in.
    fn doc_with_layers() -> (Document, NodeId, NodeId, NodeId) {
        let mut doc = Document::new("T");
        let page = doc.pages[0];
        let group = doc
            .create(page, NodeKind::Group, "Card", 0.0, 0.0, 10.0, 10.0)
            .expect("a group");
        let inner = doc
            .create(group, NodeKind::Rectangle, "Inner", 0.0, 0.0, 10.0, 10.0)
            .expect("an inner rectangle");
        (doc, page, group, inner)
    }

    #[gpui::test]
    fn the_select_layer_submenu_lists_a_layer_and_clicking_it_runs_select_set(
        cx: &mut TestAppContext,
    ) {
        let (doc, page, group, inner) = doc_with_layers();
        let menu = Menu::new().submenu("Select layer", select_layer_menu(&doc, page, &[group]));
        let rows = items(&menu);
        assert_eq!(rows.len(), 2, "the group and its child");
        assert_eq!(rows[0].label, "Card");
        assert_eq!(rows[0].check, Check::Mark, "the selected layer is checked");
        assert_eq!(rows[0].indent, 0);
        assert_eq!(rows[1].label, "Inner");
        assert_eq!(rows[1].check, Check::Blank);
        assert_eq!(rows[1].indent, 1, "a nested layer is indented");
        assert_eq!(rows[1].command.id, "select.set");
        assert_eq!(rows[1].command.params, json!({"ids": [inner]}));

        let state = Rc::new(RefCell::new(MenuState::new()));
        state
            .borrow_mut()
            .open("test-menu", Rect::new(10.0, 10.0, 100.0, 20.0));
        state
            .borrow_mut()
            .tree_mut()
            .set_open("", Some("test-menu-0"));
        let host_state = state.clone();
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| MenuHostView {
            state: host_state,
            menu,
            ran: Vec::new(),
        });
        let origin = point(px(0.0), px(0.0));
        let viewport = size(px(300.0), px(200.0));
        window.draw(origin, viewport, |_, _| view.clone().into_any_element());
        window.run_until_parked();

        let row = window
            .debug_bounds("test-menu-0-0")
            .expect("the first layer row draws in the submenu");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let ran = view.read_with(cx, |view, _| view.ran.clone());
        assert_eq!(
            ran,
            [MenuCommand::new("select.set", json!({"ids": [group]}))],
            "clicking a layer row selects it"
        );
    }

    /// A text layer saying `characters` under `parent`.
    fn text_layer(doc: &mut Document, parent: NodeId, characters: &str) -> NodeId {
        doc.create(
            parent,
            NodeKind::Text(figcraft_doc::TextData::new(characters).into()),
            "Text",
            0.0,
            0.0,
            10.0,
            10.0,
        )
        .expect("a text layer")
    }

    #[test]
    fn text_layers_text_joins_text_layers_in_selection_order() {
        let mut doc = Document::new("T");
        let page = doc.pages[0];
        let hello = text_layer(&mut doc, page, "Hello");
        let world = text_layer(&mut doc, page, "World");
        assert_eq!(
            text_layers_text(&doc, &[hello, world]).as_deref(),
            Some("Hello\nWorld"),
            "one layer per line"
        );
        assert_eq!(
            text_layers_text(&doc, &[world, hello]).as_deref(),
            Some("World\nHello"),
            "in the selection's order, not the document's"
        );
        assert_eq!(
            text_layers_text(&doc, &[hello]).as_deref(),
            Some("Hello"),
            "a single text layer needs no line break"
        );
    }

    #[test]
    fn text_layers_text_is_none_unless_every_selected_layer_is_text() {
        let (mut doc, _page, group, _inner) = doc_with_layers();
        let page = doc.pages[0];
        let text = text_layer(&mut doc, page, "Hi");
        let empty = text_layer(&mut doc, page, "");
        assert_eq!(text_layers_text(&doc, &[]), None, "nothing selected");
        assert_eq!(
            text_layers_text(&doc, &[text, group]),
            None,
            "a selected layer that is not text"
        );
        assert_eq!(
            text_layers_text(&doc, &[text, NodeId(9999)]),
            None,
            "an id the document does not have"
        );
        assert_eq!(
            text_layers_text(&doc, &[empty]),
            None,
            "a text layer with no text"
        );
        assert_eq!(
            text_layers_text(&doc, &[text, empty]).as_deref(),
            Some("Hi\n"),
            "an empty layer beside a text one is still a line"
        );
    }
}
