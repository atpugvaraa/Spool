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
//! The reference's Online files, join-with-a-code and drag-and-drop are
//! separate slices; the search therefore covers the recent files and the
//! project library only. The template gallery is here without its rendered
//! thumbnails: a card draws a plain placeholder for now, and a later slice
//! renders the picture from the template itself. The Getting started card is
//! drawn on the Recents page, and putting it away lasts for the session: the
//! reference also saves that to preferences, which waits for the preferences
//! store.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    div, prelude::*, px, rgb, Context, Div, FocusHandle, FontWeight, IntoElement, KeyDownEvent,
    SharedString, Stateful,
};

use crate::engine::home_projects::{
    self, Favorite, KindFilter, Page, ProjectsHost, ProjectsModel, ProjectsState,
};
use crate::engine::home_recents::{self, RecentsHost, RecentsModel, RecentsState};
use crate::engine::i18n::{tr, tr_noop};
use crate::engine::icons::{self, Icon};
use crate::engine::keymap;
use crate::theme;

/// The section the home screen shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    /// The home page: the recent files ([`crate::engine::home_recents`]).
    #[default]
    Recents,
    /// The starter templates ([`TEMPLATES`]).
    Templates,
    /// The project library's every file ([`crate::engine::home_projects`]).
    Projects,
    /// Every folder.
    Folders,
    Favorites,
    /// One folder's page ([`HomeModel::show_folder`]).
    Folder,
}

impl Section {
    /// The sidebar, top to bottom: each entry's section, icon and word.
    pub const ALL: [(Section, Icon, &'static str); 5] = [
        (Section::Recents, Icon::Home, "Recents"),
        (Section::Templates, Icon::Assets, "Templates"),
        (Section::Projects, Icon::Page, "All projects"),
        (Section::Folders, Icon::Folder, "All folders"),
        (Section::Favorites, Icon::Star, "Favorites"),
    ];

    /// The id `ui.set {homeSection}` and `ui.inspect` use.
    pub fn id(self) -> &'static str {
        match self {
            Section::Recents => "recents",
            Section::Templates => "templates",
            Section::Projects => "projects",
            Section::Folders => "folders",
            Section::Favorites => "favorites",
            Section::Folder => "folder",
        }
    }

    pub fn parse(id: &str) -> Option<Section> {
        Section::ALL
            .into_iter()
            .map(|(section, _, _)| section)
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
            Section::Recents | Section::Templates => None,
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

/// The sidebar's width.
const SIDEBAR: f32 = 240.0;
/// A field's height.
const FIELD_H: f32 = 28.0;
/// The gap between the main area's blocks.
const GAP: f32 = 20.0;
/// A template card's width and its placeholder picture's height.
const CARD_W: f32 = 248.0;
const THUMB_H: f32 = 148.0;
/// Templates offered on a first run.
const FIRST_RUN: usize = 4;

/// The home screen's view state, made once and kept.
#[derive(Default)]
pub struct HomeState {
    /// The search field's keyboard focus.
    search_focus: Option<FocusHandle>,
    /// Whether the Getting started card was put away this session.
    ///
    /// The reference persists this in preferences (and offers the card again
    /// from Help ▸ Getting started); persistence waits for the preferences
    /// store.
    getting_started_dismissed: bool,
}

impl HomeState {
    /// The state a home screen starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// The search field's focus, made once: a focus handle belongs to the
    /// window it was made in.
    fn search_focus<T>(state: &Rc<RefCell<HomeState>>, cx: &mut Context<T>) -> FocusHandle {
        if let Some(focus) = state.borrow().search_focus.clone() {
            return focus;
        }
        let focus = cx.focus_handle();
        state.borrow_mut().search_focus = Some(focus.clone());
        focus
    }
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
    /// The documents open in the session, as the Open files list shows them.
    ///
    /// Filled by the surface that owns the session; the list draws nothing
    /// while it is empty.
    pub open: Vec<OpenDocument>,
    /// The recent files: what is known about each, and the selection.
    pub recents: RecentsModel,
    pub recents_state: Rc<RefCell<RecentsState>>,
    /// The project library's pages, dialogs and sidebar.
    pub projects: ProjectsModel,
    pub projects_state: Rc<RefCell<ProjectsState>>,
    /// The view state the drawing makes once (the search field's focus).
    pub state: Rc<RefCell<HomeState>>,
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
    /// Make a new board and show it (`file.newBoard`).
    NewBoard,
    /// Open a file or project from the system's picker.
    OpenFile,
    /// Show a section of the home screen.
    ShowSection(Section),
    /// Show folder `id`'s page of the project library.
    ShowFolder(String),
    /// Open the project or document at `path`.
    OpenProject(String),
    /// Replace the search text.
    Search(String),
    /// Open the preferences.
    Preferences,
    /// Bring open document `index` to the front (`doc.switch`).
    SwitchDocument(usize),
}

impl Action {
    /// Hand this request to `host`.
    pub fn apply<T: HomeHost>(self, host: &mut T, cx: &mut Context<T>) {
        match self {
            Action::NewProject => host.new_project(cx),
            Action::NewBoard => host.new_board(cx),
            Action::OpenFile => host.open_file(cx),
            Action::ShowSection(section) => host.show_section(section, cx),
            Action::ShowFolder(id) => host.show_page(Page::Folder(id), cx),
            Action::OpenProject(path) => host.open_project(&path, cx),
            Action::Search(query) => host.search(&query, cx),
            Action::Preferences => host.preferences(cx),
            Action::SwitchDocument(index) => {
                host.run_home_command("doc.switch", serde_json::json!({ "index": index }), cx);
            }
        }
    }
}

/// What a surface that hosts the home screen must be able to do.
///
/// The drawing reads the model and asks; the host owns the model, the engine
/// and the preferences. Opening a project is
/// [`ProjectsHost::open_project`] and opening a recent file is
/// [`RecentsHost::open_recent`]; this trait adds what only the home screen
/// itself asks, and [`HomeEngine`] is the engine behind the few requests that
/// are commands.
pub trait HomeHost: RecentsHost + ProjectsHost + HomeEngine + Sized + 'static {
    /// Make a new project file and show it.
    fn new_project(&mut self, cx: &mut Context<Self>);
    /// Show `section` (a sidebar entry, a folder's page).
    fn show_section(&mut self, section: Section, cx: &mut Context<Self>);
    /// The search text changed: the host stores it
    /// ([`HomeModel::set_query`]) and routes it.
    fn search(&mut self, query: &str, cx: &mut Context<Self>);
    /// Open the preferences.
    fn preferences(&mut self, cx: &mut Context<Self>);

    /// Make a new board and show it: the engine's own `file.newBoard`.
    fn new_board(&mut self, cx: &mut Context<Self>) {
        self.run_home_command("file.newBoard", serde_json::json!({}), cx);
    }

    /// Open what the system's picker returns: each path through the host's
    /// project path, which reads a project folder or a document file.
    fn open_file(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Open a file or project".into()),
        });
        cx.spawn(
            async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                let Ok(Ok(Some(paths))) = paths.await else {
                    return;
                };
                this.update(cx, |host, cx| {
                    for path in paths {
                        host.open_project(&path.to_string_lossy(), cx);
                    }
                })
                .ok();
            },
        )
        .detach();
    }
}

