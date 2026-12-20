//! Home projects: the project library on the home screen.
//!
//! Ported from figcraft's `ui-egui/src/home/home_projects.rs`: the same pages
//! (All projects, All folders, Favorites, a folder's own page), the same Type
//! filter, filter text, ordering, empty states, menus and dialogs, drawn with
//! GPUI instead of egui.
//!
//! # Where the data comes from
//!
//! Spool keeps no project library yet. The shell feeds the list as plain data
//! ([`ProjectsModel`]: folders, files, favorites and the page in front); this
//! module only groups, filters, sorts and draws it. When the library lands it
//! fills the same type, and the section does not change.
//!
//! # The model
//!
//! 1:1 with the reference: [`KindFilter`] is the Type menu, [`Page`] is the
//! page shown, [`ProjectsModel::contents`] is what a page lists before the
//! filters, [`ProjectsModel::visible`] applies the Type filter, the page's
//! filter text and the sort, and [`ProjectsModel::empty_state`] is what a page
//! with nothing to show says. Folders sort by name or creation, files by the
//! recent-files order ([`home_recents::sorted`]), and names compare without
//! case.
//!
//! # What is not here
//!
//! The reference's drag-and-drop, file pictures, the sidebar's Favorites, the
//! home search, and the questions about a library another window changed are
//! separate slices. The browser-only `available()` check has no meaning in
//! Spool's native build.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;

use figcraft_doc::FileKind;
use gpui::{
    div, prelude::*, px, rgb, svg, AnyElement, ClickEvent, Context, Div, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, SharedString, Stateful,
};

use crate::engine::home_recents::{self, FileMark, Shown, Sort, SortKey, Stat};
use crate::theme;

/// The preferences key for the library pages' grid or list (one for all of
/// them).
pub const VIEW_KEY: &str = "projects";

/// What a library page shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Folders,
    Design,
    Board,
}

impl KindFilter {
    /// Every kind, in the Type menu's order.
    pub const ALL: [KindFilter; 4] = [
        KindFilter::All,
        KindFilter::Folders,
        KindFilter::Design,
        KindFilter::Board,
    ];

    /// The id the preferences and automation use.
    pub fn id(self) -> &'static str {
        match self {
            KindFilter::All => "all",
            KindFilter::Folders => "folders",
            KindFilter::Design => "design",
            KindFilter::Board => "board",
        }
    }

    pub fn parse(id: &str) -> Option<KindFilter> {
        KindFilter::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The Type menu's word.
    pub fn label(self) -> &'static str {
        match self {
            KindFilter::All => "All types",
            KindFilter::Folders => "Folders",
            KindFilter::Design => "Design files",
            KindFilter::Board => "Boards",
        }
    }

    /// Whether folders show under this filter.
    pub fn folders(self) -> bool {
        matches!(self, KindFilter::All | KindFilter::Folders)
    }

    /// Whether files show under this filter.
    pub fn files(self) -> bool {
        self != KindFilter::Folders
    }
}

/// Cards or a table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Grid,
    List,
}

impl View {
    /// The id the preferences and automation use.
    pub fn id(self) -> &'static str {
        match self {
            View::Grid => "grid",
            View::List => "list",
        }
    }

    pub fn parse(id: &str) -> Option<View> {
        [View::Grid, View::List].into_iter().find(|v| v.id() == id)
    }
}

/// The library page the home screen shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    All,
    Folders,
    Favorites,
    /// A folder's own page, by id.
    Folder(String),
}

/// A folder of the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderEntry {
    pub id: String,
    pub name: String,
    /// Seconds since 1970, when the platform kept it; 0 when unknown.
    pub created: u64,
}

/// A file of the library, in a folder or in none.
#[derive(Clone, Debug)]
pub struct FileEntry {
    /// The file's name, path, dates and kind, as the recent files show them.
    pub shown: Shown,
    /// The folder it is in.
    pub folder: Option<String>,
}

impl FileEntry {
    /// A library file at `path`, in `folder`, with what the shell read of it.
    pub fn new(path: &str, folder: Option<String>, stat: Option<Stat>) -> FileEntry {
        FileEntry {
            shown: Shown::new(path, stat),
            folder,
        }
    }

    pub fn path(&self) -> &str {
        &self.shown.path
    }

    pub fn name(&self) -> &str {
        &self.shown.name
    }
}

/// A folder or a file marked in Favorites.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Favorite {
    Folder(String),
    File(String),
}

/// The library as the shell hands it over.
#[derive(Clone, Debug, Default)]
pub struct ProjectsModel {
    pub folders: Vec<FolderEntry>,
    pub files: Vec<FileEntry>,
    pub favorites: Vec<Favorite>,
    /// The page in front.
    pub page: Page,
}

impl ProjectsModel {
    /// The folder called `id`, when it exists.
    pub fn folder(&self, id: &str) -> Option<&FolderEntry> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// The name of folder `id`, or nothing when it is gone.
    pub fn folder_name(&self, id: &str) -> &str {
        self.folder(id).map_or("", |f| f.name.as_str())
    }

    /// The file at `path`, when it is in the library.
    pub fn file(&self, path: &str) -> Option<&FileEntry> {
        self.files.iter().find(|f| f.shown.path == path)
    }

    /// Whether `favorite` is marked.
    pub fn is_favorite(&self, favorite: &Favorite) -> bool {
        self.favorites.contains(favorite)
    }

    /// How many files are in folder `id`.
    pub fn count_in(&self, id: &str) -> usize {
        self.files
            .iter()
            .filter(|f| f.folder.as_deref() == Some(id))
            .count()
    }

    /// Every folder, by name without case.
    pub fn sorted_folders(&self) -> Vec<&FolderEntry> {
        let mut folders: Vec<&FolderEntry> = self.folders.iter().collect();
        folders.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        folders
    }

    /// What a page lists before the filters: its folders' ids and its files'
    /// paths.
    pub fn contents(&self, page: &Page, kind: KindFilter) -> (Vec<String>, Vec<String>) {
        let every_folder = || self.sorted_folders().iter().map(|f| f.id.clone()).collect();
        match page {
            Page::All => {
                // Folders show here only when asked for (Type ▸ Folders).
                let folders = if kind == KindFilter::Folders {
                    every_folder()
                } else {
                    Vec::new()
                };
                let files = self.files.iter().map(|f| f.path().to_string()).collect();
                (folders, files)
            }
            Page::Folders => (every_folder(), Vec::new()),
            Page::Favorites => {
                let mut folders = Vec::new();
                let mut files = Vec::new();
                for favorite in &self.favorites {
                    match favorite {
                        Favorite::Folder(id) => folders.push(id.clone()),
                        Favorite::File(path) => files.push(path.clone()),
                    }
                }
                (folders, files)
            }
            Page::Folder(id) => {
                let files = self
                    .files
                    .iter()
                    .filter(|f| f.folder.as_deref() == Some(id.as_str()))
                    .map(|f| f.path().to_string())
                    .collect();
                (Vec::new(), files)
            }
        }
    }

    /// The page's title: "All projects", "All folders", "Favorites", or the
    /// folder's name.
    pub fn page_title(&self, page: &Page) -> String {
        match page {
            Page::All => "All projects".to_string(),
            Page::Folders => "All folders".to_string(),
            Page::Favorites => "Favorites".to_string(),
            Page::Folder(id) => self.folder_name(id).to_string(),
        }
    }

    /// "3 files" under a folder's name.
    pub fn folder_detail(&self, id: &str) -> String {
        counted(self.count_in(id), "file")
    }

    /// The folders and files a page shows, in order: the Type filter, the
    /// filter text and the sort applied.
    pub fn visible(&self, state: &ProjectsState) -> Visible<'_> {
        let query = state.filter.trim().to_lowercase();
        let (folder_ids, paths) = self.contents(&self.page, state.kind);
        let folder_hit = |id: &str| {
            query.is_empty()
                || self
                    .folder(id)
                    .is_some_and(|f| f.name.to_lowercase().contains(&query))
        };
        let mut folders: Vec<&FolderEntry> = if state.kind.folders() {
            folder_ids
                .iter()
                .filter_map(|id| self.folder(id))
                .filter(|f| folder_hit(&f.id))
                .collect()
        } else {
            Vec::new()
        };
        sort_folders(&mut folders, state.sort);
        let mut files: Vec<&FileEntry> = paths.iter().filter_map(|p| self.file(p)).collect();
        files.retain(|f| {
            state.kind.files()
                && kind_matches(state.kind, f.shown.kind)
                && (query.is_empty()
                    || f.shown.name.to_lowercase().contains(&query)
                    || f.folder
                        .as_deref()
                        .is_some_and(|id| self.folder_name(id).to_lowercase().contains(&query)))
        });
        sort_files(&mut files, state.sort);
        Visible { folders, files }
    }

    /// The line above the list: "3 files", "2 folders", "2 folders · 3 files".
    pub fn count_label(&self, state: &ProjectsState) -> String {
        let visible = self.visible(state);
        match (visible.folders.len(), visible.files.len()) {
            (0, n) => counted(n, "file"),
            (n, 0) => counted(n, "folder"),
            (folders, files) => format!(
                "{} · {}",
                counted(folders, "folder"),
                counted(files, "file")
            ),
        }
    }

    /// What a page with nothing to show says, and whether a filter hid
    /// everything. `None` while there is something to show.
    pub fn empty_state(&self, state: &ProjectsState) -> Option<EmptyState> {
        if !self.visible(state).is_empty() {
            return None;
        }
        let filtered = !state.filter.trim().is_empty() || state.kind != KindFilter::All;
        let (title, line) = if filtered {
            (
                "Nothing here matches",
                "Try another filter, or show all types.",
            )
        } else {
            match &self.page {
                Page::All => (
                    "No projects yet",
                    "Files you open or save show up here, and stay here when they leave Recents.",
                ),
                Page::Folders => (
                    "No folders yet",
                    "Make a folder for each client, then drag files onto it.",
                ),
                Page::Favorites => (
                    "No favorites yet",
                    "Add folders and files here from their menus.",
                ),
                Page::Folder(_) => (
                    "This folder is empty",
                    "Drag files here, or choose Move to folder in a file's menu.",
                ),
            }
        };
        Some(EmptyState {
            title,
            line,
            filtered,
        })
    }
}

