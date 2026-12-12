//! The home screen: the recents and project sections, the sidebar, and the
//! search they share.
//!
//! Ported from figcraft's `ui-egui/src/home.rs`: the same sections
//! ([`Section`]), the same sidebar entries and the same search routing, drawn
//! with GPUI instead of egui. The sections themselves are the ported
//! [`crate::engine::home_recents`] and [`crate::engine::home_projects`].
//!
//! # The model
//!
//! [`HomeModel`] is the home screen's state: the section in front
//! ([`Section`]), the folder a folder page shows, the search text both sections
//! read ([`HomeModel::set_query`]), the two sections' models and view states,
//! and the clock the relative dates use.
//!
//! # The host
//!
//! The drawing asks, it does not act: [`HomeHost`] makes a project, shows a
//! section, routes a search and opens the preferences, and [`Action`] carries
//! one such request to it. The sections keep their own hosts
//! ([`crate::engine::home_recents::RecentsHost`] and
//! [`crate::engine::home_projects::ProjectsHost`]) for their rows, so a host of
//! the whole screen is both of those and a [`HomeHost`].
//!
//! # What is not here
//!
//! The reference's Online files, Templates, join-with-a-code, Getting started
//! and drag-and-drop are separate slices; the search therefore covers the
//! recent files and the project library only.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::Context;

use crate::engine::home_projects::{KindFilter, Page, ProjectsHost, ProjectsModel, ProjectsState};
use crate::engine::home_recents::{RecentsHost, RecentsModel, RecentsState};

/// The section the home screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    /// The home page: the recent files ([`crate::engine::home_recents`]).
    #[default]
    Recents,
    /// The project library's every file ([`crate::engine::home_projects`]).
    Projects,
    /// Every folder.
    Folders,
    Favorites,
    /// One folder's page ([`HomeModel::show_folder`]).
    Folder,
}

impl Section {
    /// The sidebar, top to bottom.
    pub const ALL: [(Section, &'static str); 4] = [
        (Section::Recents, "Recents"),
        (Section::Projects, "All projects"),
        (Section::Folders, "All folders"),
        (Section::Favorites, "Favorites"),
    ];

    /// The id `ui.set {homeSection}` and `ui.inspect` use.
    pub fn id(self) -> &'static str {
        match self {
            Section::Recents => "recents",
            Section::Projects => "projects",
            Section::Folders => "folders",
            Section::Favorites => "favorites",
            Section::Folder => "folder",
        }
    }

    pub fn parse(id: &str) -> Option<Section> {
        Section::ALL
            .into_iter()
            .map(|(section, _)| section)
            .chain([Section::Folder])
            .find(|section| section.id() == id)
    }

    /// One of the project library's pages.
    pub fn library(self) -> bool {
        matches!(
            self,
            Section::Projects | Section::Folders | Section::Favorites | Section::Folder
        )
    }

    /// The library page this section shows, when it is one: the folder page
    /// needs the folder's id.
    pub fn page(self, folder: Option<&str>) -> Option<Page> {
        match self {
            Section::Recents => None,
            Section::Projects => Some(Page::All),
            Section::Folders => Some(Page::Folders),
            Section::Favorites => Some(Page::Favorites),
            Section::Folder => folder.map(|id| Page::Folder(id.to_owned())),
        }
    }
}

/// What the main area shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// The page in front.
    Section,
    /// One search over the recent files and the project library.
    Search,
}

/// The home screen's state.
#[derive(Default)]
pub struct HomeModel {
    /// The sidebar's section, and the page the main area shows.
    pub section: Section,
    /// The folder [`Section::Folder`] shows (an id of the project library).
    pub folder: Option<String>,
    /// The search text, shared by both sections.
    pub file_query: String,
    /// The recent files: what is known about each, and the selection.
    pub recents: RecentsModel,
    pub recents_state: Rc<RefCell<RecentsState>>,
    /// The project library's pages, dialogs and sidebar.
    pub projects: ProjectsModel,
    pub projects_state: Rc<RefCell<ProjectsState>>,
    /// Seconds since 1970, for the relative dates.
    pub now: u64,
}