/// The engine behind the home screen: the commands it runs and the documents
/// it lists.
///
/// The drawing never touches the session; a surface that owns the engine
/// answers. The shell's implementation is here rather than in `shell.rs`
/// because the home screen is its only reader, and the shell exposes its canvas
/// ([`crate::shell::AppShell::engine_canvas`]).
pub trait HomeEngine: Sized + 'static {
    /// Run one engine command, giving back its answer (`None` when it failed).
    fn run_home_command(
        &mut self,
        id: &str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value>;
}

/// One open document, as the home screen's Open files list shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenDocument {
    /// Its place in the session, for `doc.switch`.
    pub index: usize,
    /// Its name.
    pub name: String,
    /// Where it was read from, when it has a path.
    pub path: Option<String>,
    /// Whether it is a board (its mark is the board's, else the design file's pen nib).
    pub board: bool,
}

impl HomeEngine for crate::shell::AppShell {
    fn run_home_command(
        &mut self,
        id: &str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value> {
        // Run straight on the shell's engine. A dispatched `RunCommand` action
        // goes nowhere here: on Home no focused element routes to the shell's
        // handler, so New board, Open files and the templates did nothing.
        // Every command Home runs shows a document (doc.switch, file.newBoard,
        // file.newFromTemplate), and the reference leaves Home after each.
        self.leave_home();
        self.run_engine_command(id, params, cx);
        None
    }
}

// ---------------------------------------------------------------------------
// The drawing
// ---------------------------------------------------------------------------

/// The home screen: the sidebar and the main area around the ported sections.
pub fn home<T>(model: &HomeModel, cx: &mut Context<T>) -> impl IntoElement
where
    T: HomeHost,
{
    let sidebar = sidebar(model, cx);
    let main = main_area(model, cx);
    div()
        .id("home")
        .debug_selector(|| "home".to_owned())
        .flex()
        .w_full()
        .h_full()
        .bg(rgb(theme::tokens_now().bg))
        .child(sidebar)
        .child(main)
}

/// The sidebar: the wordmark and search on top, the sections, Preferences at
/// the bottom.
fn sidebar<T>(model: &HomeModel, cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    let mut out = div()
        .id("home-sidebar")
        .debug_selector(|| "home-sidebar".to_owned())
        .flex()
        .flex_col()
        .flex_shrink_0()
        .w(px(SIDEBAR))
        .h_full()
        .p(px(8.0))
        .border_r_1()
        .border_color(rgb(theme::tokens_now().border));
    out = out.child(top_bar(model, cx));
    out = out.child(div().h(px(12.0)));
    for (i, (section, icon, label)) in Section::ALL.into_iter().enumerate() {
        // The project library sits apart from the files and templates, as the
        // reference separates them.
        if i == 3 {
            out = out.child(
                div()
                    .my(px(6.0))
                    .mx(px(8.0))
                    .h(px(1.0))
                    .bg(rgb(theme::tokens_now().border)),
            );
        }
        out = out.child(sidebar_entry(model, section, icon, label, cx));
    }
    out = out.child(favorites(model, cx));
    out = out.child(div().flex_1());
    out = out.child(preferences_entry(cx));
    out
}

/// The search field, at the top of the sidebar.
///
/// The reference draws the app icon and wordmark above it; Spool keeps no
/// branding in the home screen, so the field is the top bar's whole content.
fn top_bar<T>(model: &HomeModel, cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    div()
        .id("home-top-bar")
        .debug_selector(|| "home-top-bar".to_owned())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .px(px(4.0))
        .py(px(8.0))
        .child(search_field(model, cx))
}

/// The search field: Escape clears it, as the reference's does.
fn search_field<T>(model: &HomeModel, cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    let focus = HomeState::search_focus(&model.state, cx);
    let click_focus = focus.clone();
    let before = model.file_query.clone();
    let empty = before.is_empty();
    let text = before.clone();
    div()
        .id("home-search")
        .debug_selector(|| "home-search".to_owned())
        .flex()
        .items_center()
        .h(px(FIELD_H))
        .w_full()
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
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            let typed = if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                None
            } else {
                event
                    .keystroke
                    .key_char
                    .clone()
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_owned()))
            };
            let mut text = before.clone();
            match (key, typed) {
                ("escape", _) => text.clear(),
                ("backspace", _) => {
                    text.pop();
                }
                ("space", _) => text.push(' '),
                (_, Some(typed)) => text.push_str(&typed),
                _ => return,
            }
            host.search(&text, cx);
            cx.stop_propagation();
            cx.notify();
        }))
        .on_click(cx.listener(move |_host, _, window, cx| {
            click_focus.focus(window, cx);
            cx.notify();
        }))
        .child(if empty {
            "Search files and projects".to_string()
        } else {
            text
        })
}