/// The folders and files a page shows, in order.
#[derive(Debug, Default)]
pub struct Visible<'a> {
    pub folders: Vec<&'a FolderEntry>,
    pub files: Vec<&'a FileEntry>,
}

impl Visible<'_> {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.files.is_empty()
    }
}

/// What a page with nothing to show says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmptyState {
    pub title: &'static str,
    pub line: &'static str,
    /// A filter hid everything, so clearing it is offered.
    pub filtered: bool,
}

/// `n` and `unit`, singular at one: "1 file", "2 files".
fn counted(n: usize, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}

/// `folders` in `sort` order: by name, or by when they were made.
pub fn sort_folders(folders: &mut [&FolderEntry], sort: Sort) {
    folders.sort_by(|a, b| {
        let o = match sort.key {
            SortKey::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            _ => a
                .created
                .cmp(&b.created)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
        };
        if sort.descending {
            o.reverse()
        } else {
            o
        }
    });
}

/// `files` in `sort` order, by the order the recent files use.
fn sort_files(files: &mut [&FileEntry], sort: Sort) {
    let order: Vec<Shown> =
        home_recents::sorted(files.iter().map(|f| f.shown.clone()).collect(), sort);
    let rank: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, shown)| (shown.path.as_str(), i))
        .collect();
    files.sort_by_key(|f| {
        rank.get(f.shown.path.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
}

/// Whether a file of kind `kind` shows under `filter`.
pub fn kind_matches(filter: KindFilter, kind: FileKind) -> bool {
    match filter {
        KindFilter::All => true,
        KindFilter::Folders => false,
        KindFilter::Design => kind == FileKind::Design,
        KindFilter::Board => kind == FileKind::Board,
    }
}

/// The library's view state: filters, order, selection, the open menu and the
/// open dialog.
#[derive(Clone, Debug)]
pub struct ProjectsState {
    pub kind: KindFilter,
    /// The filter typed on a library page (the page's own items only), as
    /// typed.
    pub filter: String,
    pub sort: Sort,
    pub view: View,
    /// The selected row's key: `folder:<id>` or `file:<path>`.
    pub selected: Option<String>,
    /// The sidebar's Favorites folded away.
    pub favorites_closed: bool,
    /// The menu open, if any.
    pub menu: Option<Menu>,
    /// The dialog open, if any.
    pub dialog: Option<Dialog>,
    /// The keyboard focus the list takes; made once, when first drawn.
    focus: Option<FocusHandle>,
    /// The filter field's focus; made once.
    filter_focus: Option<FocusHandle>,
    /// The dialog's name field's focus; made once.
    dialog_focus: Option<FocusHandle>,
}

impl Default for ProjectsState {
    fn default() -> Self {
        ProjectsState {
            kind: KindFilter::All,
            filter: String::new(),
            sort: Sort::default(),
            view: View::Grid,
            selected: None,
            favorites_closed: false,
            menu: None,
            dialog: None,
            focus: None,
            filter_focus: None,
            dialog_focus: None,
        }
    }
}

impl ProjectsState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Clear the filter text and the Type filter, as "Clear filters" does.
    pub fn clear_filters(&mut self) {
        self.filter.clear();
        self.kind = KindFilter::All;
    }

    /// Close every menu and dialog.
    pub fn close_overlays(&mut self) {
        self.menu = None;
        self.dialog = None;
    }
}

/// A menu open on the page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Menu {
    /// A folder's menu.
    Folder(String),
    /// A file's menu.
    File(String),
    /// A file's Move to folder submenu.
    MoveTo(String),
    /// The Type menu.
    Kind,
    /// The sort menu.
    Sort,
}

/// A dialog of the library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dialog {
    /// A new folder; `files` go in it once it is made.
    NewFolder {
        name: String,
        files: Vec<String>,
    },
    Rename {
        id: String,
        name: String,
    },
    Delete {
        id: String,
    },
    /// Remove files from the library (they stay on disk).
    Forget {
        paths: Vec<String>,
    },
}

impl Dialog {
    /// The dialog's title.
    pub fn title(&self) -> &'static str {
        match self {
            Dialog::NewFolder { .. } => "New folder",
            Dialog::Rename { .. } => "Rename folder",
            Dialog::Delete { .. } => "Delete folder",
            Dialog::Forget { .. } => "Remove from projects",
        }
    }
}

// ---------------------------------------------------------------------------
// The drawing
// ---------------------------------------------------------------------------

/// The gap between cards, across and down.
pub const GAP: f32 = 32.0;
/// The narrowest a card gets.
pub const CARD_MIN: f32 = 260.0;
/// The footer under a card's picture: its icon, name and detail.
const FOOTER_H: f32 = 58.0;
/// A list row, and the table's header.
const ROW_H: f32 = 44.0;
const HEADER_H: f32 = 32.0;
/// A field's height.
const FIELD_H: f32 = 28.0;
/// The date columns' width in the table.
const DATE_W: f32 = 180.0;
/// The Type column's width in the table.
const TYPE_W: f32 = 110.0;
/// The Folder column's width in the table.
const FOLDER_W: f32 = 170.0;

/// A card `width` wide: its picture's height (16:9) and its whole height.
pub fn card_heights(width: f32) -> (f32, f32) {
    let picture = (width * 9.0 / 16.0).round();
    (picture, picture + FOOTER_H)
}

/// A favorite turned on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    On,
    Off,
}

impl Toggle {
    /// The change that flips `on`.
    pub fn flip(on: bool) -> Toggle {
        if on {
            Toggle::Off
        } else {
            Toggle::On
        }
    }

    /// Whether the favorite ends up marked.
    pub fn wanted(self) -> bool {
        matches!(self, Toggle::On)
    }
}

/// One key in the list, in drawing order: a folder first, then the files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Folder(String),
    File(String),
}

impl Item {
    /// The key the selection and the state store: `folder:<id>` or
    /// `file:<path>`.
    pub fn key(&self) -> String {
        match self {
            Item::Folder(id) => format!("folder:{id}"),
            Item::File(path) => format!("file:{path}"),
        }
    }
}

/// The keys of a page's rows, in drawing order.
pub fn item_keys(visible: &Visible<'_>) -> Vec<Item> {
    let mut items: Vec<Item> = visible
        .folders
        .iter()
        .map(|f| Item::Folder(f.id.clone()))
        .collect();
    items.extend(
        visible
            .files
            .iter()
            .map(|f| Item::File(f.path().to_string())),
    );
    items
}

/// The keys the page's list answers: arrows move the selection, Enter opens
/// the selected row, Escape closes a menu or dialog.
fn on_section_key<T: ProjectsHost>(
    host: &mut T,
    event: &KeyDownEvent,
    keys: &[Item],
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) {
    let key = event.keystroke.key.as_str();
    if event.keystroke.modifiers.platform
        || event.keystroke.modifiers.control
        || event.keystroke.modifiers.alt
    {
        return;
    }
    let selected = state.borrow().selected.clone();
    let index = selected
        .as_ref()
        .and_then(|s| keys.iter().position(|i| i.key() == *s));
    match key {
        "escape" => {
            state.borrow_mut().close_overlays();
            cx.notify();
            cx.stop_propagation();
        }
        "up" | "down" => {
            if keys.is_empty() {
                return;
            }
            let step: isize = if key == "down" { 1 } else { -1 };
            let next = match index {
                Some(i) => (i as isize + step).rem_euclid(keys.len() as isize) as usize,
                None if step > 0 => 0,
                None => keys.len() - 1,
            };
            state.borrow_mut().selected = Some(keys[next].key());
            cx.notify();
            cx.stop_propagation();
        }
        "enter" => {
            let Some(i) = index else { return };
            match &keys[i] {
                Item::Folder(id) => {
                    let id = id.clone();
                    host.show_page(Page::Folder(id), cx);
                }
                Item::File(path) => {
                    let path = path.clone();
                    host.open_project(&path, cx);
                }
            }
            cx.stop_propagation();
        }
        _ => {}
    }
}

