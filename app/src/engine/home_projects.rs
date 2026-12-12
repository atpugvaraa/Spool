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

use std::collections::HashMap;

use figcraft_doc::FileKind;

use crate::engine::home_recents::{self, Shown, Sort, SortKey, Stat};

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
        [View::Grid, View::List]
            .into_iter()
            .find(|v| v.id() == id)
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
    let order: Vec<Shown> = home_recents::sorted(
        files.iter().map(|f| f.shown.clone()).collect(),
        sort,
    );
    let rank: HashMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, shown)| (shown.path.as_str(), i))
        .collect();
    files.sort_by_key(|f| rank.get(f.shown.path.as_str()).copied().unwrap_or(usize::MAX));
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
    NewFolder { name: String, files: Vec<String> },
    Rename { id: String, name: String },
    Delete { id: String },
    /// Remove files from the library (they stay on disk).
    Forget { paths: Vec<String> },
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