/// One sidebar entry: the section it shows, its icon, highlighted while it is
/// in front.
fn sidebar_entry<T>(
    model: &HomeModel,
    section: Section,
    icon: Icon,
    label: &'static str,
    cx: &mut Context<T>,
) -> Stateful<Div>
where
    T: HomeHost,
{
    let current = !model.searching() && model.section == section;
    let debug = format!("home-section-{}", section.id());
    div()
        .id(SharedString::from(format!("home-section-{}", section.id())))
        .debug_selector(move || debug.clone())
        .h(px(32.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .rounded_md()
        .text_size(px(12.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .when(current, |d| d.bg(rgb(theme::tokens_now().selected_row)))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _, _, cx| {
            Action::ShowSection(section).apply(host, cx);
            cx.notify();
        }))
        .child(icons::icon(
            icon,
            16.0,
            rgb(theme::tokens_now().text_secondary).into(),
        ))
        .child(label)
}

/// The favourites under the sections: the head that folds them, then a row
/// each for the folders and files in them.
///
/// The reference draws this from the project library's sidebar
/// (`home_projects::sidebar`); the list here reads the library model the home
/// screen already holds.
fn favorites<T>(model: &HomeModel, cx: &mut Context<T>) -> Div
where
    T: HomeHost,
{
    let mut out = div().flex().flex_col().gap(px(2.0)).px(px(4.0)).pt(px(8.0));
    let closed = model.projects_state.borrow().favorites_closed;
    let head_state = Rc::clone(&model.projects_state);
    out = out.child(
        div()
            .id("home-favorites-head")
            .debug_selector(|| "home-favorites-head".to_owned())
            .flex()
            .items_center()
            .h(px(28.0))
            .rounded(px(5.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |_host, _, _, cx| {
                let mut state = head_state.borrow_mut();
                state.favorites_closed = !state.favorites_closed;
                drop(state);
                cx.notify();
            }))
            // The chevron's 10pt mark centred 14pt in, the label at 26pt.
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(28.0))
                    .h_full()
                    .ml(px(-1.0))
                    .child(icons::icon(
                        if closed {
                            Icon::ChevronRight
                        } else {
                            Icon::Chevron
                        },
                        10.0,
                        rgb(theme::tokens_now().icon_secondary).into(),
                    )),
            )
            .child(div().ml(px(-3.0)).child("Favorites")),
    );
    if closed {
        return out;
    }
    if model.projects.favorites.is_empty() {
        return out.child(
            div()
                .px(px(8.0))
                .py(px(4.0))
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Add folders and files here from their menus"),
        );
    }
    for favorite in &model.projects.favorites {
        let (icon, name, action) = match favorite {
            Favorite::Folder(id) => (
                Icon::Folder,
                model
                    .projects
                    .folder(id)
                    .map(|folder| folder.name.clone())
                    .unwrap_or_else(|| id.clone()),
                Action::ShowFolder(id.clone()),
            ),
            Favorite::File(path) => (
                Icon::Page,
                file_stem(path),
                Action::OpenProject(path.clone()),
            ),
        };
        let debug = format!("home-favorite-{name}");
        out = out.child(
            div()
                .id(SharedString::from(debug.clone()))
                .debug_selector(move || debug.clone())
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded_md()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .on_click(cx.listener(move |host, _, _, cx| {
                    action.clone().apply(host, cx);
                    cx.notify();
                }))
                .child(icons::icon(
                    icon,
                    16.0,
                    rgb(theme::tokens_now().text_secondary).into(),
                ))
                .child(div().flex_1().truncate().child(name)),
        );
    }
    out
}