/// What a surface that hosts the project library must be able to do.
///
/// The section draws and asks; the surface owns the library and the disk.
pub trait ProjectsHost: Sized + 'static {
    /// Open the project file at `path`.
    fn open_project(&mut self, path: &str, cx: &mut Context<Self>);
    /// Show `page` (a folder's page, back to the folders, a favorite).
    fn show_page(&mut self, page: Page, cx: &mut Context<Self>);
    /// The order the library should use from now on.
    fn set_projects_sort(&mut self, sort: Sort, cx: &mut Context<Self>);
    /// Cards or a table, from now on.
    fn set_projects_view(&mut self, view: View, cx: &mut Context<Self>);
    /// Add `favorite` to Favorites, or take it out.
    fn favorite(&mut self, favorite: Favorite, change: Toggle, cx: &mut Context<Self>);
    /// Put `paths` in `folder` (`None`: in no folder).
    fn move_files(&mut self, paths: &[String], folder: Option<&str>, cx: &mut Context<Self>);
    /// Make a folder called `name` and put `files` in it.
    fn create_folder(&mut self, name: &str, files: &[String], cx: &mut Context<Self>);
    /// Rename folder `id`.
    fn rename_folder(&mut self, id: &str, name: &str, cx: &mut Context<Self>);
    /// Delete folder `id`; its files stay in the library.
    fn delete_folder(&mut self, id: &str, cx: &mut Context<Self>);
    /// Remove `paths` from the library; they stay on disk.
    fn remove_files(&mut self, paths: &[String], cx: &mut Context<Self>);
    /// Pick a file and add it to `folder` (`None`: to no folder).
    fn add_file(&mut self, folder: Option<&str>, cx: &mut Context<Self>);
    /// Pick where the file known as `path` is now.
    fn locate_file(&mut self, path: &str, cx: &mut Context<Self>);
}

/// A 16×16 glyph as an SVG element, painted `color` at `size` points.
fn glyph(body: &str, color: u32, size: f32) -> gpui::Svg {
    let doc = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" width=\"16\" height=\"16\">{body}</svg>"
    );
    svg()
        .data(doc.as_bytes())
        .w(px(size))
        .h(px(size))
        .text_color(rgb(color))
}

/// The folder glyph on the 16×16 grid.
const FOLDER_GLYPH: &str = "<path d=\"M2 4.5h4.2l1.4 1.7H14v7.3H2Z\" fill=\"none\" stroke=\"#000\" stroke-width=\"1.2\" stroke-linejoin=\"round\"/>";

/// The star that marks a favorite.
fn star() -> Div {
    div()
        .text_size(px(10.0))
        .text_color(rgb(theme::tokens_now().accent))
        .child("★")
}

/// A file-type mark: a rounded square with the file's glyph on it.
fn file_mark(file: &Shown, size: f32) -> Div {
    let mark = FileMark::of(file);
    let (bg, fg, glyph_size) = match mark {
        FileMark::Design | FileMark::Board => (
            theme::tokens_now().accent,
            theme::tokens_now().bg,
            size * 0.625,
        ),
        _ => (
            theme::tokens_now().hover,
            theme::tokens_now().text_secondary,
            size * 0.75,
        ),
    };
    div()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded_sm()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(bg))
        .child(glyph(mark.body(), fg, glyph_size))
}

/// A line of secondary text.
fn label(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(11.5))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text.into())
}

/// A group's heading in a menu.
fn menu_heading(text: &str) -> Div {
    div()
        .h(px(22.0))
        .flex()
        .items_center()
        .px(px(8.0))
        .text_size(px(10.5))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text.to_owned())
}

/// How much a button stands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emphasis {
    /// The default quiet button.
    Quiet,
    /// The one action of the row.
    Primary,
    /// A choice that is on.
    Chosen,
}

/// One small button: quiet, the row's main action, or a choice that is on.
fn button<T: ProjectsHost>(
    id: &'static str,
    text: String,
    emphasis: Emphasis,
    enabled: bool,
    cx: &mut Context<T>,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
) -> Stateful<Div> {
    let (ink, fill) = if !enabled {
        (theme::tokens_now().text_tertiary, theme::tokens_now().field)
    } else {
        match emphasis {
            Emphasis::Quiet => (theme::tokens_now().text, theme::tokens_now().field),
            Emphasis::Primary => (theme::tokens_now().bg, theme::tokens_now().accent),
            Emphasis::Chosen => (theme::tokens_now().text, theme::tokens_now().hover),
        }
    };
    let mut out = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(26.0))
        .px(px(10.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_size(px(12.0))
        .text_color(rgb(ink))
        .bg(rgb(fill))
        .child(text);
    if enabled {
        out = out
            .cursor_pointer()
            .hover(|style| style.opacity(0.85))
            .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)));
    }
    out
}

/// One row of a menu: a check mark when it is the choice, its label, and what
/// it does.
fn menu_item<T: ProjectsHost>(
    id: String,
    text: String,
    checked: bool,
    action: MenuAction,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let shared = Rc::clone(state);
    let debug = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .h(px(24.0))
        .flex()
        .items_center()
        .gap_1()
        .px(px(8.0))
        .rounded_sm()
        .text_size(px(11.5))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(div().w(px(12.0)).child(if checked { "✓" } else { "" }))
        .child(text)
        .on_click(cx.listener(move |host, _, _, cx| {
            apply_menu(host, &shared, action.clone(), cx);
        }))
}

/// What choosing a menu row does.
#[derive(Clone, Debug)]
enum MenuAction {
    OpenFolder(String),
    OpenFile(String),
    Favorite(Favorite, Toggle),
    MoveTo(Vec<String>, Option<String>),
    NewFolderFor(Vec<String>),
    RenameFolder { id: String, name: String },
    DeleteFolder(String),
    Locate(String),
    Forget(Vec<String>),
    Kind(KindFilter),
    Sort(Sort),
    Submenu(Menu),
}

/// Do what a menu row was chosen for.
fn apply_menu<T: ProjectsHost>(
    host: &mut T,
    state: &Rc<RefCell<ProjectsState>>,
    action: MenuAction,
    cx: &mut Context<T>,
) {
    state.borrow_mut().menu = None;
    match action {
        MenuAction::OpenFolder(id) => host.show_page(Page::Folder(id), cx),
        MenuAction::OpenFile(path) => host.open_project(&path, cx),
        MenuAction::Favorite(favorite, change) => host.favorite(favorite, change, cx),
        MenuAction::MoveTo(paths, folder) => {
            host.move_files(&paths, folder.as_deref(), cx);
        }
        MenuAction::NewFolderFor(files) => {
            state.borrow_mut().dialog = Some(Dialog::NewFolder {
                name: String::new(),
                files,
            });
            cx.notify();
        }
        MenuAction::RenameFolder { id, name } => {
            state.borrow_mut().dialog = Some(Dialog::Rename { id, name });
            cx.notify();
        }
        MenuAction::DeleteFolder(id) => {
            state.borrow_mut().dialog = Some(Dialog::Delete { id });
            cx.notify();
        }
        MenuAction::Locate(path) => host.locate_file(&path, cx),
        MenuAction::Forget(paths) => {
            state.borrow_mut().dialog = Some(Dialog::Forget { paths });
            cx.notify();
        }
        MenuAction::Kind(kind) => {
            state.borrow_mut().kind = kind;
            cx.notify();
        }
        MenuAction::Sort(sort) => {
            state.borrow_mut().sort = sort;
            host.set_projects_sort(sort, cx);
            cx.notify();
        }
        MenuAction::Submenu(menu) => {
            state.borrow_mut().menu = Some(menu);
            cx.notify();
        }
    }
}

/// The keyboard focus the list takes, made once and kept: a focus handle
/// belongs to the window it was made in.
fn focus_of<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> FocusHandle {
    let existing = state.borrow().focus.clone();
    if let Some(focus) = existing {
        return focus;
    }
    let focus = cx.focus_handle();
    state.borrow_mut().focus = Some(focus.clone());
    focus
}

/// The filter field's focus, made once.
fn filter_focus_of<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> FocusHandle {
    let existing = state.borrow().filter_focus.clone();
    if let Some(focus) = existing {
        return focus;
    }
    let focus = cx.focus_handle();
    state.borrow_mut().filter_focus = Some(focus.clone());
    focus
}

/// The dialog name field's focus, made once.
fn dialog_focus_of<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> FocusHandle {
    let existing = state.borrow().dialog_focus.clone();
    if let Some(focus) = existing {
        return focus;
    }
    let focus = cx.focus_handle();
    state.borrow_mut().dialog_focus = Some(focus.clone());
    focus
}

/// The library pages: a heading (a breadcrumb for a folder), their toolbar,
/// their folders and files, and what to do when there is nothing to show.
pub fn section<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    now: u64,
    cx: &mut Context<T>,
) -> AnyElement {
    let visible = {
        let st = state.borrow();
        model.visible(&st)
    };
    let keys = item_keys(&visible);
    {
        let mut st = state.borrow_mut();
        if st
            .selected
            .as_ref()
            .is_some_and(|s| !keys.iter().any(|i| i.key() == *s))
        {
            st.selected = None;
        }
    }
    let focus = focus_of(state, cx);
    let key_state = Rc::clone(state);
    let mut column = div()
        .id("home-projects")
        .debug_selector(|| "home-projects".to_owned())
        .relative()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w_full()
        .h_full()
        .px(px(14.0))
        .py(px(12.0))
        .track_focus(&focus)
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            on_section_key(host, event, &keys, &key_state, cx);
        }));
    column = column.child(header(model, state, cx));
    column = column.child(toolbar(model, state, cx));
    column = column.child(body(model, state, &visible, now, cx));
    column = column.child(menu_panel(model, state, cx));
    column = column.child(dialog(model, state, cx));
    column.into_any_element()
}