impl HomeModel {
    /// The model a home screen starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the search text is something.
    pub fn searching(&self) -> bool {
        !self.file_query.trim().is_empty()
    }

    /// The search text without its ends.
    pub fn query(&self) -> &str {
        self.file_query.trim()
    }

    /// What the main area shows: the search results while searching, the
    /// section in front otherwise.
    pub fn route(&self) -> Route {
        if self.searching() {
            Route::Search
        } else {
            Route::Section
        }
    }

    /// Set the search text and hand it to both sections: the recent files'
    /// query and the library's filter (lower case, as they match with).
    ///
    /// While searching, the library shows every page ([`Page::All`]) and every
    /// type, so a hit in a folder is found from anywhere; the Type filter goes
    /// back to `All`. Clearing the search brings the page in front back
    /// ([`HomeModel::sync_page`]).
    pub fn set_query(&mut self, query: &str) {
        let was = self.searching();
        self.file_query = query.to_owned();
        let query = query.trim().to_lowercase();
        self.recents.query.clone_from(&query);
        {
            let mut state = self.projects_state.borrow_mut();
            state.filter.clone_from(&query);
            if !was && !query.is_empty() {
                state.kind = KindFilter::All;
            }
        }
        if self.searching() {
            self.projects.page = Page::All;
        } else {
            self.sync_page();
        }
    }

    /// Show `section`; a section that is not a folder forgets the folder.
    pub fn show_section(&mut self, section: Section) {
        if section != Section::Folder {
            self.folder = None;
        }
        self.section = section;
        self.sync_page();
    }

    /// Show folder `id`'s page.
    pub fn show_folder(&mut self, id: &str) {
        self.section = Section::Folder;
        self.folder = Some(id.to_owned());
        self.sync_page();
    }

    /// How many folders and files the library shows: the page in front (every
    /// page while searching) after its Type filter, filter text and sort.
    pub fn project_hits(&self) -> usize {
        let state = self.projects_state.borrow();
        let visible = self.projects.visible(&state);
        visible.folders.len() + visible.files.len()
    }

    /// Whether a search matched nothing in either section.
    pub fn search_empty(&self) -> bool {
        self.searching() && self.recents.search_empty() && self.project_hits() == 0
    }

    /// Put the library's page in front back to what the section says.
    fn sync_page(&mut self) {
        if let Some(page) = self.section.page(self.folder.as_deref()) {
            self.projects.page = page;
        }
    }
}

/// What a control on the home screen asks the host to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Make a new project file and show it.
    NewProject,
    /// Show a section of the home screen.
    ShowSection(Section),
    /// Replace the search text.
    Search(String),
    /// Open the preferences.
    Preferences,
}

impl Action {
    /// Hand this request to `host`.
    pub fn apply<T: HomeHost>(self, host: &mut T, cx: &mut Context<T>) {
        match self {
            Action::NewProject => host.new_project(cx),
            Action::ShowSection(section) => host.show_section(section, cx),
            Action::Search(query) => host.search(&query, cx),
            Action::Preferences => host.preferences(cx),
        }
    }
}

/// What a surface that hosts the home screen must be able to do.
///
/// The drawing reads the model and asks; the host owns the model, the engine
/// and the preferences. Opening a project is
/// [`ProjectsHost::open_project`] and opening a recent file is
/// [`RecentsHost::open_recent`]; this trait adds what only the home screen
/// itself asks.
pub trait HomeHost: RecentsHost + ProjectsHost + Sized + 'static {
    /// Make a new project file and show it.
    fn new_project(&mut self, cx: &mut Context<Self>);
    /// Show `section` (a sidebar entry, a folder's page).
    fn show_section(&mut self, section: Section, cx: &mut Context<Self>);
    /// The search text changed: the host stores it
    /// ([`HomeModel::set_query`]) and routes it.
    fn search(&mut self, query: &str, cx: &mut Context<Self>);
    /// Open the preferences.
    fn preferences(&mut self, cx: &mut Context<Self>);
}