/// A path's file name without its folder or extension.
fn file_stem(path: &str) -> String {
    let path = std::path::Path::new(path);
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Preferences, at the sidebar's bottom.
fn preferences_entry<T>(cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    let key = shortcut("app.preferences");
    div()
        .id("home-preferences")
        .debug_selector(|| "home-preferences".to_owned())
        .h(px(32.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .rounded_md()
        .text_size(px(12.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(|host, _, _, cx| {
            Action::Preferences.apply(host, cx);
            cx.notify();
        }))
        .child(icons::icon(
            Icon::Adjust,
            16.0,
            rgb(theme::tokens_now().text_secondary).into(),
        ))
        .child("Preferences")
        .children(key.map(|key| {
            div()
                .flex_1()
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(key)
        }))
}

/// The main area: the search results while searching, the section in front
/// otherwise.
fn main_area<T>(model: &HomeModel, cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    let mut out = div()
        .id("home-main")
        .debug_selector(|| "home-main".to_owned())
        .flex()
        .flex_col()
        .flex_1()
        .h_full()
        .overflow_y_scroll()
        .px(px(40.0))
        .py(px(24.0))
        .gap(px(GAP));
    if model.searching() {
        out = out.child(heading("Search results"));
        if let Some(open) = open_files(model, cx) {
            out = out.child(open);
        }
        out = out.child(home_recents::section(
            &model.recents,
            &model.recents_state,
            model.now,
            cx,
        ));
        if model.project_hits() > 0 {
            out = out.child(home_projects::section(
                &model.projects,
                &model.projects_state,
                model.now,
                cx,
            ));
        }
        if model.search_empty() {
            out = out.child(no_search_hits(cx));
        }
    } else {
        match model.section {
            Section::Recents => {
                out = out.child(heading("Recents"));
                out = out.child(actions(cx));
                let tips = !model.state.borrow().getting_started_dismissed;
                if tips {
                    out = out.child(getting_started(model, cx));
                }
                if let Some(open) = open_files(model, cx) {
                    out = out.child(open);
                }
                if model.recents.files.is_empty() {
                    // A first run: nothing to reopen yet, so offer something
                    // to start from instead of the recents (the reference returns here).
                    out = out.child(first_run_templates(cx));
                } else {
                    out = out.child(home_recents::section(
                        &model.recents,
                        &model.recents_state,
                        model.now,
                        cx,
                    ));
                }
            }
            Section::Templates => {
                out = out.child(templates_page(cx));
            }
            _ => {
                out = out.child(home_projects::section(
                    &model.projects,
                    &model.projects_state,
                    model.now,
                    cx,
                ));
            }
        }
    }
    out
}

/// The Open files list: the documents already open, a row each; choosing one
/// shows its tab (the reference's `open_files`). `None` while nothing is open,
/// so the section draws no heading then.
fn open_files<T>(model: &HomeModel, cx: &mut Context<T>) -> Option<Div>
where
    T: HomeHost,
{
    if model.open.is_empty() {
        return None;
    }
    let mut out = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(subheading("Open files"));
    for document in &model.open {
        let index = document.index;
        let debug = format!("home-open-doc-{index}");
        out = out.child(
            div()
                .id(SharedString::from(debug.clone()))
                .debug_selector(move || debug.clone())
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(36.0))
                .px(px(8.0))
                .rounded_md()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(icons::icon(
                    if document.board {
                        Icon::Board
                    } else {
                        Icon::PenNib
                    },
                    16.0,
                    rgb(theme::tokens_now().accent).into(),
                ))
                .child(div().flex_1().truncate().child(document.name.clone()))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(document.path.clone().unwrap_or_default()),
                )
                .on_click(cx.listener(move |host, _, _, cx| {
                    Action::SwitchDocument(index).apply(host, cx);
                    cx.notify();
                })),
        );
    }
    Some(out)
}

/// The home page's actions.
fn actions<T>(cx: &mut Context<T>) -> Div
where
    T: HomeHost,
{
    div()
        .flex()
        .flex_wrap()
        .gap(px(12.0))
        .child(action_card(
            "home-new-project",
            Icon::PenNib,
            "New design file",
            "Start from a blank canvas",
            Action::NewProject,
            cx,
        ))
        .child(action_card(
            "home-new-board",
            Icon::Board,
            "New board",
            "Sticky notes, shapes and connectors",
            Action::NewBoard,
            cx,
        ))
        .child(action_card(
            "home-open-file",
            Icon::Page,
            "Open file",
            "Open a project, an .svg or an image",
            Action::OpenFile,
            cx,
        ))
}

/// A card with an icon, a title and a line under it; choosing it does
/// `action`.
fn action_card<T>(
    id: &'static str,
    icon: Icon,
    title: &'static str,
    sub: &'static str,
    action: Action,
    cx: &mut Context<T>,
) -> Stateful<Div>
where
    T: HomeHost,
{
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .gap(px(12.0))
        .w(px(260.0))
        .h(px(72.0))
        .px(px(16.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _, _, cx| {
            action.clone().apply(host, cx);
            cx.notify();
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .w(px(32.0))
                .h(px(32.0))
                .rounded(px(6.0))
                .bg(rgb(theme::tokens_now().accent))
                .child(icons::icon(
                    icon,
                    16.0,
                    rgb(theme::tokens_now().accent_on).into(),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::tokens_now().text))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(sub),
                ),
        )
}

/// The Getting started tips: (title, what to do, the command whose shortcut
/// shows).
const TIPS: [(&str, &str, &str); 6] = [
    (
        tr_noop("Draw a frame"),
        tr_noop("Pick the Frame tool, then drag on the canvas or choose a device size"),
        "tool.frame",
    ),
    (
        tr_noop("Add auto layout"),
        tr_noop("Select layers and they space themselves as their content changes"),
        "layout.add",
    ),
    (
        tr_noop("Make a component"),
        tr_noop("Turn a layer into a component, reuse it, and change every copy at once"),
        "component.create",
    ),
    (
        tr_noop("Prototype"),
        tr_noop("Link frames on the Prototype tab, then present the flow"),
        "proto.present",
    ),
    (
        tr_noop("Share with a code"),
        tr_noop("Start sharing with the Share button, then pass on the code it gives"),
        "collab.share",
    ),
    (
        tr_noop("Export"),
        tr_noop("Export frames and layers as PNG, JPG, SVG or PDF"),
        "file.export",
    ),
];

/// The Getting started card: short tips with their shortcuts as the keymap has
/// them now, and a button that puts the card away.
///
/// The reference persists the dismissal in preferences and offers the card
/// again from Help ▸ Getting started; here it lasts for the session, until the
/// preferences store is ported.
fn getting_started<T>(model: &HomeModel, cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    let mut tips = div().flex().flex_wrap().gap(px(8.0));
    for (i, (title, line, command)) in TIPS.into_iter().enumerate() {
        let mut head = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(20.0))
                    .h(px(20.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(theme::tokens_now().panel))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child((i + 1).to_string()),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::tokens_now().text))
                    .child(tr(title)),
            );
        if let Some(key) = shortcut(command) {
            head = head.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(key),
            );
        }
        tips = tips.child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .w(px(232.0))
                .pt(px(4.0))
                .child(head)
                .child(
                    div()
                        .pl(px(28.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .line_clamp(2)
                        .child(tr(line)),
                ),
        );
    }

    let state = Rc::clone(&model.state);
    div()
        .id("home-getting-started")
        .debug_selector(|| "home-getting-started".to_owned())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w_full()
        .max_w(px(784.0))
        .p(px(16.0))
        // The reference's card: a `field` fill, radius 8, no outline.
        .rounded(px(8.0))
        .bg(rgb(theme::tokens_now().field))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::tokens_now().text))
                        .child(tr("Getting started")),
                )
                .child(
                    div()
                        .id("home-getting-started-close")
                        .debug_selector(|| "home-getting-started-close".to_owned())
                        .w(px(24.0))
                        .h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .on_click(cx.listener(move |_host, _, _, cx| {
                            state.borrow_mut().getting_started_dismissed = true;
                            cx.notify();
                        }))
                        .child(icons::icon(
                            Icon::Close,
                            12.0,
                            rgb(theme::tokens_now().text_tertiary).into(),
                        )),
                ),
        )
        .child(tips)
}