/// The page's title (with a way back to All folders on a folder's page) and
/// its buttons: New folder and Add file.
fn header<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Div {
    let page = model.page.clone();
    let title = model.page_title(&page);
    let mut column = div().flex().flex_col().gap(px(6.0));
    if let Page::Folder(_) = &page {
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id("home-projects-crumb-root")
                        .debug_selector(|| "home-projects-crumb-root".to_owned())
                        .text_size(px(12.0))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .cursor_pointer()
                        .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                        .child("All folders")
                        .on_click(cx.listener(|host, _, _, cx| host.show_page(Page::Folders, cx))),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child("›"),
                ),
        );
    }
    let mut title_row = div().flex().items_center().gap_2().h(px(32.0)).child(
        div()
            .text_size(px(18.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::tokens_now().text))
            .child(title),
    );
    if let Page::Folder(id) = &page {
        let id = id.clone();
        if model.is_favorite(&Favorite::Folder(id.clone())) {
            title_row = title_row.child(star());
        }
        let shared = Rc::clone(state);
        let menu_id = id.clone();
        title_row = title_row.child(
            div()
                .id(SharedString::from(format!(
                    "home-projects-folder-menu-{id}"
                )))
                .debug_selector(move || format!("home-projects-folder-menu-{id}"))
                .flex()
                .items_center()
                .justify_center()
                .w(px(24.0))
                .h(px(24.0))
                .rounded_md()
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child("▾")
                .on_click(cx.listener(move |_host, _, _, cx| {
                    shared.borrow_mut().menu = Some(Menu::Folder(menu_id.clone()));
                    cx.notify();
                })),
        );
    }
    title_row = title_row.child(div().flex_1());
    if matches!(page, Page::All | Page::Folders) {
        let shared = Rc::clone(state);
        title_row = title_row.child(button(
            "home-projects-new-folder",
            "New folder".to_string(),
            Emphasis::Primary,
            true,
            cx,
            move |_host, cx| {
                shared.borrow_mut().dialog = Some(Dialog::NewFolder {
                    name: String::new(),
                    files: Vec::new(),
                });
                cx.notify();
            },
        ));
    }
    let folder = match &page {
        Page::Folder(id) => Some(id.clone()),
        _ => None,
    };
    title_row = title_row.child(button(
        "home-projects-add-file",
        "Add file…".to_string(),
        Emphasis::Quiet,
        true,
        cx,
        move |host, cx| host.add_file(folder.as_deref(), cx),
    ));
    column.child(title_row)
}

/// The counted line, the grid/list choice, the sort and Type menus and the
/// filter field.
fn toolbar<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Div {
    let (count, view, sort, kind) = {
        let st = state.borrow();
        (model.count_label(&st), st.view, st.sort, st.kind)
    };
    let mut row = div()
        .flex()
        .items_center()
        .gap_2()
        .h(px(FIELD_H))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(count),
        )
        .child(div().flex_1());
    for each in [View::Grid, View::List] {
        let shared = Rc::clone(state);
        let active = view == each;
        let label = if each == View::Grid { "Grid" } else { "List" };
        row = row.child(button(
            if each == View::Grid {
                "home-projects-view-grid"
            } else {
                "home-projects-view-list"
            },
            label.to_string(),
            if active {
                Emphasis::Chosen
            } else {
                Emphasis::Quiet
            },
            true,
            cx,
            move |host, cx| {
                shared.borrow_mut().view = each;
                host.set_projects_view(each, cx);
                cx.notify();
            },
        ));
    }
    {
        let shared = Rc::clone(state);
        row = row.child(button(
            "home-projects-sort",
            sort.key.label().to_string(),
            Emphasis::Quiet,
            true,
            cx,
            move |_host, cx| {
                shared.borrow_mut().menu = Some(Menu::Sort);
                cx.notify();
            },
        ));
    }
    {
        let shared = Rc::clone(state);
        row = row.child(button(
            "home-projects-kind",
            kind.label().to_string(),
            Emphasis::Quiet,
            true,
            cx,
            move |_host, cx| {
                shared.borrow_mut().menu = Some(Menu::Kind);
                cx.notify();
            },
        ));
    }
    row = row.child(filter_field(state, cx));
    row
}

/// The filter field: the page's own items only, Escape clears it.
fn filter_field<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let focus = filter_focus_of(state, cx);
    let click_focus = focus.clone();
    let text = state.borrow().filter.clone();
    let empty = text.is_empty();
    let shared = Rc::clone(state);
    div()
        .id("home-projects-filter")
        .debug_selector(|| "home-projects-filter".to_owned())
        .flex()
        .items_center()
        .h(px(FIELD_H))
        .w(px(180.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_size(px(12.0))
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .track_focus(&focus)
        .on_key_down(
            cx.listener(move |_host, event: &KeyDownEvent, _window, cx| {
                let key = event.keystroke.key.as_str();
                let typed =
                    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                        None
                    } else {
                        event
                            .keystroke
                            .key_char
                            .clone()
                            .or_else(|| (key.chars().count() == 1).then(|| key.to_owned()))
                    };
                let mut st = shared.borrow_mut();
                match (key, typed) {
                    ("escape", _) => st.filter.clear(),
                    ("backspace", _) => {
                        st.filter.pop();
                    }
                    ("space", _) => st.filter.push(' '),
                    (_, Some(text)) => st.filter.push_str(&text),
                    _ => return,
                }
                drop(st);
                cx.stop_propagation();
                cx.notify();
            }),
        )
        .on_click(cx.listener(move |_host, _, window, cx| {
            click_focus.focus(window, cx);
            cx.notify();
        }))
        .child(if empty {
            "Filter this page".to_string()
        } else {
            text
        })
}

/// The open menu, as a panel over the page.
///
/// The reference opens these at the pointer or under their row; GPUI draws
/// them in one place, at the page's top right, holding the same rows and doing
/// the same things.
fn menu_panel<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(menu) = state.borrow().menu.clone() else {
        return div().into_any_element();
    };
    let mut panel = div()
        .id("home-projects-menu")
        .debug_selector(|| "home-projects-menu".to_owned())
        .absolute()
        .top(px(96.0))
        .right(px(16.0))
        .w(px(240.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .p(px(4.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    match menu {
        Menu::Kind => {
            for kind in KindFilter::ALL {
                let checked = state.borrow().kind == kind;
                panel = panel.child(menu_item(
                    format!("home-projects-menu-kind-{}", kind.id()),
                    kind.label().to_string(),
                    checked,
                    MenuAction::Kind(kind),
                    state,
                    cx,
                ));
            }
        }
        Menu::Sort => {
            let sort = state.borrow().sort;
            let with_created = model
                .files
                .iter()
                .any(|f| f.shown.stat.is_some_and(|s| s.created.is_some()));
            panel = panel.child(menu_heading("Sort by"));
            for key in SortKey::ALL
                .into_iter()
                .filter(|k| *k != SortKey::Created || with_created)
            {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-sort-{}", key.id()),
                    key.label().to_string(),
                    sort.key == key,
                    MenuAction::Sort(Sort {
                        key,
                        ..Sort::by(key)
                    }),
                    state,
                    cx,
                ));
            }
            panel = panel.child(div().h(px(1.0)).bg(rgb(theme::tokens_now().border)));
            panel = panel.child(menu_heading("Order"));
            let (first, second) = if sort.key == SortKey::Name {
                ("A to Z", "Z to A")
            } else {
                ("Oldest first", "Newest first")
            };
            for (descending, text) in [(false, first), (true, second)] {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-order-{descending}"),
                    text.to_string(),
                    sort.descending == descending,
                    MenuAction::Sort(Sort { descending, ..sort }),
                    state,
                    cx,
                ));
            }
        }
        Menu::Folder(id) => {
            let favorite = model.is_favorite(&Favorite::Folder(id.clone()));
            panel = panel.child(menu_item(
                format!("home-projects-menu-open-{id}"),
                "Open".to_string(),
                false,
                MenuAction::OpenFolder(id.clone()),
                state,
                cx,
            ));
            panel = panel.child(menu_item(
                format!("home-projects-menu-rename-{id}"),
                "Rename…".to_string(),
                false,
                MenuAction::RenameFolder {
                    id: id.clone(),
                    name: model.folder_name(&id).to_string(),
                },
                state,
                cx,
            ));
            panel = panel.child(menu_item(
                format!("home-projects-menu-favorite-{id}"),
                if favorite {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                }
                .to_string(),
                false,
                MenuAction::Favorite(Favorite::Folder(id.clone()), Toggle::flip(favorite)),
                state,
                cx,
            ));
            panel = panel.child(div().h(px(1.0)).bg(rgb(theme::tokens_now().border)));
            panel = panel.child(menu_item(
                format!("home-projects-menu-delete-{id}"),
                "Delete folder…".to_string(),
                false,
                MenuAction::DeleteFolder(id),
                state,
                cx,
            ));
        }
        Menu::File(path) => {
            let favorite = model.is_favorite(&Favorite::File(path.clone()));
            let entry = model.file(&path);
            let folder = entry.and_then(|f| f.folder.clone());
            let missing = entry.and_then(|f| f.shown.stat).is_some_and(|s| !s.exists);
            panel = panel.child(menu_item(
                format!("home-projects-menu-file-open-{path}"),
                "Open".to_string(),
                false,
                MenuAction::OpenFile(path.clone()),
                state,
                cx,
            ));
            panel = panel.child(menu_item(
                format!("home-projects-menu-file-favorite-{path}"),
                if favorite {
                    "Remove from favorites"
                } else {
                    "Add to favorites"
                }
                .to_string(),
                false,
                MenuAction::Favorite(Favorite::File(path.clone()), Toggle::flip(favorite)),
                state,
                cx,
            ));
            panel = panel.child(menu_item(
                format!("home-projects-menu-file-move-{path}"),
                "Move to folder".to_string(),
                false,
                MenuAction::Submenu(Menu::MoveTo(path.clone())),
                state,
                cx,
            ));
            if folder.is_some() {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-file-unmove-{path}"),
                    "Remove from folder".to_string(),
                    false,
                    MenuAction::MoveTo(vec![path.clone()], None),
                    state,
                    cx,
                ));
            }
            if missing {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-file-locate-{path}"),
                    "Locate file…".to_string(),
                    false,
                    MenuAction::Locate(path.clone()),
                    state,
                    cx,
                ));
            }
            panel = panel.child(div().h(px(1.0)).bg(rgb(theme::tokens_now().border)));
            panel = panel.child(menu_item(
                format!("home-projects-menu-file-forget-{path}"),
                "Remove from projects…".to_string(),
                false,
                MenuAction::Forget(vec![path]),
                state,
                cx,
            ));
        }
        Menu::MoveTo(path) => {
            let current = model.file(&path).and_then(|f| f.folder.clone());
            panel = panel.child(menu_heading("Move to folder"));
            for folder in model.sorted_folders() {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-move-{}-{}", folder.id, path),
                    folder.name.clone(),
                    current.as_deref() == Some(folder.id.as_str()),
                    MenuAction::MoveTo(vec![path.clone()], Some(folder.id.clone())),
                    state,
                    cx,
                ));
            }
            panel = panel.child(div().h(px(1.0)).bg(rgb(theme::tokens_now().border)));
            panel = panel.child(menu_item(
                format!("home-projects-menu-move-new-{path}"),
                "New folder…".to_string(),
                false,
                MenuAction::NewFolderFor(vec![path.clone()]),
                state,
                cx,
            ));
            if current.is_some() {
                panel = panel.child(menu_item(
                    format!("home-projects-menu-move-none-{path}"),
                    "No folder".to_string(),
                    false,
                    MenuAction::MoveTo(vec![path], None),
                    state,
                    cx,
                ));
            }
        }
    }
    panel.into_any_element()
}