pub use figcraft_engine::templates::{Template, TEMPLATES};

/// A rendered template picture, or `None` when there is nothing to show.
type Thumb = Option<std::sync::Arc<gpui::RenderImage>>;

/// A card's picture: the top of the template's first page, built and rendered once per theme
/// (the page colour follows it); `None` when there is nothing to show. figcraft's `thumbnail`.
fn template_thumbnail(template: &'static Template) -> Thumb {
    use std::collections::HashMap;
    thread_local! {
        static THUMBS: RefCell<HashMap<(&'static str, bool), Thumb>> = RefCell::new(HashMap::new());
    }
    let dark = theme::appearance() == theme::Appearance::Dark;
    THUMBS.with(|thumbs| {
        thumbs
            .borrow_mut()
            .entry((template.id, dark))
            .or_insert_with(|| {
                let background = if dark {
                    figcraft_doc::color::Color::DARK_PAGE
                } else {
                    figcraft_doc::color::Color::DEFAULT_PAGE
                };
                let doc = template.build(background).ok()?;
                let frames = doc.node(doc.first_page()?)?.children.clone();
                let bounds = frames
                    .iter()
                    .filter_map(|id| figcraft_render::export_bounds(&doc, *id))
                    .reduce(|a, b| a.union(b))?;
                if !(bounds.width() > 0.0 && bounds.height() > 0.0) {
                    return None;
                }
                // A page much taller than a card shows its top, as wide as the card.
                let (w, h) = (f64::from(CARD_W - 22.0), f64::from(THUMB_H - 22.0));
                let area = figcraft_geom::Rect::new(
                    bounds.x0,
                    bounds.y0,
                    bounds.x1,
                    bounds.y1.min(bounds.y0 + bounds.width() * h / w * 1.5),
                );
                // ponytail: 2x device pixels fixed; follow the window's scale if 1x screens matter.
                let scale = (w / area.width()).min(h / area.height()) * 2.0;
                let pix = figcraft_render::render_area(&doc, &frames, area, scale.min(1.0))?;
                crate::canvas_render::to_render_image(&pix)
            })
            .clone()
    })
}

/// The first-run offer on the Recents page: a heading, the first few
/// templates, and a button to the Templates section.
fn first_run_templates<T>(cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    div()
        .id("home-templates-first-run")
        .debug_selector(|| "home-templates-first-run".to_owned())
        .flex()
        .flex_col()
        .gap(px(12.0))
        .pt(px(8.0))
        .child(
            div()
                .id("home-templates-heading")
                .debug_selector(|| "home-templates-heading".to_owned())
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Start from a template"),
        )
        .child(template_grid(TEMPLATES.iter().take(FIRST_RUN), cx))
        .child(see_all_templates(cx))
}

/// The Templates section: every template's card in a wrapping grid.
fn templates_page<T: HomeHost>(cx: &mut Context<T>) -> Stateful<Div> {
    div()
        .id("home-templates")
        .debug_selector(|| "home-templates".to_owned())
        .flex()
        .flex_col()
        .gap(px(GAP))
        .child(heading("Templates"))
        .child(template_grid(TEMPLATES.iter(), cx))
}

/// Template cards in as many columns as fit.
fn template_grid<T: HomeHost>(
    list: impl IntoIterator<Item = &'static Template>,
    cx: &mut Context<T>,
) -> Div {
    let mut out = div().flex().flex_wrap().gap(px(GAP));
    for template in list {
        out = out.child(template_card(template, cx));
    }
    out
}

/// One template's card: its picture, name, what it makes and its size. Choosing it makes a new
/// file from it (`file.newFromTemplate`).
fn template_card<T: HomeHost>(template: &'static Template, cx: &mut Context<T>) -> Stateful<Div> {
    let picture = match template_thumbnail(template) {
        Some(image) => div()
            .h(px(THUMB_H))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(10.0))
            .bg(rgb(if theme::appearance() == theme::Appearance::Dark {
                0x1e1e1e
            } else {
                0xf5f5f5
            }))
            .border_b_1()
            .border_color(rgb(theme::tokens_now().border))
            .child(
                gpui::img(gpui::ImageSource::Render(image))
                    .size_full()
                    .object_fit(gpui::ObjectFit::Contain),
            ),
        None => div()
            .h(px(THUMB_H))
            .w_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(theme::tokens_now().field))
            .border_b_1()
            .border_color(rgb(theme::tokens_now().border))
            .child(icons::icon(
                Icon::Frame,
                20.0,
                rgb(theme::tokens_now().icon_secondary).into(),
            )),
    };
    let (id, name) = (template.id, template.name);
    let debug = format!("home-template-card-{}", template.id);
    div()
        .id(SharedString::from(debug.clone()))
        .debug_selector(move || debug.clone())
        .w(px(CARD_W))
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
            host.run_home_command(
                "file.newFromTemplate",
                serde_json::json!({ "template": id, "name": name }),
                cx,
            );
            cx.notify();
        }))
        .child(picture)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .p(px(14.0))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::tokens_now().text))
                        .child(template.name),
                )
                .child(
                    div()
                        .line_clamp(2)
                        .text_size(px(11.0))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(template.description),
                )
                .child(
                    div()
                        .pt(px(2.0))
                        .text_size(px(10.0))
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(format!("{} · {}", template.kind.label(), template.size)),
                ),
        )
}

/// The button that shows the Templates section.
fn see_all_templates<T>(cx: &mut Context<T>) -> Stateful<Div>
where
    T: HomeHost,
{
    div()
        .id("home-templates-see-all")
        .debug_selector(|| "home-templates-see-all".to_owned())
        .h(px(28.0))
        .w(px(140.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .text_size(px(12.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(|host, _, _, cx| {
            Action::ShowSection(Section::Templates).apply(host, cx);
            cx.notify();
        }))
        .child("See all templates")
}

/// A command's shortcut as this platform writes it, as the keymap has it now.
fn shortcut(command: &str) -> Option<String> {
    keymap::display_shortcut(command, figcraft_engine::keymap::Platform::current())
}

/// What the search says when neither section matched.
fn no_search_hits<T>(cx: &mut Context<T>) -> Div
where
    T: HomeHost,
{
    div()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("No files or projects match your search"),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Try another search, or browse all projects."),
        )
        .child(
            div()
                .id("home-search-clear")
                .debug_selector(|| "home-search-clear".to_owned())
                .mt(px(8.0))
                .w(px(140.0))
                .h(px(26.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded_md()
                .bg(rgb(theme::tokens_now().field))
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .on_click(cx.listener(|host, _, _, cx| {
                    Action::Search(String::new()).apply(host, cx);
                    cx.notify();
                }))
                .child("Show all projects"),
        )
}

/// A section's heading.
fn heading(text: &str) -> Div {
    div()
        .text_size(px(18.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text))
        .child(text.to_owned())
}

/// A sub-heading over a list inside a section.
fn subheading(text: &str) -> Div {
    div()
        .pt(px(4.0))
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text.to_owned())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::home_projects::{Favorite, FileEntry, FolderEntry, Toggle, View};
    use crate::engine::home_recents::{Shown, Sort};
    use gpui::{Modifiers, Render, VisualTestContext};

    /// A host that records what the home screen asked it to do, and owns the
    /// model a window test draws.
    #[derive(Default)]
    struct TestHost {
        calls: Vec<String>,
        model: HomeModel,
    }

    fn page_id(page: &Page) -> &'static str {
        match page {
            Page::All => "all",
            Page::Folders => "folders",
            Page::Favorites => "favorites",
            Page::Folder(_) => "folder",
        }
    }

    impl RecentsHost for TestHost {
        fn open_recent(&mut self, path: &str, _cx: &mut Context<Self>) {
            self.calls.push(format!("recent:{path}"));
        }

        fn set_recents_sort(&mut self, sort: Sort, _cx: &mut Context<Self>) {
            self.calls.push(format!("recents-sort:{}", sort.key.id()));
        }
    }

    impl ProjectsHost for TestHost {
        fn open_project(&mut self, path: &str, _cx: &mut Context<Self>) {
            self.calls.push(format!("open:{path}"));
        }

        fn show_page(&mut self, page: Page, _cx: &mut Context<Self>) {
            self.calls.push(format!("page:{}", page_id(&page)));
        }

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

        fn create_folder(&mut self, _name: &str, _files: &[String], _cx: &mut Context<Self>) {}

        fn rename_folder(&mut self, _id: &str, _name: &str, _cx: &mut Context<Self>) {}

        fn delete_folder(&mut self, _id: &str, _cx: &mut Context<Self>) {}

        fn remove_files(&mut self, _paths: &[String], _cx: &mut Context<Self>) {}

        fn add_file(&mut self, _folder: Option<&str>, _cx: &mut Context<Self>) {}

        fn locate_file(&mut self, _path: &str, _cx: &mut Context<Self>) {}
    }

    impl HomeEngine for TestHost {
        fn run_home_command(
            &mut self,
            id: &str,
            _params: serde_json::Value,
            _cx: &mut Context<Self>,
        ) -> Option<serde_json::Value> {
            self.calls.push(format!("command:{id}"));
            Some(serde_json::json!({ "id": 1 }))
        }
    }

    impl HomeHost for TestHost {
        fn new_project(&mut self, _cx: &mut Context<Self>) {
            self.calls.push("new".to_owned());
        }

        fn show_section(&mut self, section: Section, _cx: &mut Context<Self>) {
            self.calls.push(format!("section:{}", section.id()));
        }

        fn search(&mut self, query: &str, _cx: &mut Context<Self>) {
            self.calls.push(format!("search:{query}"));
        }

        fn preferences(&mut self, _cx: &mut Context<Self>) {
            self.calls.push("preferences".to_owned());
        }
    }

    impl Render for TestHost {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            home(&self.model, cx)
        }
    }

    /// Draw the home screen in a window and settle.
    fn draw_home(host: &gpui::Entity<TestHost>, window: &mut VisualTestContext) {
        window.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(1000.0), px(800.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_getting_started_card_draws_and_goes_on_close(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| TestHost::default());
        draw_home(&host, window);
        assert!(
            window.debug_bounds("home-getting-started").is_some(),
            "the card draws on the Recents page"
        );
        let at = window
            .debug_bounds("home-getting-started-close")
            .expect("the card draws its close button")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        draw_home(&host, window);
        assert!(
            window.debug_bounds("home-getting-started").is_none(),
            "the card goes when it is put away"
        );
        assert!(
            window.update(|_, cx| host.read(cx).model.state.borrow().getting_started_dismissed),
            "the close button sets the session's dismissal"
        );
    }

    #[gpui::test]
    fn a_first_run_offers_templates_and_see_all_shows_them(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| {
            let host = TestHost::default();
            // The Getting started card is another test's: put it away so the
            // template offer fits the window.
            host.model.state.borrow_mut().getting_started_dismissed = true;
            host
        });
        draw_home(&host, window);
        assert!(
            window.debug_bounds("home-templates-first-run").is_some(),
            "a Recents page with no recent files offers templates"
        );
        assert!(
            window.debug_bounds("home-templates-heading").is_some(),
            "the offer has its heading"
        );
        assert!(
            window
                .debug_bounds("home-template-card-mobile-app")
                .is_some(),
            "and the first template's card"
        );
        let at = window
            .debug_bounds("home-templates-see-all")
            .expect("the offer draws its See all button")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let calls = window.update(|_, cx| host.read(cx).calls.clone());
        assert_eq!(
            calls,
            vec!["section:templates".to_owned()],
            "See all asks the host for the Templates section"
        );
        window.update(|_, cx| {
            host.update(cx, |host, cx| {
                host.model.section = Section::Templates;
                cx.notify();
            });
        });
        draw_home(&host, window);
        for template in TEMPLATES {
            // `debug_bounds` takes a static selector.
            let debug: &'static str =
                Box::leak(format!("home-template-card-{}", template.id).into_boxed_str());
            assert!(
                window.debug_bounds(debug).is_some(),
                "the Templates section draws every template: {}",
                template.id
            );
        }
    }

    #[test]
    fn the_sidebar_picks_the_page_in_front() {
        let mut home = HomeModel::new();
        assert_eq!(home.section, Section::Recents);
        assert_eq!(Section::parse("projects"), Some(Section::Projects));
        assert_eq!(Section::parse("folder"), Some(Section::Folder));
        assert_eq!(Section::parse("nope"), None);
        assert!(!Section::Recents.library());
        home.show_section(Section::Favorites);
        assert_eq!(home.section, Section::Favorites);
        assert_eq!(home.projects.page, Page::Favorites);
        assert!(Section::Favorites.library());
        home.show_folder("f1");
        assert_eq!(home.section, Section::Folder);
        assert_eq!(home.folder.as_deref(), Some("f1"));
        assert_eq!(home.projects.page, Page::Folder("f1".to_owned()));
        home.show_section(Section::Recents);
        assert_eq!(home.section, Section::Recents);
        assert_eq!(home.folder, None);
    }

    #[test]
    fn a_search_feeds_both_sections_and_routes_to_results() {
        let mut home = HomeModel::new();
        assert_eq!(home.route(), Route::Section);
        home.set_query(" Alpha ");
        assert!(home.searching());
        assert_eq!(home.route(), Route::Search);
        assert_eq!(home.query(), "Alpha");
        assert_eq!(home.recents.query, "alpha");
        assert_eq!(home.projects_state.borrow().filter, "alpha");
        assert_eq!(home.projects.page, Page::All);
        home.set_query("");
        assert!(!home.searching());
        assert_eq!(home.route(), Route::Section);
        assert_eq!(home.recents.query, "");
        assert_eq!(home.projects_state.borrow().filter, "");
    }

    #[test]
    fn clearing_a_search_returns_to_the_folder_page() {
        let mut home = HomeModel::new();
        home.show_folder("f1");
        home.set_query("a");
        assert_eq!(
            home.projects.page,
            Page::All,
            "a search looks at every page"
        );
        home.set_query("");
        assert_eq!(home.projects.page, Page::Folder("f1".to_owned()));
    }

    #[test]
    fn the_search_empty_state_needs_both_sections_empty() {
        let mut home = HomeModel::new();
        assert!(!home.search_empty(), "not searching is not an empty search");
        home.set_query("zzz");
        assert!(home.search_empty());
        home.recents.files.push(Shown::new("/p/zzz.spool", None));
        assert!(!home.search_empty(), "a recent file matched");
        home.recents.files.clear();
        home.projects
            .files
            .push(FileEntry::new("/p/zzz.spool", None, None));
        assert!(!home.search_empty(), "a project file matched");
        home.projects.files.clear();
        assert!(home.search_empty());
    }

    #[gpui::test]
    fn an_action_reaches_the_host(cx: &mut gpui::TestAppContext) {
        let host = cx.new(|cx| {
            let mut host = TestHost::default();
            Action::ShowSection(Section::Favorites).apply(&mut host, cx);
            Action::NewProject.apply(&mut host, cx);
            Action::Search("alpha".to_owned()).apply(&mut host, cx);
            Action::Preferences.apply(&mut host, cx);
            host
        });
        let calls = cx.update(|cx| host.read(cx).calls.clone());
        assert_eq!(
            calls,
            vec![
                "section:favorites".to_owned(),
                "new".to_owned(),
                "search:alpha".to_owned(),
                "preferences".to_owned(),
            ]
        );
    }

    #[gpui::test]
    fn an_open_file_row_switches_the_document(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| {
            let mut host = TestHost::default();
            host.model.state.borrow_mut().getting_started_dismissed = true;
            host.model.open = vec![OpenDocument {
                index: 3,
                name: "Brand.spool".to_owned(),
                path: Some("/p/brand.spool".to_owned()),
                board: false,
            }];
            host
        });
        draw_home(&host, window);
        let at = window
            .debug_bounds("home-open-doc-3")
            .expect("the open document is listed")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let calls = window.update(|_, cx| host.read(cx).calls.clone());
        assert_eq!(
            calls,
            vec!["command:doc.switch".to_owned()],
            "a row brings its document to the front"
        );
    }

    #[gpui::test]
    fn a_favorite_opens_its_folder_and_the_head_folds_it(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| {
            let mut host = TestHost::default();
            host.model.projects.favorites = vec![Favorite::Folder("work".to_owned())];
            host.model.projects.folders = vec![FolderEntry {
                id: "work".to_owned(),
                name: "Work".to_owned(),
                created: 0,
            }];
            host
        });
        draw_home(&host, window);
        let at = window
            .debug_bounds("home-favorite-Work")
            .expect("the favorite is listed by its folder's name")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let calls = window.update(|_, cx| host.read(cx).calls.clone());
        assert_eq!(
            calls,
            vec!["page:folder".to_owned()],
            "a folder favorite shows its page"
        );

        draw_home(&host, window);
        let head = window
            .debug_bounds("home-favorites-head")
            .expect("the head draws")
            .center();
        window.simulate_click(head, Modifiers::none());
        window.run_until_parked();
        draw_home(&host, window);
        assert!(
            window.debug_bounds("home-favorite-Work").is_none(),
            "the head folds the list"
        );
        assert!(
            window.update(|_, cx| host.read(cx).model.projects_state.borrow().favorites_closed),
            "and the fold is the library's state"
        );
    }

    #[gpui::test]
    fn a_new_board_runs_the_engines_command(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| {
            let host = TestHost::default();
            // The tips card is another test's: put it away so the cards fit.
            host.model.state.borrow_mut().getting_started_dismissed = true;
            host
        });
        draw_home(&host, window);
        let at = window
            .debug_bounds("home-new-board")
            .expect("the Recents page offers a new board")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let calls = window.update(|_, cx| host.read(cx).calls.clone());
        assert!(
            calls.contains(&"command:file.newBoard".to_owned()),
            "the board card runs the engine's own command: {calls:?}"
        );
    }

    #[gpui::test]
    fn an_open_file_card_opens_what_the_picker_returns(cx: &mut gpui::TestAppContext) {
        let (host, window) = crate::engine::ui::test_window(cx, |_, _| {
            let host = TestHost::default();
            host.model.state.borrow_mut().getting_started_dismissed = true;
            host
        });
        draw_home(&host, window);
        let at = window
            .debug_bounds("home-open-file")
            .expect("the Recents page offers opening a file")
            .center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        assert!(
            window.did_prompt_for_paths(),
            "the card asks the system picker"
        );
        window.simulate_path_prompt_response(|_| {
            Some(vec![std::path::PathBuf::from("/p/one.spool")])
        });
        window.run_until_parked();
        let calls = window.update(|_, cx| host.read(cx).calls.clone());
        assert_eq!(
            calls,
            vec!["open:/p/one.spool".to_owned()],
            "each picked path goes through the project path"
        );
    }
}