/// The page's folders and files, and the empty state.
fn body<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    visible: &Visible<'_>,
    now: u64,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let view = state.borrow().view;
    let mut out = div()
        .id("home-projects-body")
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll()
        .gap(px(12.0));
    if !visible.folders.is_empty() {
        out = out.child(match view {
            View::Grid => folder_grid(model, state, &visible.folders, cx),
            View::List => folder_list(model, state, &visible.folders, now, cx),
        });
    }
    if !visible.files.is_empty() {
        out = out.child(match view {
            View::Grid => file_grid(state, &visible.files, now, cx),
            View::List => file_list(model, state, &visible.files, now, cx),
        });
    }
    let empty = {
        let st = state.borrow();
        model.empty_state(&st)
    };
    if let Some(empty) = empty {
        out = out.child(empty_state(empty, state, cx));
    }
    out
}

/// The page's folders as cards.
fn folder_grid<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    folders: &[&FolderEntry],
    cx: &mut Context<T>,
) -> Div {
    let mut out = div().flex().flex_wrap().gap(px(GAP));
    for folder in folders {
        out = out.child(folder_card(model, state, folder, cx));
    }
    out
}

/// The page's folders as rows.
fn folder_list<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    folders: &[&FolderEntry],
    now: u64,
    cx: &mut Context<T>,
) -> Div {
    let mut out = div().flex().flex_col().w_full();
    for folder in folders {
        out = out.child(folder_row(model, state, folder, now, cx));
    }
    out
}

/// A folder's card: a click opens it, a right-click offers its menu.
fn folder_card<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    folder: &FolderEntry,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let (picture_h, card_h) = card_heights(CARD_MIN);
    let picture_h = (picture_h * 0.55).round();
    let card_h = card_h - card_heights(CARD_MIN).0 + picture_h;
    let detail = model.folder_detail(&folder.id);
    let favorite = model.is_favorite(&Favorite::Folder(folder.id.clone()));
    let open_id = folder.id.clone();
    let menu_id = folder.id.clone();
    let menu_state = Rc::clone(state);
    let debug = format!("home-projects-folder-{}", folder.id);
    div()
        .id(SharedString::from(debug.clone()))
        .debug_selector(move || debug.clone())
        .w(px(CARD_MIN))
        .h(px(card_h))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .bg(rgb(theme::tokens_now().panel))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _, _, cx| {
            host.show_page(Page::Folder(open_id.clone()), cx);
        }))
        .on_aux_click(cx.listener(move |_host, _, _window, cx| {
            menu_state.borrow_mut().menu = Some(Menu::Folder(menu_id.clone()));
            cx.notify();
        }))
        .child(
            div()
                .relative()
                .h(px(picture_h))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme::tokens_now().canvas))
                .child(glyph(
                    FOLDER_GLYPH,
                    theme::tokens_now().text_secondary,
                    40.0,
                ))
                .when(favorite, |d| {
                    d.child(div().absolute().top(px(8.0)).right(px(8.0)).child(star()))
                }),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .child(glyph(FOLDER_GLYPH, theme::tokens_now().text, 16.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::tokens_now().text))
                                .child(folder.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgb(theme::tokens_now().text_secondary))
                                .child(detail),
                        ),
                ),
        )
}

/// A folder's row: a click opens it, a right-click offers its menu.
fn folder_row<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    folder: &FolderEntry,
    now: u64,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let detail = model.folder_detail(&folder.id);
    let favorite = model.is_favorite(&Favorite::Folder(folder.id.clone()));
    let created = if folder.created > 0 {
        format!("Created {}", home_recents::ago(now, folder.created))
    } else {
        String::new()
    };
    let open_id = folder.id.clone();
    let menu_id = folder.id.clone();
    let menu_state = Rc::clone(state);
    let debug = format!("home-projects-folder-row-{}", folder.id);
    div()
        .id(SharedString::from(debug.clone()))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .h(px(ROW_H))
        .w_full()
        .px(px(8.0))
        .rounded_sm()
        .border_b_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _, _, cx| {
            host.show_page(Page::Folder(open_id.clone()), cx);
        }))
        .on_aux_click(cx.listener(move |_host, _, _window, cx| {
            menu_state.borrow_mut().menu = Some(Menu::Folder(menu_id.clone()));
            cx.notify();
        }))
        .child(div().w(px(32.0)).flex().justify_center().child(glyph(
            FOLDER_GLYPH,
            theme::tokens_now().text_secondary,
            16.0,
        )))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(folder.name.clone()),
        )
        .when(favorite, |d| d.child(div().mr_2().child(star())))
        .child(
            div()
                .w(px(80.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(detail),
        )
        .child(
            div()
                .w(px(DATE_W))
                .flex()
                .justify_end()
                .text_size(px(11.5))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(created),
        )
}

/// The page's files as cards.
fn file_grid<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    files: &[&FileEntry],
    now: u64,
    cx: &mut Context<T>,
) -> Div {
    let mut out = div().flex().flex_wrap().gap(px(GAP));
    for file in files {
        out = out.child(file_card(state, file, now, cx));
    }
    out
}

/// A file's card: a click selects it, a double-click opens it, a right-click
/// offers its menu.
fn file_card<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    file: &FileEntry,
    now: u64,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let (picture_h, card_h) = card_heights(CARD_MIN);
    let selected =
        state.borrow().selected.as_deref() == Some(format!("file:{}", file.path()).as_str());
    let detail = file.shown.detail(now);
    let path = file.path().to_string();
    let click_path = path.clone();
    let click_state = Rc::clone(state);
    let menu_path = path.clone();
    let menu_state = Rc::clone(state);
    let debug = format!("home-projects-file-{path}");
    div()
        .id(SharedString::from(debug.clone()))
        .debug_selector(move || debug.clone())
        .w(px(CARD_MIN))
        .h(px(card_h))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .rounded_lg()
        .overflow_hidden()
        .border_1()
        .border_color(rgb(if selected {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().border
        }))
        .bg(rgb(if selected {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().panel
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, event: &ClickEvent, _window, cx| {
            click_state.borrow_mut().selected = Some(format!("file:{click_path}"));
            if event.click_count() >= 2 {
                host.open_project(&click_path, cx);
            }
            cx.notify();
        }))
        .on_aux_click(cx.listener(move |_host, _, _window, cx| {
            menu_state.borrow_mut().menu = Some(Menu::File(menu_path.clone()));
            cx.notify();
        }))
        .child(
            div()
                .h(px(picture_h))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(theme::tokens_now().canvas))
                .child(file_mark(&file.shown, 28.0)),
        )
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .child(file_mark(&file.shown, 16.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .truncate()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme::tokens_now().text))
                                .child(file.name().to_string()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(rgb(theme::tokens_now().text_secondary))
                                .child(detail),
                        ),
                ),
        )
}

/// The table of the page's files.
fn file_list<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    files: &[&FileEntry],
    now: u64,
    cx: &mut Context<T>,
) -> Div {
    let with_created = files
        .iter()
        .any(|f| f.shown.stat.is_some_and(|s| s.created.is_some()));
    let mut out = div().flex().flex_col().w_full();
    out = out.child(file_header(state, with_created, cx));
    for file in files {
        out = out.child(file_row(model, state, file, now, with_created, cx));
    }
    out
}

/// The table's header: Name, Type, Folder, Last modified and Created (where
/// the platform keeps it). The date columns and Name sort.
fn file_header<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    with_created: bool,
    cx: &mut Context<T>,
) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .h(px(HEADER_H))
        .w_full()
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(header_cell(SortKey::Name, "Name", None, state, cx))
        .child(plain_cell("Type", TYPE_W))
        .child(plain_cell("Folder", FOLDER_W))
        .child(header_cell(
            SortKey::Modified,
            "Last modified",
            Some(DATE_W),
            state,
            cx,
        ));
    if with_created {
        row = row.child(header_cell(
            SortKey::Created,
            "Created",
            Some(DATE_W),
            state,
            cx,
        ));
    }
    row
}

/// A header cell that sorts by its column.
fn header_cell<T: ProjectsHost>(
    key: SortKey,
    text: &'static str,
    width: Option<f32>,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let sort = state.borrow().sort;
    let on = sort.key == key;
    let shared = Rc::clone(state);
    let id = format!("home-projects-head-{}", key.id());
    let debug = id.clone();
    let mut cell = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .h_full()
        .flex()
        .items_center()
        .px(px(12.0))
        .gap_1()
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(rgb(if on {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _, _, cx| {
            let next = shared.borrow().sort.clicked(key);
            shared.borrow_mut().sort = next;
            host.set_projects_sort(next, cx);
            cx.notify();
        }))
        .child(text);
    if on {
        cell = cell.child(
            div()
                .text_size(px(9.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(if sort.descending { "▾" } else { "▴" }),
        );
    }
    match width {
        Some(width) => cell.w(px(width)).flex_shrink_0(),
        None => cell.flex_1().min_w(px(160.0)),
    }
}

/// A header cell that does not sort.
fn plain_cell(text: &'static str, width: f32) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .h_full()
        .flex()
        .items_center()
        .px(px(12.0))
        .text_size(px(11.0))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text)
}

/// One file's row in the table.
fn file_row<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    file: &FileEntry,
    now: u64,
    with_created: bool,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let key = format!("file:{}", file.path());
    let selected = state.borrow().selected.as_deref() == Some(key.as_str());
    let favorite = model.is_favorite(&Favorite::File(file.path().to_string()));
    let folder = file
        .folder
        .as_deref()
        .map(|id| model.folder_name(id).to_string())
        .unwrap_or_default();
    let path = file.path().to_string();
    let click_path = path.clone();
    let click_state = Rc::clone(state);
    let menu_path = path.clone();
    let menu_state = Rc::clone(state);
    let debug = format!("home-projects-file-row-{path}");
    let mut row = div()
        .id(SharedString::from(debug.clone()))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .h(px(ROW_H))
        .w_full()
        .cursor_pointer()
        .border_b_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .when(selected, |d| d.bg(rgb(theme::tokens_now().selected_row)))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, event: &ClickEvent, _window, cx| {
            click_state.borrow_mut().selected = Some(format!("file:{click_path}"));
            if event.click_count() >= 2 {
                host.open_project(&click_path, cx);
            }
            cx.notify();
        }))
        .on_aux_click(cx.listener(move |_host, _, _window, cx| {
            menu_state.borrow_mut().menu = Some(Menu::File(menu_path.clone()));
            cx.notify();
        }))
        .child(
            div()
                .flex_1()
                .min_w(px(160.0))
                .flex()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .child(file_mark(&file.shown, 16.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(rgb(theme::tokens_now().text))
                        .child(file.name().to_string()),
                )
                .when(favorite, |d| d.child(star())),
        )
        .child(
            div()
                .w(px(TYPE_W))
                .flex_shrink_0()
                .truncate()
                .px(px(12.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(type_label(&file.shown)),
        )
        .child(
            div()
                .w(px(FOLDER_W))
                .flex_shrink_0()
                .truncate()
                .px(px(12.0))
                .text_size(px(11.5))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(folder),
        )
        .child(date_view(&file.shown, SortKey::Modified, now));
    if with_created {
        row = row.child(date_view(&file.shown, SortKey::Created, now));
    }
    row
}

/// A date cell, drawn at the column's width.
fn date_view(file: &Shown, key: SortKey, now: u64) -> Div {
    div()
        .w(px(DATE_W))
        .flex_shrink_0()
        .px(px(12.0))
        .truncate()
        .text_size(px(11.5))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(home_recents::date_cell(file, key, now))
}

/// What kind of file it is, in the table's Type column.
pub fn type_label(file: &Shown) -> String {
    let ext = Path::new(&file.path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "fig" => ".fig file".to_string(),
        "sketch" => "Sketch file".to_string(),
        _ => match file.kind {
            FileKind::Board => "Board".to_string(),
            FileKind::Design => "Design file".to_string(),
        },
    }
}

/// What a page with nothing to show says, and what it offers.
fn empty_state<T: ProjectsHost>(
    empty: EmptyState,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut out = div()
        .flex()
        .flex_col()
        .items_start()
        .gap(px(6.0))
        .py(px(24.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(empty.title),
        )
        .child(label(empty.line));
    if empty.filtered {
        let shared = Rc::clone(state);
        out = out.child(div().pt(px(8.0)).child(button(
            "home-projects-clear-filters",
            "Clear filters".to_string(),
            Emphasis::Quiet,
            true,
            cx,
            move |_host, cx| {
                shared.borrow_mut().clear_filters();
                cx.notify();
            },
        )));
    }
    out
}

/// The library's dialogs: New folder, Rename folder, Delete folder and
/// Remove from projects.
fn dialog<T: ProjectsHost>(
    model: &ProjectsModel,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(open) = state.borrow().dialog.clone() else {
        return div().into_any_element();
    };
    let focus = dialog_focus_of(state, cx);
    let problem = dialog_problem(model, &open);
    let folders: Vec<(String, String)> = model
        .folders
        .iter()
        .map(|folder| (folder.id.clone(), folder.name.clone()))
        .collect();
    let mut card = div()
        .id("home-projects-dialog")
        .debug_selector(|| "home-projects-dialog".to_owned())
        .absolute()
        .left(px(120.0))
        .top(px(70.0))
        .w(px(400.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .p(px(12.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(open.title()),
        );
    let (primary, cancel) = match &open {
        Dialog::NewFolder { name, files } => {
            if !files.is_empty() {
                card = card.child(label(format!(
                    "{} will go in it",
                    counted(files.len(), "file")
                )));
            }
            card = card.child(dialog_name_field(state, &focus, folders.clone(), cx));
            if model.folders.iter().any(|f| {
                f.name.to_lowercase() == name.trim().to_lowercase() && !name.trim().is_empty()
            }) {
                card = card.child(label(
                    "Another folder has this name: the new one gets a number.",
                ));
            }
            ("Create", "Cancel")
        }
        Dialog::Rename { .. } => {
            card = card.child(dialog_name_field(state, &focus, folders, cx));
            if let Some(why) = &problem {
                card = card.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme::SNAP_GUIDE))
                        .child(why.clone()),
                );
            }
            ("Rename", "Cancel")
        }
        Dialog::Delete { id } => {
            let name = model.folder_name(id).to_string();
            let files = counted(model.count_in(id), "file");
            card = card
                .child(label(format!("Delete the folder {name}?")))
                .child(label(format!(
                    "Its contents ({files}) stay in All projects, in no folder."
                )))
                .child(label("No file is deleted from your disk."));
            ("Delete folder", "Cancel")
        }
        Dialog::Forget { paths } => {
            let line = match paths.as_slice() {
                [one] => format!("Remove {} from your projects?", stem(one)),
                many => format!("Remove {} from your projects?", counted(many.len(), "file")),
            };
            card = card
                .child(label(line))
                .child(label(
                    "Its folder and favorite are forgotten; the file stays on your disk, and opening it again brings it back.",
                ));
            ("Remove", "Cancel")
        }
    };
    {
        let shared = Rc::clone(state);
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .pt(px(4.0))
                .child(button(
                    "home-projects-dialog-go",
                    primary.to_string(),
                    Emphasis::Primary,
                    problem.is_none(),
                    cx,
                    move |host, cx| {
                        confirm_dialog(host, &shared, cx);
                    },
                )),
        );
    }
    {
        let shared = Rc::clone(state);
        card = card.child(button(
            "home-projects-dialog-cancel",
            cancel.to_string(),
            Emphasis::Quiet,
            true,
            cx,
            move |_host, cx| {
                shared.borrow_mut().dialog = None;
                cx.notify();
            },
        ));
    }
    card.into_any_element()
}

/// The name field of New folder and Rename.
fn dialog_name_field<T: ProjectsHost>(
    state: &Rc<RefCell<ProjectsState>>,
    focus: &FocusHandle,
    folders: Vec<(String, String)>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let text = match &state.borrow().dialog {
        Some(Dialog::NewFolder { name, .. }) | Some(Dialog::Rename { name, .. }) => name.clone(),
        _ => String::new(),
    };
    let click_focus = focus.clone();
    let shared = Rc::clone(state);
    let empty = text.is_empty();
    div()
        .id("home-projects-dialog-name")
        .debug_selector(|| "home-projects-dialog-name".to_owned())
        .flex()
        .items_center()
        .h(px(26.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_size(px(12.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_text()
        .track_focus(focus)
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            if key == "escape" {
                shared.borrow_mut().dialog = None;
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if key == "enter" {
                // The primary button is disabled while the dialog has a problem;
                // Enter in the field has to respect the same rule rather than
                // dispatching a blank or duplicate rename. Read the live name:
                // the field's edits land in `shared` before this runs.
                let blocked = match &shared.borrow().dialog {
                    Some(Dialog::NewFolder { name, .. }) => name.trim().is_empty(),
                    Some(Dialog::Rename { id, name }) => {
                        name.trim().is_empty()
                            || folders.iter().any(|(fid, fname)| {
                                fid != id && fname.eq_ignore_ascii_case(name.trim())
                            })
                    }
                    _ => true,
                };
                if !blocked {
                    confirm_dialog(host, &shared, cx);
                }
                cx.stop_propagation();
                return;
            }
            let typed = if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                None
            } else {
                event
                    .keystroke
                    .key_char
                    .clone()
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_owned()))
            };
            let mut st = shared.borrow_mut();
            if let Some(open) = st.dialog.as_mut() {
                let name = match open {
                    Dialog::NewFolder { name, .. } | Dialog::Rename { name, .. } => Some(name),
                    _ => None,
                };
                if let Some(name) = name {
                    match (key, typed) {
                        ("backspace", _) => {
                            name.pop();
                        }
                        ("space", _) => name.push(' '),
                        (_, Some(text)) => name.push_str(&text),
                        _ => {}
                    }
                }
            }
            drop(st);
            cx.stop_propagation();
            cx.notify();
        }))
        .on_click(cx.listener(move |_host, _, window, cx| {
            click_focus.focus(window, cx);
            cx.notify();
        }))
        .child(text)
        .when(empty, |d| d.child("Folder name"))
}

/// Why the dialog's primary button is disabled, if it is.
fn dialog_problem(model: &ProjectsModel, open: &Dialog) -> Option<String> {
    match open {
        Dialog::NewFolder { name, .. } | Dialog::Rename { name, .. } => {
            if name.trim().is_empty() {
                return Some("A folder needs a name.".to_owned());
            }
            if let Dialog::Rename { id, .. } = open {
                if model
                    .folders
                    .iter()
                    .any(|f| f.id != *id && f.name.eq_ignore_ascii_case(name.trim()))
                {
                    return Some("Another folder has this name.".to_owned());
                }
            }
            None
        }
        Dialog::Delete { .. } | Dialog::Forget { .. } => None,
    }
}

/// A file's name without its folder or extension, for a sentence.
fn stem(path: &str) -> String {
    std::path::Path::new(path)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

/// Carry out the dialog's decision and close it.
fn confirm_dialog<T: ProjectsHost>(
    host: &mut T,
    state: &Rc<RefCell<ProjectsState>>,
    cx: &mut Context<T>,
) {
    let Some(open) = state.borrow_mut().dialog.take() else {
        return;
    };
    match open {
        Dialog::NewFolder { name, files } => host.create_folder(name.trim(), &files, cx),
        Dialog::Rename { id, name } => host.rename_folder(&id, name.trim(), cx),
        Dialog::Delete { id } => host.delete_folder(&id, cx),
        Dialog::Forget { paths } => host.remove_files(&paths, cx),
    }
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, Entity, Render, TestAppContext, VisualTestContext};

    /// A file on disk, last edited at `modified`.
    fn shown(path: &str, modified: Option<u64>) -> Shown {
        Shown::new(
            path,
            Some(Stat {
                exists: true,
                modified,
                created: None,
            }),
        )
    }

    /// A board file, last edited at `modified`.
    fn board(path: &str, modified: Option<u64>) -> Shown {
        Shown {
            kind: FileKind::Board,
            ..shown(path, modified)
        }
    }

    /// Two folders and three files: a design in Work, a loose design, a board
    /// in alpha. Work and the loose file are favorites.
    fn library() -> ProjectsModel {
        ProjectsModel {
            folders: vec![
                FolderEntry {
                    id: "work".to_owned(),
                    name: "Work".to_owned(),
                    created: 20,
                },
                FolderEntry {
                    id: "alpha".to_owned(),
                    name: "alpha".to_owned(),
                    created: 10,
                },
            ],
            files: vec![
                FileEntry {
                    shown: shown("/p/Red.spool", Some(30)),
                    folder: Some("work".to_owned()),
                },
                FileEntry {
                    shown: shown("/p/blue.spool", Some(10)),
                    folder: None,
                },
                FileEntry {
                    shown: board("/p/plan.spool", Some(20)),
                    folder: Some("alpha".to_owned()),
                },
            ],
            favorites: vec![
                Favorite::Folder("work".to_owned()),
                Favorite::File("/p/blue.spool".to_owned()),
            ],
            page: Page::All,
        }
    }

    fn state(kind: KindFilter, filter: &str, sort: Sort) -> ProjectsState {
        ProjectsState {
            kind,
            filter: filter.to_owned(),
            sort,
            ..ProjectsState::default()
        }
    }

    fn folder_names<'a>(visible: &Visible<'a>) -> Vec<&'a str> {
        visible.folders.iter().map(|f| f.name.as_str()).collect()
    }

    fn file_names<'a>(visible: &Visible<'a>) -> Vec<&'a str> {
        visible.files.iter().map(|f| f.name()).collect()
    }

    #[test]
    fn the_kind_filter_narrows_to_folders_designs_or_boards() {
        let model = library();
        let name = Sort::by(SortKey::Name);

        let all = model.visible(&state(KindFilter::All, "", name));
        assert_eq!(
            folder_names(&all),
            Vec::<&str>::new(),
            "All projects hides folders unless the Type menu asks for them"
        );
        assert_eq!(file_names(&all), ["blue", "plan", "Red"], "every file");

        let folders = model.visible(&state(KindFilter::Folders, "", name));
        assert_eq!(folder_names(&folders), ["alpha", "Work"]);
        assert!(folders.files.is_empty(), "Folders hides files");

        let designs = model.visible(&state(KindFilter::Design, "", name));
        assert_eq!(file_names(&designs), ["blue", "Red"], "boards are left out");
        assert!(designs.folders.is_empty(), "Design files hides folders");

        let boards = model.visible(&state(KindFilter::Board, "", name));
        assert_eq!(file_names(&boards), ["plan"]);

        assert!(kind_matches(KindFilter::All, FileKind::Design));
        assert!(kind_matches(KindFilter::All, FileKind::Board));
        assert!(kind_matches(KindFilter::Design, FileKind::Design));
        assert!(kind_matches(KindFilter::Board, FileKind::Board));
        assert!(!kind_matches(KindFilter::Design, FileKind::Board));
        assert!(!kind_matches(KindFilter::Board, FileKind::Design));
        assert!(!kind_matches(KindFilter::Folders, FileKind::Design));
    }

    #[test]
    fn the_filter_text_narrows_by_file_name_and_folder_name() {
        let model = library();
        let name = Sort::by(SortKey::Name);

        let red = model.visible(&state(KindFilter::All, "RED", name));
        assert_eq!(file_names(&red), ["Red"], "names match without case");

        let in_work = model.visible(&state(KindFilter::All, "work", name));
        assert_eq!(
            file_names(&in_work),
            ["Red"],
            "a file matches its folder's name"
        );

        let folders = model.visible(&state(KindFilter::Folders, "work", name));
        assert_eq!(folder_names(&folders), ["Work"]);

        let padded = model.visible(&state(KindFilter::All, "  plan  ", name));
        assert_eq!(
            file_names(&padded),
            ["plan"],
            "spaces around the query do not count"
        );

        assert!(model
            .visible(&state(KindFilter::All, "zzz", name))
            .is_empty());
    }

    #[test]
    fn folders_sort_by_name_or_creation_and_files_by_the_recents_order() {
        let model = library();

        let folders = |sort| folder_names(&model.visible(&state(KindFilter::Folders, "", sort)));
        assert_eq!(folders(Sort::by(SortKey::Name)), ["alpha", "Work"]);
        assert_eq!(
            folders(Sort {
                descending: true,
                ..Sort::by(SortKey::Name)
            }),
            ["Work", "alpha"]
        );
        assert_eq!(
            folders(Sort::by(SortKey::Created)),
            ["Work", "alpha"],
            "dates start newest first"
        );
        assert_eq!(
            folders(Sort {
                descending: false,
                ..Sort::by(SortKey::Created)
            }),
            ["alpha", "Work"],
            "oldest first when flipped"
        );

        let files = |sort| file_names(&model.visible(&state(KindFilter::All, "", sort)));
        assert_eq!(
            files(Sort::by(SortKey::Modified)),
            ["Red", "plan", "blue"],
            "newest first"
        );
        assert_eq!(
            files(Sort {
                descending: false,
                ..Sort::by(SortKey::Modified)
            }),
            ["blue", "plan", "Red"],
            "oldest first when flipped"
        );
        assert_eq!(
            files(Sort::by(SortKey::Name)),
            ["blue", "plan", "Red"],
            "names without case"
        );
        assert_eq!(
            files(Sort {
                descending: true,
                ..Sort::by(SortKey::Name)
            }),
            ["Red", "plan", "blue"]
        );
    }

    #[test]
    fn the_count_label_counts_what_the_page_shows() {
        let name = Sort::by(SortKey::Name);
        let model = library();
        assert_eq!(
            model.count_label(&state(KindFilter::All, "", name)),
            "3 files"
        );
        assert_eq!(
            model.count_label(&state(KindFilter::Folders, "", name)),
            "2 folders"
        );
        assert_eq!(
            model.count_label(&state(KindFilter::All, "red", name)),
            "1 file",
            "singular at one"
        );

        let mut favorites = library();
        favorites.page = Page::Favorites;
        assert_eq!(
            favorites.count_label(&state(KindFilter::All, "", name)),
            "1 folder · 1 file"
        );

        assert_eq!(
            ProjectsModel::default().count_label(&ProjectsState::default()),
            "0 files",
            "nothing is a file count"
        );
    }

    #[test]
    fn the_empty_state_says_why_the_page_is_empty() {
        let name = Sort::by(SortKey::Name);
        let empty = ProjectsModel::default();

        let all = empty
            .empty_state(&state(KindFilter::All, "", name))
            .unwrap();
        assert_eq!(all.title, "No projects yet");
        assert!(!all.filtered, "no filter hid anything");

        let mut model = ProjectsModel {
            page: Page::Folders,
            ..ProjectsModel::default()
        };
        assert_eq!(
            model
                .empty_state(&state(KindFilter::All, "", name))
                .unwrap()
                .title,
            "No folders yet"
        );
        model.page = Page::Favorites;
        assert_eq!(
            model
                .empty_state(&state(KindFilter::All, "", name))
                .unwrap()
                .title,
            "No favorites yet"
        );
        model.page = Page::Folder("work".to_owned());
        assert_eq!(
            model
                .empty_state(&state(KindFilter::All, "", name))
                .unwrap()
                .title,
            "This folder is empty"
        );

        let hidden = empty
            .empty_state(&state(KindFilter::Board, "", name))
            .unwrap();
        assert_eq!(hidden.title, "Nothing here matches");
        assert!(hidden.filtered, "the Type filter hid everything");
        let searched = library()
            .empty_state(&state(KindFilter::All, "zzz", name))
            .unwrap();
        assert!(searched.filtered, "the filter text hid everything");
        assert!(
            library()
                .empty_state(&state(KindFilter::All, "", name))
                .is_none(),
            "a page with something to show has no empty state"
        );
    }

    #[test]
    fn pages_have_titles_and_folders_their_count() {
        let model = library();
        assert_eq!(model.page_title(&Page::All), "All projects");
        assert_eq!(model.page_title(&Page::Folders), "All folders");
        assert_eq!(model.page_title(&Page::Favorites), "Favorites");
        assert_eq!(model.page_title(&Page::Folder("work".to_owned())), "Work");
        assert_eq!(
            model.page_title(&Page::Folder("gone".to_owned())),
            "",
            "a folder that is gone has no name"
        );

        assert_eq!(model.folder_detail("work"), "1 file");
        assert_eq!(model.folder_detail("alpha"), "1 file");
        assert_eq!(model.folder_detail("gone"), "0 files");

        let mut two = library();
        two.files.push(FileEntry::new(
            "/p/green.spool",
            Some("work".to_owned()),
            None,
        ));
        assert_eq!(two.folder_detail("work"), "2 files");
    }

    #[test]
    fn a_card_is_its_16_by_9_picture_plus_a_fixed_footer() {
        let footer = card_heights(100.0).1 - card_heights(100.0).0;
        for width in [260.0, 320.0, 517.0] {
            let (picture, card) = card_heights(width);
            assert_eq!(picture, (width * 9.0 / 16.0).round(), "16:9 at {width}");
            assert_eq!(
                card - picture,
                footer,
                "the footer does not depend on width"
            );
            assert!(picture < card);
        }
        assert_eq!(footer, card_heights(999.0).1 - card_heights(999.0).0);
    }

    #[test]
    fn item_keys_lay_folders_before_files_in_drawing_order() {
        let mut favorites = library();
        favorites.page = Page::Favorites;
        let visible = favorites.visible(&state(KindFilter::All, "", Sort::by(SortKey::Name)));
        let keys = item_keys(&visible);
        assert_eq!(
            keys,
            vec![
                Item::Folder("work".to_owned()),
                Item::File("/p/blue.spool".to_owned())
            ]
        );
        assert_eq!(keys[0].key(), "folder:work");
        assert_eq!(keys[1].key(), "file:/p/blue.spool");

        let model = library();
        let files = model.visible(&state(KindFilter::All, "", Sort::by(SortKey::Name)));
        let keys = item_keys(&files);
        assert!(keys.iter().all(|item| matches!(item, Item::File(_))));
        assert_eq!(keys[0].key(), "file:/p/blue.spool");
    }

    /// What the host was asked to do, for the dialog test.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Call {
        Create(String, Vec<String>),
        Rename(String, String),
        Delete(String),
        Forget(Vec<String>),
    }

    /// A surface that owns a library and records the dialog's decisions.
    struct Host {
        model: ProjectsModel,
        state: Rc<RefCell<ProjectsState>>,
        calls: Vec<Call>,
    }

    impl ProjectsHost for Host {
        fn open_project(&mut self, _path: &str, _cx: &mut Context<Self>) {}
        fn show_page(&mut self, _page: Page, _cx: &mut Context<Self>) {}
        fn set_projects_sort(&mut self, _sort: Sort, _cx: &mut Context<Self>) {}
        fn set_projects_view(&mut self, _view: View, _cx: &mut Context<Self>) {}
        fn favorite(&mut self, _favorite: Favorite, _change: Toggle, _cx: &mut Context<Self>) {}
        fn move_files(
            &mut self,
            _paths: &[String],
            _folder: Option<&str>,
            _cx: &mut Context<Self>,
        ) {
        }
        fn create_folder(&mut self, name: &str, files: &[String], _cx: &mut Context<Self>) {
            self.calls
                .push(Call::Create(name.to_owned(), files.to_vec()));
        }
        fn rename_folder(&mut self, id: &str, name: &str, _cx: &mut Context<Self>) {
            self.calls
                .push(Call::Rename(id.to_owned(), name.to_owned()));
        }
        fn delete_folder(&mut self, id: &str, _cx: &mut Context<Self>) {
            self.calls.push(Call::Delete(id.to_owned()));
        }
        fn remove_files(&mut self, paths: &[String], _cx: &mut Context<Self>) {
            self.calls.push(Call::Forget(paths.to_vec()));
        }
        fn add_file(&mut self, _folder: Option<&str>, _cx: &mut Context<Self>) {}
        fn locate_file(&mut self, _path: &str, _cx: &mut Context<Self>) {}
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            section(&self.model, &self.state, 0, cx)
        }
    }

    /// Draw the section in a window of its own and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(900.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the section draws, then draw what the click changed.
    fn click(root: &Entity<Host>, window: &mut VisualTestContext, selector: &'static str) {
        let at = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the section draws {selector}"))
            .center();
        window.simulate_click(at, gpui::Modifiers::none());
        window.run_until_parked();
        draw(root, window);
    }

    fn host<R>(
        root: &Entity<Host>,
        window: &mut VisualTestContext,
        read: impl FnOnce(&Host) -> R,
    ) -> R {
        window.update(|_, cx| read(root.read(cx)))
    }

    /// Open a window with `dialog` in front and press its primary button.
    fn confirm(cx: &mut TestAppContext, dialog: Dialog) -> Call {
        let state = Rc::new(RefCell::new(ProjectsState::default()));
        state.borrow_mut().dialog = Some(dialog);
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host {
            model: library(),
            state,
            calls: Vec::new(),
        });
        draw(&root, window);
        click(&root, window, "home-projects-dialog-go");
        let calls = host(&root, window, |host| host.calls.clone());
        assert_eq!(calls.len(), 1, "the primary button dispatches once");
        calls.into_iter().next().unwrap_or_else(|| unreachable!())
    }

    #[gpui::test]
    fn a_dialogs_primary_button_dispatches_to_the_host(cx: &mut TestAppContext) {
        assert_eq!(
            confirm(
                cx,
                Dialog::NewFolder {
                    name: "Client".to_owned(),
                    files: vec!["/p/blue.spool".to_owned()],
                }
            ),
            Call::Create("Client".to_owned(), vec!["/p/blue.spool".to_owned()])
        );
        assert_eq!(
            confirm(
                cx,
                Dialog::Rename {
                    id: "work".to_owned(),
                    name: "Studio".to_owned(),
                }
            ),
            Call::Rename("work".to_owned(), "Studio".to_owned())
        );
        assert_eq!(
            confirm(
                cx,
                Dialog::Delete {
                    id: "work".to_owned(),
                }
            ),
            Call::Delete("work".to_owned())
        );
        assert_eq!(
            confirm(
                cx,
                Dialog::Forget {
                    paths: vec!["/p/blue.spool".to_owned()],
                }
            ),
            Call::Forget(vec!["/p/blue.spool".to_owned()])
        );
    }

    #[gpui::test]
    fn a_dialog_with_no_name_does_not_dispatch(cx: &mut TestAppContext) {
        let state = Rc::new(RefCell::new(ProjectsState::default()));
        state.borrow_mut().dialog = Some(Dialog::NewFolder {
            name: "   ".to_owned(),
            files: Vec::new(),
        });
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host {
            model: library(),
            state,
            calls: Vec::new(),
        });
        draw(&root, window);
        click(&root, window, "home-projects-dialog-go");
        assert!(host(&root, window, |host| host.calls.clone()).is_empty());
    }
}
