use gpui::{
    div, prelude::*, px, rgb, App, Context, Entity, FocusHandle, Modifiers, Render, Role,
    SharedString, Subscription, Window,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use crate::engine::channel::{ControlChannel, ViewportId};
use crate::engine::clock::{ToastClock, TOAST_SECS};
use crate::engine::control::{Inspect, PanelsInspect};
use crate::engine::dialog_batch_rename::{
    BatchRenameHandle, BatchRenameHost, BatchRenameModel, BatchRenameState,
};
use crate::engine::dialog_branch::{
    branch_banner, branch_review_dialog, Banner, BranchHandle, BranchHost, ReviewView,
};
use crate::engine::dialog_check_designs::{CheckDesignsHandle, CheckDesignsHost, Shown};
use crate::engine::dialog_color_profile::{
    ColorProfileHandle, ColorProfileHost, ColorProfileState,
};
use crate::engine::dialog_credits::{CreditsHandle, CreditsHost, CreditsState};
use crate::engine::dialog_export::{
    ExportDialogModel, ExportDialogState, ExportHandle, ExportHost, ExportRequest,
};
use crate::engine::dialog_find::{FindHandle, FindHost, FindState};
use crate::engine::dialog_import_report::{ImportReportHandle, ImportReportHost};
use crate::engine::dialog_menu_input::{MenuInput, MenuInputHandle, MenuInputHost, MenuInputState};
use crate::engine::dialog_missing_fonts::{
    MissingFontsHandle, MissingFontsHost, MissingFontsState,
};
use crate::engine::dialog_sampled_color::{
    SampledColor, SampledColorHandle, SampledColorHost, SampledColorState,
};
use crate::engine::dialog_version_compare::{
    CompareView, VersionCompareHandle, VersionCompareHost,
};
use crate::engine::dialogs::{Dialog, DialogRegistry, DialogsHost};
use crate::engine::framework::{InputBatch, Reply, Request};
use crate::engine::home::{HomeHost, HomeModel, Section};
use crate::engine::home_projects::{Favorite, Page, ProjectsHost, Toggle, View};
use crate::engine::home_recents::{RecentsHost, Sort};
use crate::engine::i18n;
use crate::engine::menus::{Outcome, UiRequest};
use crate::engine::palette;
use crate::engine::panel_shortcuts::ShortcutsState;
use crate::engine::panel_variables::VariablesModel;
use crate::engine::pending_open::{beside, ImportTarget, PendingOpen, PendingOpens};
use crate::engine::present::{present_element, Host, Presenter};
use crate::engine::tabs::{TabCommand, TabsHost, TabsModel, TabsState};
use crate::engine::toolbar::{Mode, Toolbar, ToolbarContext, ToolbarHost};
use crate::{commands, inspector, project_open, theme, tools};
use figcraft_doc::{Document, NodeId};
use std::cell::RefCell;

/// The tools the toolbar offers, in the order it shows them.
///
/// `pub(crate)` so the window-level interaction tests can enumerate exactly what
/// the toolbar renders rather than keeping a second list that could drift.
pub(crate) const TOOLS: [(&str, &str, &str, tools::Tool); 7] = [
    ("↖", "Select", "V", tools::Tool::Select),
    ("▱", "Frame", "F", tools::Tool::Frame),
    ("□", "Rectangle", "R", tools::Tool::Rectangle),
    ("○", "Ellipse", "O", tools::Tool::Ellipse),
    ("⌁", "Pen", "P", tools::Tool::Pen),
    ("T", "Text", "T", tools::Tool::Text),
    ("◌", "Comment", "C", tools::Tool::Comment),
];

const PAGES: [&str; 4] = ["Landing", "App", "Components", "Explorations"];

/// The engine's name for one of Spool's tools.
///
/// The toolbar is written in Spool's tool names because that is what the
/// product is; the engine has its own, and the mapping is here rather than in
/// the engine because the engine's names are the upstream's, not Spool's to
/// change. `Select` is the engine's `move`: the select tool IS the move tool
/// with the pointer, and the engine's tool table has no separate select.
pub(crate) fn engine_tool_name(tool: tools::Tool) -> &'static str {
    match tool {
        tools::Tool::Select => "move",
        tools::Tool::Frame => "frame",
        tools::Tool::Rectangle => "rectangle",
        tools::Tool::Ellipse => "ellipse",
        tools::Tool::Pen => "pen",
        tools::Tool::Text => "text",
        tools::Tool::Comment => "comment",
    }
}

/// Which project the application was asked to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectRequest {
    /// A `.spool` project named on the command line. The product's own path.
    Project(PathBuf),
    /// A directory named by `SPOOL_PROJECT`.
    ///
    /// A development and testing override, not a product surface. It accepts any
    /// directory holding a `lamine.yaml`, which is how the committed fixtures are
    /// used, and it deliberately does *not* require the `.spool` suffix. Nothing
    /// a user can reach should depend on this.
    DevelopmentOverride(PathBuf),
}

/// Decide which project this launch asked for.
///
/// The command line wins over the development override: a person who typed a path
/// meant that path, and an inherited `SPOOL_PROJECT` should not quietly redirect
/// it.
///
/// Pure, so the three states the application has to tell apart — a project, an
/// unusable path, and nothing at all — can be decided in a test without a window.
fn project_request(
    requested: Option<PathBuf>,
    development_override: Option<PathBuf>,
) -> Option<ProjectRequest> {
    requested
        .map(ProjectRequest::Project)
        .or_else(|| development_override.map(ProjectRequest::DevelopmentOverride))
}

/// The project to open: the one asked for, else the last one, if it is still there.
///
/// A vanished project is the defaults, never an error: the shell opens empty.
fn resume_project(requested: Option<PathBuf>, preferences: &Preferences) -> Option<PathBuf> {
    requested.or_else(|| {
        preferences
            .project
            .as_ref()
            .map(PathBuf::from)
            .filter(|path| path.exists())
    })
}

/// `SPOOL_PROJECT`, if it is set to something.
///
/// A development and testing override. See [`ProjectRequest::DevelopmentOverride`].
fn development_override() -> Option<PathBuf> {
    std::env::var_os("SPOOL_PROJECT")
        .map(PathBuf::from)
        .filter(|path| !path.as_os_str().is_empty())
}

/// Load the requested project.
///
/// Returns the message to show the user when the project could not be opened.
/// Three outcomes, kept distinct because they mean different things:
///
/// - **no project requested** — the starter scene, which is a normal state.
/// - **a project that opened** — compiled into the engine's document.
/// - **a project that did not open** — an error, reported on stderr *and* shown
///   in the window. The starter scene is still what is on screen, but it is
///   never presented as though it were the project: a named project that failed
///   to open has failed, and saying so is the whole point of reporting it.
fn load_requested_project(
    request: Option<&ProjectRequest>,
) -> (
    Option<SharedString>,
    Option<crate::engine_project::EngineProject>,
    Option<PathBuf>,
) {
    let Some(request) = request else {
        return (None, None, None);
    };
    let (root, opened) = match request {
        ProjectRequest::Project(path) => (
            path.display().to_string(),
            crate::spool_project::open(path).map_err(|error| error.to_string()),
        ),
        ProjectRequest::DevelopmentOverride(path) => (
            path.display().to_string(),
            project_open::open_project(path).map_err(|error| error.to_string()),
        ),
    };
    match opened {
        Ok(loaded) => {
            // Reported so a launch log shows what actually opened, rather than
            // leaving the operator to infer it from pixels.
            eprintln!(
                "spool_project_open ok root={} persistent_nodes={} engine_nodes={} unrendered={:?} unresolved={:?}",
                loaded.root.display(),
                loaded.document.structure.nodes.len(),
                crate::engine_project::content_node_count(&loaded.engine.document),
                loaded.unrendered,
                loaded.engine.unresolved,
            );
            let engine = loaded.engine.clone();
            let root = loaded.root.clone();
            (None, Some(engine), Some(root))
        }
        Err(error) => {
            eprintln!("spool_project_open failed root={root}: {error}");
            (
                Some(format!("Could not open {root}: {error}").into()),
                None,
                None,
            )
        }
    }
}

/// The open "New Project" prompt.
///
/// A typed path and nothing else. There is no folder picker to open: GPUI has no
/// file dialog, and adding a native one for this would mean a platform
/// dependency and a second way to choose a path — for a workflow whose whole
/// input is one string. The path is typed, so the name is the directory's name.
#[derive(Clone, Debug, PartialEq, Eq)]
struct NewProjectPrompt {
    buffer: String,
    select_all: bool,
}

/// What a key did to an open New Project prompt.
#[derive(Clone, Debug, PartialEq, Eq)]
enum PromptEffect {
    /// The path changed; the prompt is still open.
    Continue,
    /// Create the project at this path.
    Commit(PathBuf),
    /// Close the prompt without creating anything.
    Abandon,
}

impl NewProjectPrompt {
    fn opening() -> Self {
        Self {
            buffer: String::new(),
            select_all: true,
        }
    }

    /// Apply one keystroke.
    ///
    /// `key` is the key's name, and `typed` is the character the platform
    /// produced for it, when it produced one: for a shifted key `key` is the
    /// unshifted name (`;` for `:`, `a` for `A`) and `typed` is what the user
    /// actually typed.
    ///
    /// A modifier combination is an editor shortcut rather than a character, and
    /// is swallowed rather than typed, exactly as the Inspector's rename does —
    /// otherwise `⌘S` would type an `s` into the path.
    fn apply_key(&mut self, key: &str, typed: Option<&str>) -> PromptEffect {
        match key {
            "enter" | "return" => {
                let path = self.buffer.trim().to_owned();
                if path.is_empty() {
                    return PromptEffect::Continue;
                }
                let path = PathBuf::from(shellexpand_home(&path));
                self.buffer.clear();
                self.select_all = true;
                PromptEffect::Commit(path)
            }
            "escape" => {
                self.buffer.clear();
                self.select_all = true;
                PromptEffect::Abandon
            }
            "backspace" => {
                if self.select_all {
                    self.buffer.clear();
                    self.select_all = false;
                } else {
                    self.buffer.pop();
                }
                PromptEffect::Continue
            }
            _ => {
                // A CHARACTER KEY TYPES THE CHARACTER, NOT THE KEY NAME.
                //
                // `key` is the unshifted name of the key that was pressed, so a
                // path typed from key names alone cannot contain `:`, an
                // upper-case letter, or on Windows the `:` of a `C:\...` drive
                // path. `typed` is the character the platform says the user
                // produced, so that is what the buffer gets.
                //
                // Only a character key has one worth typing: `tab`, the arrows
                // and `f1` are named keys that report control characters on
                // some platforms, and those are swallowed rather than pasted
                // into a path.
                let text = if key.chars().count() == 1 {
                    typed
                        .filter(|typed| typed.chars().count() == 1)
                        .unwrap_or(key)
                } else {
                    return PromptEffect::Continue;
                };
                if self.select_all {
                    self.buffer.clear();
                    self.select_all = false;
                }
                self.buffer.push_str(text);
                PromptEffect::Continue
            }
        }
    }
}

/// The home directory with a trailing separator, for the prompt's placeholder.
fn home_directory_prefix() -> String {
    match std::env::var("HOME") {
        Ok(home) => format!("{home}/"),
        Err(_) => String::from("./"),
    }
}

/// Expand a leading `~`, so a typed path can start with one.
///
/// The only shell expansion worth having: everything else in a project location
/// is written out in full, and expanding the rest would mean running a shell to
/// interpret a string that names a directory.
fn shellexpand_home(path: &str) -> String {
    let Some(rest) = path.strip_prefix('~') else {
        return path.to_owned();
    };
    // `~/` and a bare `~` both mean the home directory; `~someone` is not ours to
    // expand and is left alone rather than guessed at.
    if !rest.is_empty() && !rest.starts_with('/') {
        return path.to_owned();
    }
    match std::env::var("HOME") {
        Ok(home) => format!("{home}{rest}"),
        Err(_) => path.to_owned(),
    }
}

/// Whether the engine's own keyboard handling covers every chord `command`
/// arrives on.
///
/// While the engine canvas has the focus it is the authority for every chord
/// its keymap binds, and the shell must not answer the same chord a second
/// time. But a command with a chord the engine does not bind is not answered by
/// the engine at all, and gating it here makes it dead -- and the canvas holds
/// the focus in the normal case, after any click on it, so that is not an edge
/// case.
///
/// Checked chord by chord against `figcraft_engine::keymap::KEYS`, the table
/// [`crate::engine::keymap::bindings`] installs:
///
/// * `Save` -- the engine's `file.save` writes the engine's own document
///   format, and its chord is deliberately not installed (see
///   [`crate::engine::keymap`]), so the shell is its only owner.
/// * `Traverse` -- `⌘↑` / `⌘↓` are ascend and descend. The engine binds the
///   other rungs of the same ladder (`Enter`, `⇧Enter`, `Tab`, `⇧Tab`) but not
///   these two.
/// * `Nudge` -- the arrow keys. No arrow is in the engine's keymap; its canvas
///   consumes them itself only in the modes that own them (a selected guide,
///   vector edit, the placement crosshair) and propagates them everywhere else.
/// * `Redo` -- `⌘Y`, the second redo spelling [`commands::resolve`] accepts.
///   The engine binds only `⇧⌘Z`.
///
/// Every other command's chord is bound, and a bound chord is dispatched to
/// the engine before this handler runs, so letting these through cannot make
/// one chord run twice.
fn engine_covers(command: commands::Command) -> bool {
    !matches!(
        command,
        commands::Command::Save
            | commands::Command::Redo
            | commands::Command::Traverse(_)
            | commands::Command::Nudge { .. }
    )
}

/// What a presentation asked the shell to do.
///
/// [`Host`]'s methods are called from inside the presenter, often while its
/// `RefCell` is borrowed, and they get no GPUI context. They therefore cannot
/// close the presentation or open a link themselves: they record the request,
/// and the shell drains the queue from a callback that has `cx`.
#[derive(Clone, Debug, PartialEq, Eq)]
enum HostAction {
    /// Close the presentation.
    Exit,
    /// Open a link the prototype asked for.
    OpenLink(String),
}

/// The presentation's host: a queue the shell drains.
///
/// Sharing the queue rather than the shell keeps the host unable to re-enter
/// the presenter that called it.
struct ShellHost {
    actions: Rc<RefCell<Vec<HostAction>>>,
}

impl Host for ShellHost {
    fn exit(&self) {
        self.actions.borrow_mut().push(HostAction::Exit);
    }

    fn open_link(&self, url: &str) {
        self.actions
            .borrow_mut()
            .push(HostAction::OpenLink(url.to_owned()));
    }
}

/// The GPUI modifiers a control event's modifiers are.
fn control_modifiers(modifiers: crate::engine::framework::Modifiers) -> gpui::Modifiers {
    gpui::Modifiers {
        shift: modifiers.shift,
        alt: modifiers.alt,
        control: modifiers.ctrl,
        platform: modifiers.cmd,
        function: false,
    }
}

/// The canvas's modifiers a control event's modifiers are.
fn control_mods(modifiers: crate::engine::framework::Modifiers) -> crate::engine::canvas::Mods {
    crate::engine::canvas::Mods {
        shift: modifiers.shift,
        alt: modifiers.alt,
        cmd: modifiers.cmd,
        ctrl: modifiers.ctrl,
    }
}

/// The presenter's clock: seconds since the shell first asked for one.
///
/// Monotonic, because the presenter compares it with stored timestamps (when
/// the screen arrived, when a transition started) and a wall clock can step
/// backwards.
fn now_seconds() -> f64 {
    use std::sync::OnceLock;
    use std::time::Instant;

    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// What to do with a background command's result.
///
/// The command may finish at once or, when it waits for a server, frames later.
/// The callback gets the shell and its context, because acting on a result is
/// usually a UI change, and the result as the engine returned it.
pub(crate) type BackgroundDone =
    Box<dyn FnOnce(&mut AppShell, &mut Context<AppShell>, serde_json::Value)>;

/// The completion waiting for command `id`, taken out of the queue.
///
/// One completion per command: the engine may report a command once, and a
/// second result for the same id has nothing left to run.
fn take_waiting(waiting: &mut Vec<(String, BackgroundDone)>, id: &str) -> Option<BackgroundDone> {
    waiting
        .iter()
        .position(|(command, _)| command == id)
        .map(|index| waiting.remove(index).1)
}

/// The Inspector's opening width, in points: the shell fits it to the window.
const INSPECTOR_DEFAULT: f32 = 264.0;

/// The shell's UI preferences, kept between runs: the side panels' widths and
/// which panel a narrow window shows.
///
/// A preference is a convenience, never state: a missing, unreadable or
/// malformed file is the defaults, and nothing in the editor depends on one
/// having been kept.
#[derive(Clone, Debug, PartialEq)]
struct Preferences {
    /// The left panel's width, in points.
    left_width: f32,
    /// The Inspector's width, in points.
    inspector_width: f32,
    /// Which side panel a narrow window shows, if any.
    mobile_panel: Option<crate::engine::state::MobilePanel>,
    /// The project this session had open: the one the next one reopens.
    project: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            left_width: crate::engine::state::PANEL_DEFAULT,
            inspector_width: INSPECTOR_DEFAULT,
            mobile_panel: None,
            project: None,
        }
    }
}

impl Preferences {
    /// The preferences as the file holds them: one JSON object.
    fn to_json(&self) -> serde_json::Value {
        use crate::engine::state::MobilePanel;

        serde_json::json!({
            "left_width": self.left_width,
            "inspector_width": self.inspector_width,
            "mobile_panel": self.mobile_panel.map(|panel| match panel {
                MobilePanel::Left => "left",
                MobilePanel::Right => "right",
            }),
            "project": self.project.as_deref(),
        })
    }

    /// The preferences in `value`, each field falling back to its default when
    /// it is missing or not the right shape.
    ///
    /// Field by field, because a file written by an older version may not have
    /// a newer field, and one bad number must not throw away the rest.
    fn from_json(value: &serde_json::Value) -> Self {
        use crate::engine::state::MobilePanel;

        let defaults = Self::default();
        let width = |key: &str, fallback: f32| {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .map(|width| width as f32)
                .filter(|width| width.is_finite())
                .unwrap_or(fallback)
        };
        Self {
            left_width: width("left_width", defaults.left_width),
            inspector_width: width("inspector_width", defaults.inspector_width),
            mobile_panel: match value
                .get("mobile_panel")
                .and_then(serde_json::Value::as_str)
            {
                Some("left") => Some(MobilePanel::Left),
                Some("right") => Some(MobilePanel::Right),
                _ => None,
            },
            project: value
                .get("project")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        }
    }
}

/// Read the preferences kept at `path`.
///
/// A missing, unreadable or malformed file is the defaults: preferences are a
/// convenience, and a broken one must not keep the editor from opening.
fn read_preferences(path: &Path) -> Preferences {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .map_or_else(Preferences::default, |value| Preferences::from_json(&value))
}

/// Write `preferences` to `path`, creating its folder when it is missing.
fn write_preferences(path: &Path, preferences: &Preferences) -> std::io::Result<()> {
    if let Some(folder) = path
        .parent()
        .filter(|folder| !folder.as_os_str().is_empty())
    {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, preferences.to_json().to_string())
}

/// Where the shell's preferences are kept: `SPOOL_PREFERENCES_FILE` when it is
/// set, else a file beside the control token.
///
/// A test build resolves no file unless the variable names one: a test must
/// never read or write the preferences of the person running it. The file
/// functions take a path, so a test uses a temporary one instead.
fn preferences_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("SPOOL_PREFERENCES_FILE") {
        return Some(PathBuf::from(path));
    }
    if cfg!(test) {
        return None;
    }
    crate::engine::control_server::token_path()?
        .parent()
        .map(|folder| folder.join("preferences.json"))
}

/// The editor shell.
///
/// The shell arranges the three surfaces and owns the editor-wide keyboard: which
/// keys are shortcuts, and the order Escape unwinds them in. Everything about
/// showing and changing a selection belongs to the Inspector, which holds its own
/// interaction state for exactly that reason — there is no second copy of a
/// number, a scrub or a layer name anywhere in here.
pub struct AppShell {
    /// The directory the open project came from.
    ///
    /// Kept here because the save path needs it. The save writes the ENGINE's
    /// document back to these files, so this is the one thing the shell must
    /// still know about the project on disk.
    project_root: Option<PathBuf>,
    /// The home screen's state, drawn while no project is open.
    home: HomeModel,
    /// The editor over the figcraft engine. This is the editor: the retired
    /// hand-written runtime is gone, and the engine's document is the only
    /// model of the open project.
    engine_canvas: Entity<crate::engine::canvas::EngineCanvas>,
    /// The engine's layers panel, sharing the one session with `engine_canvas`.
    engine_layers: Entity<crate::engine::layers::LayersPanel>,
    inspector: Entity<inspector::Inspector>,
    selected_page: usize,
    ai_open: bool,
    share_open: bool,
    export_open: bool,
    zoom_open: bool,
    /// Whether the command palette is open.
    palette_open: bool,
    /// What has been typed into the command palette.
    palette_query: String,
    /// Whether the language menu is open.
    language_open: bool,
    shortcuts: Rc<RefCell<ShortcutsState>>,
    /// The dialogs base: which dialogs are open.
    dialogs: DialogRegistry,
    /// The Find dialog's fields and results.
    find_state: FindHandle,
    /// A message the Find dialog asked to show, over the canvas.
    find_toast: Option<SharedString>,
    /// The Credits dialog's state.
    credits: CreditsHandle,
    /// The branch review's state.
    branch_review: BranchHandle,
    /// The engine session, shared with the canvas: the dialogs read and act on it.
    session: Rc<RefCell<figcraft_engine::Session>>,
    /// Files dropped to open or import, waiting behind the card.
    pending_opens: PendingOpens,
    /// Background commands waiting for a server, and what to do with their
    /// results when they arrive.
    background_waiting: Vec<(String, BackgroundDone)>,
    /// Export's state.
    export: ExportHandle,
    /// Missing fonts' state.
    missing_fonts: MissingFontsHandle,
    /// Batch rename's state.
    batch_rename: BatchRenameHandle,
    /// Check designs' state.
    check_designs: CheckDesignsHandle,
    /// Create from color's state.
    sampled_color: SampledColorHandle,
    /// A menu command's value being collected.
    menu_input: MenuInputHandle,
    /// What an import or export left out.
    import_report: ImportReportHandle,
    /// Two versions compared.
    version_compare: VersionCompareHandle,
    /// The file's colour profile.
    color_profile: ColorProfileHandle,
    /// The editor's tab strip: hover, drag, rename and the overflow list.
    tabs: Rc<RefCell<TabsState>>,
    /// The floating tool pill over the canvas.
    toolbar: Entity<Toolbar>,
    /// The presentation running over the editor, if one is.
    present: Option<Rc<RefCell<Presenter>>>,
    /// What the presentation's host queued for the shell to do.
    ///
    /// The host's methods run inside the presenter's borrow and get no GPUI
    /// context, so they record the request here; the shell drains it where it
    /// has `cx`.
    present_actions: Rc<RefCell<Vec<HostAction>>>,
    /// The focus the presentation takes, so keys reach the prototype.
    present_focus: FocusHandle,
    /// The shell root's focus: the home screen has no canvas to hold the
    /// keyboard, and the New Project prompt needs it.
    root_focus: FocusHandle,
    /// The open New Project prompt, when one is.
    new_project: Option<NewProjectPrompt>,
    /// A message shown over the canvas, and whether it reports a failure.
    ///
    /// Carries the result of the last save and the result of opening the
    /// requested project. Both have to be visible for the same reason: a save
    /// that silently dropped an edit, or a project that silently failed to open
    /// and left the starter scene on screen, would each look identical to one
    /// that succeeded.
    save_status: Option<(SharedString, bool)>,
    /// The left panel's width, fitted to the window.
    left_width: f32,
    /// Whether the window is too narrow for both side panels beside the canvas.
    narrow: bool,
    /// Which side panel a narrow window shows, if any.
    mobile_panel: Option<crate::engine::state::MobilePanel>,
    /// The UI preferences as last read or written: the panels' widths and the
    /// narrow window's panel.
    ///
    /// Kept so a change is written once, not on every frame that draws the same
    /// layout. It is never authority over the live fields beside it.
    preferences: Preferences,
    /// When the next autosave checkpoint is due (UI clock, seconds): `None` until the first
    /// frame starts the clock.
    next_autosave: Option<f64>,
    /// The control channel: input queued from outside, and the replies waiting for it.
    control: ControlChannel,
    /// The localhost control server, when `SPOOL_CONTROL_PORT` asked for one.
    control_server: Option<crate::engine::control_server::ControlServer>,
    /// Requests whose reply comes from a later frame's outbox: the id, and the
    /// gate the reply line goes through.
    control_waiting: Vec<(serde_json::Value, crate::engine::control_server::Gate)>,
    /// Every message the window showed, for the session.
    notices: crate::engine::notices::Notices,
    /// The menu bar's popup: which menu is open and where it is anchored.
    menu_state: Rc<RefCell<crate::engine::panel_menu::MenuState>>,
    /// The menu the popup shows, if one is open.
    menu: Option<crate::engine::panel_menu::Menu>,
    /// Whether the palette is open, as the toolbar's Actions button reads it.
    palette_shown: Rc<Cell<bool>>,
    /// The toolbar's Actions button was pressed: the palette toggles on the next frame.
    palette_toggle: Rc<Cell<bool>>,
    /// How long the last status message has shown.
    status_clock: ToastClock,
    /// The message the clock is counting, so a new one starts over.
    status_shown: Option<(SharedString, bool)>,
    /// Repaint subscriptions that must outlive this function.
    ///
    /// A dropped `Subscription` detaches its observer, so the shell keeps them
    /// for its whole life: the two engine panels share one session and cannot
    /// see each other's edits, so this is where cross-panel invalidation
    /// happens.
    /// Nothing reads this field; holding it is the point.
    #[allow(dead_code)]
    observations: Vec<Subscription>,
}

impl AppShell {
    /// Queue dropped files to open behind the card.
    ///
    /// A drop of several lands side by side: [`Self::open_pending`] places each canvas import
    /// after the previous one. Files that are not on disk are passed over; the engine decides
    /// what it can read.
    fn drop_paths(&mut self, paths: &gpui::ExternalPaths, cx: &mut Context<Self>) {
        for path in &paths.0 {
            if !path.exists() {
                continue;
            }
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            self.queue_open(PendingOpen {
                label: name,
                params: serde_json::json!({ "path": path.to_string_lossy() }),
                command: "file.open",
                target: None,
            });
        }
        cx.notify();
    }

    /// Queue a file to open behind the card: a drop, or the system's open event.
    pub fn queue_open(&mut self, pending: PendingOpen) {
        self.pending_opens.push(pending);
    }

    /// Open the files the card has shown long enough, side by side on the canvas.
    fn open_pending(&mut self, cx: &mut Context<Self>) {
        if !self.pending_opens.ready() {
            // The card waits a couple of frames before opening: keep them coming,
            // as the reference requests a repaint each one.
            if !self.pending_opens.is_empty() {
                cx.notify();
            }
            return;
        }
        let mut next_x = None;
        for mut pending in self.pending_opens.take() {
            let canvas = pending.on_canvas();
            if canvas {
                if let Some(x) = next_x {
                    pending.params["x"] = serde_json::json!(x);
                }
            }
            let restore = match pending.target.as_ref() {
                Some(target) => match self.enter_import_target(target) {
                    Ok(restore) => Some(restore),
                    Err(message) => {
                        self.save_status = Some((SharedString::from(message), true));
                        continue;
                    }
                },
                None => None,
            };
            let result = match self
                .session
                .borrow_mut()
                .execute(pending.command, &pending.params)
            {
                Ok(result) => Some(result),
                Err(error) => {
                    // A file that could not be opened says so instead of
                    // vanishing behind the card.
                    self.save_status = Some((
                        SharedString::from(format!("Could not open {}: {error}", pending.label)),
                        true,
                    ));
                    None
                }
            };
            if let (Some(target), Some(restore)) = (pending.target.as_ref(), restore) {
                self.leave_import_target(target, restore);
            }
            if canvas {
                let right = result
                    .as_ref()
                    .and_then(|result| result.get("id")?.as_u64())
                    .and_then(|id| {
                        let session = self.session.borrow();
                        let doc = session.doc().ok()?;
                        doc.world_bounds(figcraft_doc::NodeId(id)).map(|b| b.x1)
                    });
                next_x = beside(right).or(next_x);
            }
        }
        cx.notify();
    }

    /// Switches to the document and page a canvas import was dropped on.
    ///
    /// Returns the previous active document, page and selection to restore afterwards, or why
    /// the import is cancelled: its destination is gone.
    fn enter_import_target(
        &mut self,
        target: &ImportTarget,
    ) -> Result<(Option<u64>, figcraft_doc::NodeId, Vec<figcraft_doc::NodeId>), &'static str> {
        let session = self.session.borrow();
        let Some(index) = session.docs.iter().position(|doc| doc.uid == target.uid) else {
            return Err("The destination document was closed. Nothing was imported.");
        };
        if !session.docs[index].doc.pages.contains(&target.page) {
            return Err("The destination page was removed. Nothing was imported.");
        }
        let previous = session.ds().ok().map(|ds| ds.uid);
        let previous_page = session.docs[index].page;
        let previous_selection = session.docs[index].selection.clone();
        drop(session);
        let mut session = self.session.borrow_mut();
        session.active = index;
        session.docs[index].page = target.page;
        Ok((previous, previous_page, previous_selection))
    }

    /// Puts the document and page back after an import, when the import moved them.
    fn leave_import_target(
        &mut self,
        target: &ImportTarget,
        restore: (Option<u64>, figcraft_doc::NodeId, Vec<figcraft_doc::NodeId>),
    ) {
        let (previous, previous_page, previous_selection) = restore;
        let mut session = self.session.borrow_mut();
        if let Some(doc) = session.docs.iter_mut().find(|doc| doc.uid == target.uid) {
            if doc.page != target.page && doc.doc.pages.contains(&previous_page) {
                doc.page = previous_page;
                doc.selection = previous_selection;
                doc.clean_selection();
            }
        }
        if let Some(index) =
            previous.and_then(|uid| session.docs.iter().position(|doc| doc.uid == uid))
        {
            session.active = index;
        }
    }

    /// Open the project named on the command line.
    ///
    /// `requested` is the path from the process arguments. `None` — a launch with
    /// no argument — is the ordinary empty state, and is also what the tests and
    /// the `SPOOL_PROJECT` override rely on.
    pub fn new_with_project(requested: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        // The UI preferences kept by the last run, read before the project: they
        // remember which one that was. A missing or broken file is the defaults,
        // never an error: the editor opens either way.
        let mut preferences =
            preferences_path().map_or_else(Preferences::default, |path| read_preferences(&path));
        let requested = resume_project(requested, &preferences);
        let request = project_request(requested, development_override());
        let (message, engine, root) = load_requested_project(request.as_ref());
        let status = message.map(|message| (message, true));
        // The project this session has open is the one the next one reopens.
        if let Some(root) = root.as_ref() {
            let path = root.to_string_lossy().to_string();
            if preferences.project.as_deref() != Some(path.as_str()) {
                preferences.project = Some(path);
                if let Some(file) = preferences_path() {
                    let _ = write_preferences(&file, &preferences);
                }
            }
        }
        let inspector = cx.new(|_| inspector::Inspector::new());
        inspector.update(cx, |inspector, _| {
            inspector.set_width(preferences.inspector_width)
        });

        // The engine frontend. ONE session is built here and shared: the canvas
        // owns it, and the layers panel takes the same `Rc<RefCell<Session>>`.
        // Two sessions would be two documents that disagree, which is the one
        // thing this architecture exists to prevent.
        let document = engine.map_or_else(Default::default, |engine| engine.document);
        let session = figcraft_engine::Session::with_document(document);
        let control_server = std::env::var("SPOOL_CONTROL_PORT")
            .ok()
            .and_then(|port| port.parse::<u16>().ok())
            .and_then(|port| crate::engine::control_server::ControlServer::start(port).ok());
        if let (Some(server), Some(path)) = (
            control_server.as_ref(),
            crate::engine::control_server::token_path(),
        ) {
            // A client reads the token from there: only this user's processes can.
            let _ = crate::engine::control_server::write_token(&path, server.token());
        }
        let engine_canvas = cx.new(|cx| crate::engine::canvas::EngineCanvas::new(session, cx));
        // Frame the content, deferred to the first paint that knows the canvas's
        // size. Without this the camera sits at the default origin looking at
        // empty space and a correctly compiled project opens to a black canvas.
        engine_canvas.update(cx, |canvas, _| canvas.fit_on_next_paint());
        let session = engine_canvas.update(cx, |canvas, _| canvas.session_handle());
        let engine_layers =
            cx.new(|cx| crate::engine::layers::LayersPanel::new(Rc::clone(&session), cx));
        // The export dialog starts from the open document; the shell always has one.
        let export = {
            let session = session.borrow();
            match (session.doc(), session.page()) {
                (Ok(doc), Ok(page)) => {
                    ExportDialogState::new(ExportDialogModel::from_document(doc, page, &[]))
                }
                _ => ExportDialogState::new(ExportDialogModel::from_document(
                    &figcraft_doc::Document::new("Untitled"),
                    figcraft_doc::NodeId(0),
                    &[],
                )),
            }
        };

        // The floating toolbar. Its host is a plain object over the SAME
        // session, so a tool change is the engine's own `tool.set`; the
        // observation below is what carries that change to the canvas, because
        // a host object has no GPUI context of its own.
        let toolbar_session = engine_canvas.update(cx, |canvas, _| canvas.session_handle());
        let palette_shown = Rc::new(Cell::new(false));
        let palette_toggle = Rc::new(Cell::new(false));
        let toolbar = cx.new({
            let palette_shown = Rc::clone(&palette_shown);
            let palette_toggle = Rc::clone(&palette_toggle);
            move |_| {
                Toolbar::new(Box::new(ShellToolbarHost {
                    session: toolbar_session,
                    mode: Mode::Design,
                    palette_shown,
                    palette_toggle,
                }))
            }
        });

        // The Inspector is built before the engine canvas exists, so it is
        // joined to it afterwards. It reads the engine's document and the
        // engine's selection; without this it would show "No selection" for
        // ever, because nothing else holds a selection.
        inspector.update(cx, |inspector, cx| {
            inspector.set_engine_canvas(engine_canvas.clone(), cx);
        });

        // Held, not dropped: a GPUI subscription detaches its observer when it
        // goes away, and without it the chrome around the canvas would only
        // repaint when the shell itself changed.
        //
        // The engine panels have no observer of their own — two entities sharing
        // one `Rc<RefCell<Session>>` cannot see each other's borrows — so this is
        // the only place cross-panel invalidation happens.
        //
        // Each panel notifies the other ONLY when the document revision actually
        // moved. Notifying unconditionally is a livelock, not a redundancy: in
        // GPUI a notification IS an observation, so two entities that observe
        // each other and always notify wake each other forever and the window
        // never appears. That is not a theoretical concern — it is what the
        // first version of this did, and `sample` showed the whole main thread
        // inside shell.rs recursing through invoke_observer -> notify.
        //
        // `seen` is shared by both observers so the pair cannot disagree about
        // what the last propagated revision was; two separate cells would let a
        // lost update leave the panels a revision apart with nothing to wake
        // them again.
        let seen: Rc<Cell<u64>> = Rc::new(Cell::new(u64::MAX));
        let observations = vec![
            cx.observe(&engine_canvas, {
                let seen = Rc::clone(&seen);
                move |shell, canvas, cx| {
                    let revision = canvas.update(cx, |canvas, _| canvas.document_revision());
                    if seen.replace(revision) != revision {
                        shell.engine_layers.update(cx, |_, cx| cx.notify());
                    }
                }
            }),
            cx.observe(&engine_layers, {
                let seen = Rc::clone(&seen);
                move |shell, layers, cx| {
                    let revision = layers.update(cx, |layers, _| layers.document_revision());
                    if seen.replace(revision) != revision {
                        shell.engine_canvas.update(cx, |_, cx| cx.notify());
                    }
                }
            }),
            // The toolbar notifies after every choice; the canvas is what has
            // to repaint, since the tool lives in their shared session.
            cx.observe(&toolbar, |shell, _, cx| {
                shell.engine_canvas.update(cx, |_, cx| cx.notify());
            }),
        ];
        let mut home = HomeModel::new();
        home.now = now_seconds() as u64;
        Self {
            project_root: root,
            home,
            engine_canvas,
            engine_layers,
            inspector,
            observations,
            selected_page: 0,
            new_project: None,
            ai_open: false,
            share_open: false,
            export_open: false,
            zoom_open: false,
            palette_open: false,
            palette_query: String::new(),
            language_open: false,
            shortcuts: Rc::new(RefCell::new(ShortcutsState::new(
                figcraft_engine::keymap::Platform::current(),
            ))),
            dialogs: DialogRegistry::new(),
            find_state: Rc::new(RefCell::new(FindState::default())),
            find_toast: None,
            credits: Rc::new(RefCell::new(CreditsState::new())),
            branch_review: Rc::new(RefCell::new(ReviewView::new(0, String::new()))),
            session: Rc::clone(&session),
            pending_opens: PendingOpens::default(),
            background_waiting: Vec::new(),
            export: Rc::new(RefCell::new(export)),
            missing_fonts: Rc::new(RefCell::new(MissingFontsState::default())),
            batch_rename: Rc::new(RefCell::new(BatchRenameState::default())),
            check_designs: Rc::new(RefCell::new(Shown::default())),
            sampled_color: Rc::new(RefCell::new(SampledColorState::new(SampledColor {
                uid: 0,
                color: "#000000".to_owned(),
                variable: false,
                name: String::new(),
                collection: None,
            }))),
            menu_input: Rc::new(RefCell::new(MenuInputState::new(MenuInput::Link(
                String::new(),
            )))),
            import_report: Rc::new(RefCell::new(None)),
            version_compare: Rc::new(RefCell::new(CompareView::new(None, None))),
            color_profile: Rc::new(RefCell::new(ColorProfileState::new(
                figcraft_doc::color::ColorProfile::Srgb,
            ))),
            tabs: Rc::new(RefCell::new(TabsState::default())),
            toolbar,
            present: None,
            present_actions: Rc::new(RefCell::new(Vec::new())),
            present_focus: cx.focus_handle(),
            root_focus: cx.focus_handle(),
            save_status: status,
            left_width: preferences.left_width,
            narrow: false,
            mobile_panel: preferences.mobile_panel,
            preferences,
            next_autosave: None,
            control: ControlChannel::new(),
            control_server,
            control_waiting: Vec::new(),
            notices: crate::engine::notices::Notices::new(),
            menu_state: Rc::new(RefCell::new(crate::engine::panel_menu::MenuState::default())),
            menu: None,
            palette_shown,
            palette_toggle,
            status_clock: ToastClock::Raised,
            status_shown: None,
        }
    }

    /// Keep the UI preferences if they changed since they were last read or
    /// written.
    ///
    /// A narrow window's widths are the window's, worked out again every frame,
    /// so only which panel it shows is a preference there; the widths keep the
    /// values the wide layout had. A write that fails is ignored: the settings
    /// folder may be read-only, and the editor works without the preference.
    fn save_preferences(&mut self, cx: &App) {
        let next = if self.narrow {
            Preferences {
                mobile_panel: self.mobile_panel,
                ..self.preferences.clone()
            }
        } else {
            Preferences {
                left_width: self.left_width,
                inspector_width: self.inspector.read(cx).width(),
                mobile_panel: self.mobile_panel,
                project: self.preferences.project.clone(),
            }
        };
        if next == self.preferences {
            return;
        }
        if let Some(path) = preferences_path() {
            let _ = write_preferences(&path, &next);
        }
        self.preferences = next;
    }

    /// Open a presentation on the front document's first top-level frame.
    fn start_presentation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((doc, frame)) = self.presentation_target(cx) else {
            return;
        };
        let host = Rc::new(ShellHost {
            actions: Rc::clone(&self.present_actions),
        });
        self.present = Some(Presenter::start(&doc, frame, now_seconds(), host).shared());
        self.present_focus.focus(window, cx);
        cx.notify();
    }

    /// The front document and the frame a presentation starts on: the first
    /// top-level frame of its page, in reading order.
    fn presentation_target(&self, cx: &App) -> Option<(Arc<Document>, NodeId)> {
        self.engine_canvas.read(cx).with_session(|session| {
            let doc = Arc::clone(session.ds().ok()?.document_itself());
            let page = session.page().ok()?;
            let frame = doc.top_frames(page).first().copied()?;
            Some((doc, frame))
        })
    }

    /// Carry out what the presentation's host queued.
    ///
    /// The host could only record it (see [`ShellHost`]); this is the first
    /// point with a context to close the presentation or open a link.
    fn drain_present_actions(&mut self, cx: &mut Context<Self>) {
        let actions: Vec<HostAction> = std::mem::take(&mut *self.present_actions.borrow_mut());
        for action in actions {
            match action {
                HostAction::Exit => self.present = None,
                HostAction::OpenLink(url) => cx.open_url(&url),
            }
        }
    }

    /// A key while a presentation is open.
    ///
    /// Escape walks the presenter's own ladder -- link notice, menu, comment
    /// mode, then closing -- rather than the shell's. Every other key belongs
    /// to the presentation element, which receives it first; the editor
    /// underneath must not also answer it, or a tool shortcut would change
    /// the canvas the presentation is covering.
    fn handle_present_key(&mut self, key: &str, cx: &mut Context<Self>) {
        if key != "escape" {
            return;
        }
        if let Some(present) = &self.present {
            present.borrow_mut().escape();
        }
        self.drain_present_actions(cx);
        cx.notify();
    }

    /// Escape, as one ladder walked from the top.
    ///
    /// What Escape cancels must never depend on which listener happened to see
    /// the key first, so this is the only place that decides and it decides by
    /// reading [`commands::EscapeState`]: the ladder and its order live there,
    /// where they can be tested without a window, and this function is the only
    /// place that acts on the rung it returns.
    ///
    /// The order is the finding, not a preference. Figma, tldraw and Affinity
    /// all treat Escape as "up one level" — a selection scope, a state chart, a
    /// tool mode — and Canva treats it as cancel:
    ///
    /// 1. an open panel, because a modal is above everything
    /// 2. the Inspector, which walks its own rungs in the same order: a text
    ///    buffer before a gesture, because what the user typed into is above
    ///    what they are dragging
    /// 3. a canvas gesture
    /// 4. an open text session
    /// 5. the selection
    /// 6. a non-Select tool, which returns to Select
    ///
    /// Returns whether anything was cancelled, so the caller knows the key was
    /// consumed.
    fn escape_topmost(&mut self, cx: &mut Context<Self>) -> bool {
        // Whatever the Inspector is part-way through — a number being typed, a
        // name being typed, or a drag in flight — is read as one rung. The
        // panel walks its own rungs internally, in the same order, so the two
        // cannot disagree about which of its two states is on top.
        //
        // The rungs are read from the ENGINE, because the engine is what holds
        // the document, the selection, the tool and the text session now.
        let (gesture, text_editing, has_selection, tool_is_held) = {
            let engine_canvas = self.engine_canvas.read(cx);
            (
                engine_canvas.busy(),
                engine_canvas.is_editing_text(),
                !engine_canvas.selection().is_empty(),
                engine_canvas.active_tool() != "move",
            )
        };
        let state = commands::EscapeState {
            panel: self.branch_review.borrow().review.is_some()
                || self.ai_open
                || self.share_open
                || self.export_open
                || self.zoom_open
                || self.palette_open
                || self.language_open
                || self.dialogs.is_open(Dialog::Find)
                || self.dialogs.is_open(Dialog::Credits)
                || self.shortcuts.borrow().is_open(),
            inspector: self
                .inspector
                .update(cx, |inspector, _| inspector.is_busy()),
            gesture,
            text_editing,
            selection: has_selection,
            tool: tool_is_held,
        };
        match state.next() {
            Some(commands::Rung::Panel) => {
                // The branch review is a dialog of its own: Escape closes it
                // before anything under it.
                if self.branch_review.borrow().review.is_some() {
                    self.close_branch_review(cx);
                    return true;
                }
                self.shortcuts.borrow_mut().hide();
                self.ai_open = false;
                self.share_open = false;
                self.export_open = false;
                self.zoom_open = false;
                self.palette_open = false;
                self.language_open = false;
                self.dialogs.close(Dialog::Find);
                self.find_toast = None;
                self.dialogs.close(Dialog::Credits);
                cx.notify();
                true
            }
            Some(commands::Rung::Inspector) => self
                .inspector
                .update(cx, |inspector, cx| inspector.cancel_in_flight(cx)),
            // The engine's own escape: it knows whether a gesture is in flight
            // and whether a text session is open, and it cancels whichever is
            // actually there.
            Some(commands::Rung::Gesture) | Some(commands::Rung::TextEditing) => {
                self.engine_canvas.update(cx, |canvas, cx| {
                    canvas.escape(cx);
                });
                true
            }
            Some(commands::Rung::Selection) => {
                self.run_engine_command("select.none", serde_json::json!({}), cx);
                true
            }
            Some(commands::Rung::Tool) => {
                // Escape returns to the select tool, and the select tool is the
                // engine's `move` tool. It has to be the engine's, because the
                // engine canvas is what the user is now driving.
                self.select_engine_tool("move", cx);
                true
            }
            None => false,
        }
    }

    /// Arrow keys: nudge a selection, otherwise pan the canvas.
    ///
    /// Figma's rule, recorded in `navigation.md`: with nothing selected the
    /// arrow keys pan, and with a selection they nudge it by 1px, or 10px with
    /// `⇧`. One press is one semantic operation, so it is one undo step — which
    /// is what makes holding an arrow key cheap to undo.
    ///
    /// Which of the two a key means is a fact about the document, not about the
    /// key, so it is read here rather than in
    /// [`commands::resolve`](commands::resolve): the resolver can only say "an
    /// arrow key was pressed".
    fn arrow_key(
        &mut self,
        direction: commands::Direction,
        coarse: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (dx, dy) = match direction {
            commands::Direction::Left => (-1.0, 0.0),
            commands::Direction::Right => (1.0, 0.0),
            commands::Direction::Up => (0.0, -1.0),
            commands::Direction::Down => (0.0, 1.0),
        };
        // The engine's nudge takes UNITS, not pixels: it multiplies them by its
        // own small/big preference, so the step size is the engine's decision
        // and not a second copy of it here.
        let moved = self.engine_canvas.update(cx, |canvas, cx| {
            canvas.run_engine_command(
                "transform.nudge",
                serde_json::json!({ "dx": dx, "dy": dy, "big": coarse }),
                cx,
            )
        });
        if moved.is_some() {
            return true;
        }
        // Nothing selected: the same keys move the view instead. A bigger jump,
        // because panning is navigation rather than an edit and does not need
        // the fine granularity a nudge does.
        let pan_step = if coarse { 400.0 } else { 40.0 };
        self.engine_canvas.update(cx, |canvas, cx| {
            canvas.pan_by(dx * pan_step, dy * pan_step, cx);
        });
        cx.notify();
        true
    }

    /// Apply one key to an open New Project prompt.
    fn handle_new_project_key(&mut self, key: &str, typed: Option<&str>, cx: &mut Context<Self>) {
        let Some(prompt) = self.new_project.as_mut() else {
            return;
        };
        match prompt.apply_key(key, typed) {
            PromptEffect::Continue => {}
            PromptEffect::Abandon => self.new_project = None,
            PromptEffect::Commit(path) => {
                self.new_project = None;
                self.create_project(path, cx);
            }
        }
    }

    /// Create a project at `path` and open it, or say why it could not.
    ///
    /// Creation and opening are one step from here on purpose. The new project is
    /// opened through [`load_requested_project`] — the same path a command-line
    /// launch takes — rather than a second one, so there is still exactly one way
    /// a project reaches the editor.
    ///
    /// A failure is reported and nothing is loaded. Leaving the previous document
    /// on screen after a failed create would present it as though it were the
    /// project that was just asked for.
    fn create_project(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let project = match crate::spool_project::create(&path) {
            Ok(project) => project,
            Err(error) => {
                eprintln!(
                    "spool_project_create failed path={}: {error}",
                    path.display()
                );
                self.save_status = Some((
                    format!("Could not create {}: {error}", path.display()).into(),
                    true,
                ));
                return;
            }
        };
        eprintln!("spool_project_create ok root={}", project.root().display());
        let request = ProjectRequest::Project(path.clone());
        let (message, engine, root) = load_requested_project(Some(&request));
        self.project_root = root;
        if let Some(message) = message {
            self.save_status = Some((message, true));
        }
        if let Some(engine) = engine {
            self.load_engine_document(engine.document, cx);
        }
    }

    /// Open the project at `path` through the one path a project reaches the
    /// editor by.
    ///
    /// The home screen names a path it found on disk; this turns it into the
    /// same [`ProjectRequest`] a command-line launch builds, so there is still
    /// exactly one way a project is loaded.
    fn open_path(&mut self, path: &str, cx: &mut Context<Self>) {
        let request = ProjectRequest::Project(PathBuf::from(path));
        let (message, engine, root) = load_requested_project(Some(&request));
        self.project_root = root;
        if let Some(message) = message {
            self.save_status = Some((message, true));
        }
        if let Some(engine) = engine {
            self.load_engine_document(engine.document, cx);
        }
        cx.notify();
    }

    /// Put a freshly opened document into the session both engine panels share.
    ///
    /// The panels hold an `Rc<RefCell<Session>>`, not a `Weak` to an entity, so a
    /// new document is installed by replacing the session's document in place.
    /// Swapping the whole `Session` instead would leave the layers panel holding
    /// the old one, and the two would disagree about what is open.
    fn load_engine_document(&mut self, document: figcraft_doc::Document, cx: &mut Context<Self>) {
        let session = self
            .engine_canvas
            .update(cx, |canvas, _| canvas.session_handle());
        {
            let mut session = session.borrow_mut();
            session.docs.clear();
            session
                .docs
                .push(figcraft_engine::DocState::new(document, None));
            session.active = 0;
        }
        self.engine_canvas.update(cx, |canvas, cx| {
            canvas.fit_on_next_paint();
            cx.notify();
        });
        self.engine_layers.update(cx, |_, cx| cx.notify());
    }

    /// One key while the command palette is open.
    ///
    /// The palette is a text field with a list under it: Escape closes it, Backspace
    /// edits the query, Enter runs the first match, and a character key types the
    /// character the platform produced (so shifted symbols and capitals arrive as
    /// themselves). A named key types nothing.
    fn handle_palette_key(&mut self, key: &str, typed: Option<&str>, cx: &mut Context<Self>) {
        match key {
            "escape" => self.palette_open = false,
            "backspace" => {
                self.palette_query.pop();
            }
            "enter" | "return" => {
                if let Some(entry) = palette::filter(&self.palette_query).into_iter().next() {
                    self.run_palette_entry(&entry, cx);
                }
            }
            _ => {
                // `key` is the unshifted key name and `typed` what the platform says
                // was produced: `;`/`:` and `a`/`A` differ only there. `space` is the
                // one named key that is a character.
                let text = if key.chars().count() == 1 {
                    typed
                        .filter(|typed| typed.chars().count() == 1)
                        .unwrap_or(key)
                } else if key == "space" {
                    " "
                } else {
                    return;
                };
                self.palette_query.push_str(text);
            }
        }
        // The palette owns the keyboard while it is open: the key must not also
        // reach the canvas or a text session under it.
        cx.stop_propagation();
        cx.notify();
    }

    /// Run the chosen palette row.
    ///
    /// The engine runs what it owns. What comes back deferred is a command only the
    /// shell can run (a dialog, the clipboard), and it takes the same route a menu
    /// item does, so a command cannot behave differently by which surface chose it.
    fn run_palette_entry(&mut self, entry: &palette::Entry, cx: &mut Context<Self>) {
        self.palette_open = false;
        let outcome = palette::invoke(&mut self.session.borrow_mut(), entry, serde_json::json!({}));
        match outcome {
            // The engine ran it: the document's history and revision are the change.
            Outcome::Ran(_) => {}
            // The engine refused it (nothing selected, no document): its message is
            // the answer and there is nothing left to run.
            Outcome::Refused { .. } => {}
            // A command the shell has to run, or an engine command a UI layer
            // deferred: the same dispatch a menu item's id goes through.
            Outcome::Deferred(UiRequest::Execute { id, params })
            | Outcome::Deferred(UiRequest::Shell { id, params }) => {
                self.run_engine_command(id, params, cx);
            }
            // An id neither layer implements is catalog drift; guessing at what it
            // meant would be a second resolution.
            Outcome::Deferred(UiRequest::Unknown { .. }) => {}
        }
        cx.notify();
    }

    /// The one place a keystroke the whole editor answers to is handled.
    ///
    /// Three steps, always in this order, and the order is the whole point: what
    /// a key means is decided by which surface is above, never by which listener
    /// happened to run first.
    ///
    /// 1. The Inspector gets first refusal. A number or a name being typed is
    ///    not an editor shortcut, so letters go into the field rather than into
    ///    the tool shortcuts. It declines Escape, which is the ladder's.
    /// 2. Escape walks [`commands::EscapeState`] from the top. It is not in the
    ///    command table, because "leave the most recent thing you entered" is
    ///    not one of the table's verbs.
    /// 3. Everything else is one row of [`commands::resolve`].
    fn handle_key(
        &mut self,
        key: &str,
        typed: Option<&str>,
        modifiers: Modifiers,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        // The command palette is one chord away, and it owns the keyboard while it
        // is open: ⌘K toggles it, and every other key is the palette's until it
        // closes. Typing into it must not reach the Inspector or a tool shortcut.
        if modifiers.platform && key == "k" {
            self.palette_open = !self.palette_open;
            if self.palette_open {
                self.palette_query.clear();
            }
            cx.notify();
            return;
        }
        if self.palette_open {
            self.handle_palette_key(key, typed, cx);
            return;
        }
        // A presentation is modal: it owns the keyboard while it is open.
        if self.present.is_some() {
            self.handle_present_key(key, cx);
            return;
        }
        // An open prompt owns the keyboard outright: it is the only surface
        // accepting a path right now, so letting the Inspector or an editor
        // shortcut answer first would type into the wrong place.
        if self.new_project.is_some() {
            self.handle_new_project_key(key, typed, cx);
            return;
        }
        // Crop mode is the canvas's: Escape leaves it before the ladder below.
        if key == "escape" && self.engine_canvas.read(cx).is_cropping() {
            self.engine_canvas
                .update(cx, |canvas, cx| canvas.end_crop(cx));
            return;
        }
        if self
            .inspector
            .update(cx, |inspector, cx| inspector.handle_key(key, modifiers, cx))
        {
            return;
        }
        if key == "escape" {
            self.escape_topmost(cx);
            return;
        }
        let scope = if self.engine_canvas.read(cx).is_editing_text() {
            commands::Scope::TextEditing
        } else {
            commands::Scope::Editor
        };
        let Some(command) = commands::resolve(key, modifiers, scope) else {
            return;
        };
        // While the engine canvas owns the keyboard, the engine is the
        // authority: its own keymap dispatches figcraft command ids, and its
        // gesture handling answers the keys that are not commands. The shell's
        // command table must not answer the same chord as well, or one Cmd+Z
        // would undo twice -- once in each runtime.
        //
        // The commands the engine cannot answer are the exception, and
        // [`engine_covers`] is the list with the reason for each: gating them
        // made them dead whenever the canvas had the focus, which is the
        // normal case.
        if self.engine_canvas.read(cx).has_focus(window) && engine_covers(command) {
            return;
        }
        self.run_command(command, cx);
    }

    /// Choose a tool, on the engine.
    ///
    /// The toolbar's buttons go through here, and so does every shortcut: the
    /// engine is what the user is editing. The name is the engine's own, so
    /// this is the same call a shortcut, the CLI or an agent would make.
    fn select_engine_tool(&mut self, tool: &str, cx: &mut Context<Self>) {
        self.engine_canvas
            .update(cx, |canvas, cx| canvas.set_tool(tool, cx));
    }

    /// Whether the engine's tool in effect is `tool`.
    ///
    /// The engine's answer, read from the engine, so the highlighted tool in the
    /// toolbar cannot drift from the tool the canvas is actually using.
    fn engine_tool_is_highlighted(&self, tool: &str, cx: &App) -> bool {
        self.engine_canvas.read(cx).active_tool() == tool
    }

    /// The engine's tool in effect, for the window-level interaction tests.
    #[cfg(test)]
    pub fn test_engine_tool(&self, cx: &App) -> &'static str {
        self.engine_canvas.read(cx).active_tool()
    }

    /// The engine canvas entity, for the window-level interaction tests.
    #[cfg(test)]
    pub fn engine_canvas(&self) -> &Entity<crate::engine::canvas::EngineCanvas> {
        &self.engine_canvas
    }

    /// Opens a branch review of a made-up branch, for the window-level tests
    /// (the real one needs a branch document).
    #[cfg(test)]
    pub fn test_open_branch_review(&mut self, main: u64, id: &str) {
        use figcraft_engine::branches::{BranchState, Review, SideChanges};

        let changes = || SideChanges {
            layers: Vec::new(),
            document: Vec::new(),
            truncated: false,
        };
        let mut view = ReviewView::new(main, id.to_owned());
        view.review = Some(Review {
            id: id.to_owned(),
            name: id.to_owned(),
            state: BranchState::Active,
            branch: changes(),
            main: changes(),
            conflicts: Vec::new(),
        });
        *self.branch_review.borrow_mut() = view;
    }

    /// Whether a branch review is open, for the window-level tests.
    #[cfg(test)]
    pub fn test_branch_review_open(&self) -> bool {
        self.branch_review.borrow().review.is_some()
    }

    /// The Inspector entity, for the window-level interaction tests.
    #[cfg(test)]
    pub fn inspector(&self) -> &Entity<inspector::Inspector> {
        &self.inspector
    }

    /// The layers panel entity, for the window-level interaction tests.
    #[cfg(test)]
    pub fn engine_layers(&self) -> &Entity<crate::engine::layers::LayersPanel> {
        &self.engine_layers
    }

    /// Whether the engine's tool in effect is `tool`, for the tests.
    #[cfg(test)]
    pub fn test_engine_tool_is_highlighted(&self, tool: &str, cx: &App) -> bool {
        self.engine_tool_is_highlighted(tool, cx)
    }

    /// The message over the canvas and whether it reports a failure, for the
    /// window-level interaction tests.
    #[cfg(test)]
    pub fn status_message(&self) -> Option<(String, bool)> {
        self.save_status
            .as_ref()
            .map(|(message, failed)| (message.to_string(), *failed))
    }

    /// Ages the status toast past its seconds, for the window tests.
    /// Whether the Variables panel has a text draft open - in the Inspector or
    /// the Variables window, which share it.
    fn variables_draft_open(&self, cx: &gpui::App) -> bool {
        self.inspector.read(cx).variables_draft_open()
    }

    /// The New Project prompt's text, for the window tests.
    #[cfg(test)]
    pub fn test_new_project_text(&self) -> Option<&str> {
        self.new_project
            .as_ref()
            .map(|prompt| prompt.buffer.as_str())
    }

    /// The palette's query, for the window tests.
    #[cfg(test)]
    pub fn test_palette_query(&self) -> &str {
        &self.palette_query
    }

    /// The left panel's fitted width, for the window tests.
    #[cfg(test)]
    pub fn test_left_width(&self) -> f32 {
        self.left_width
    }

    /// Which side panel a narrow window shows, for the window tests.
    #[cfg(test)]
    pub fn test_mobile_panel(&self) -> Option<crate::engine::state::MobilePanel> {
        self.mobile_panel
    }

    /// The session's message log, for the window tests.
    #[cfg(test)]
    pub fn test_notices(&self) -> &crate::engine::notices::Notices {
        &self.notices
    }

    /// Keep a message in the log at a fixed time, for the window tests.
    #[cfg(test)]
    pub fn test_push_notice(&mut self, text: &str, at: u64) {
        self.notices.push(text, at);
    }

    #[cfg(test)]
    pub fn test_age_status(&mut self) {
        self.status_clock = ToastClock::Since(now_seconds() - TOAST_SECS - 1.0);
    }

    /// Carry out one editor-wide command.
    ///
    /// Every history-affecting arm below goes through the engine, which commits
    /// to the one history the pointer uses. There is no second route from the
    /// keyboard to the document, and no arm that edits state directly: a
    /// command that mutated here would be invisible to undo.
    fn run_command(&mut self, command: commands::Command, cx: &mut Context<Self>) {
        match command {
            commands::Command::Undo => {
                self.engine_canvas.update(cx, |canvas, cx| {
                    canvas.undo(cx);
                });
            }
            commands::Command::Redo => {
                self.engine_canvas.update(cx, |canvas, cx| {
                    canvas.redo(cx);
                });
            }
            commands::Command::Save => self.save_project(cx),
            commands::Command::Delete => {
                self.run_engine_command("edit.delete", serde_json::json!({}), cx);
            }
            commands::Command::Duplicate => {
                self.run_engine_command("edit.duplicate", serde_json::json!({}), cx);
            }
            commands::Command::SelectAll => {
                self.run_engine_command("select.all", serde_json::json!({}), cx);
            }
            commands::Command::Rename => self.rename_selection(cx),
            commands::Command::Tool(tool) => {
                self.select_engine_tool(engine_tool_name(tool), cx);
            }
            commands::Command::Nudge { direction, coarse } => {
                self.arrow_key(direction, coarse, cx);
            }
            commands::Command::Traverse(step) => {
                // The engine's selection ladder: next/previous sibling, into the
                // children, out to the parent. One command per rung, so the
                // ladder is the engine's and not a second list here.
                let id = match step {
                    tools::Traversal::Sibling(next) => {
                        if next {
                            "select.next"
                        } else {
                            "select.previous"
                        }
                    }
                    tools::Traversal::Descend => "select.children",
                    tools::Traversal::Ascend => "select.parent",
                };
                self.run_engine_command(id, serde_json::json!({}), cx);
            }
            commands::Command::ZoomIn => {
                self.run_engine_command("view.zoomIn", serde_json::json!({}), cx);
            }
            commands::Command::ZoomOut => {
                self.run_engine_command("view.zoomOut", serde_json::json!({}), cx);
            }
            commands::Command::ZoomToFit => {
                self.run_engine_command("view.zoomFit", serde_json::json!({}), cx);
            }
            commands::Command::ZoomToSelection => {
                self.run_engine_command("view.zoomSelection", serde_json::json!({}), cx);
            }
            commands::Command::ZoomToActualSize => {
                self.run_engine_command("view.zoom100", serde_json::json!({}), cx);
            }
        }
        // A camera command moves no document state, so the chrome around the
        // canvas has to be told even though the canvas already notified.
        if command.is_camera() {
            cx.notify();
        }
    }

    /// Run one engine command against the session both panels share.
    ///
    /// The engine's commands are the operation surface. A shortcut, a menu
    /// item, the command palette, the CLI and a future agent all dispatch
    /// command ids, so an edit made by a key and an edit made by a click are
    /// the same edit and land in the same history.
    fn run_engine_command(&mut self, id: &str, params: serde_json::Value, cx: &mut Context<Self>) {
        self.engine_canvas
            .update(cx, |canvas, cx| canvas.run_engine_command(id, params, cx));
        self.drain_ui_requests(cx);
    }

    /// One control request, as a line of JSON: its reply as JSON, or `None` when the request
    /// only queued input (its acknowledgement comes when a frame takes it).
    ///
    /// The local channel's surface without a socket: inspect the UI state, inject input. The
    /// input it queues is not yet played into the canvas - that is the next slice.
    fn control(&mut self, line: &str, cx: &mut Context<Self>) -> Option<serde_json::Value> {
        let request = match Request::parse(line) {
            Ok(request) => request,
            Err(error) => return Some(Reply::bad_json(error).to_json()),
        };
        match request.method.as_str() {
            "ui.inspect" => {
                let answer = {
                    let tool = self.engine_canvas.read(cx).active_tool();
                    let session = self.session.borrow();
                    let variables = session
                        .doc()
                        .ok()
                        .map(|doc| VariablesModel::read(doc, &session.selection()));
                    let presenter = self.present.as_ref().map(|present| present.borrow());
                    Inspect {
                        presenter: presenter.as_deref(),
                        variables: variables.as_ref(),
                        tool: Some(tool),
                        panels: PanelsInspect {
                            left: self.left_width,
                            right: self.inspector.read(cx).width(),
                            left_collapsed: false,
                        },
                        status: self
                            .status_shown
                            .as_ref()
                            .map(|(message, _)| message.as_str()),
                        canvas: {
                            let canvas = self.engine_canvas.read(cx);
                            let rect = canvas.inspect_rect();
                            crate::engine::control::CanvasInspect {
                                rect: (rect[2] > rect[0] && rect[3] > rect[1]).then_some(rect),
                                uncovered: Some(canvas.uncovered_share()),
                            }
                        },
                        frame_stats: {
                            let stats = crate::diagnostics::snapshot();
                            let render = stats.get("shell_render");
                            let mut causes: Vec<(&'static str, u64)> = stats
                                .iter()
                                .filter_map(|(kind, stat)| Some((*kind, stat.counter?)))
                                .collect();
                            causes.sort_by(|a, b| b.1.cmp(&a.1));
                            causes.truncate(12);
                            crate::engine::control::FrameStatsInspect {
                                frames: render.and_then(|stat| stat.counter).unwrap_or(0),
                                causes,
                                timed: render.map(|stat| stat.samples).unwrap_or(0),
                                mean_ms: render.map(|stat| stat.mean_ms).unwrap_or(0.0),
                                max_ms: render.map(|stat| stat.max_ms).unwrap_or(0.0),
                            }
                        },
                        ..Inspect::default()
                    }
                    .json()
                };
                Some(Reply::ok(request.id.clone(), answer).to_json())
            }
            // The one write the inspection has: clearing the frame statistics.
            "ui.set" => {
                if request
                    .params
                    .get("resetFrameStats")
                    .and_then(serde_json::Value::as_bool)
                    == Some(true)
                {
                    crate::diagnostics::reset();
                }
                Some(Reply::ok(request.id.clone(), serde_json::json!({})).to_json())
            }
            "ui.input" => {
                let batch = match InputBatch::parse(&request.params) {
                    Ok(batch) => batch,
                    Err(error) => return Some(Reply::error(request.id.clone(), error).to_json()),
                };
                let doc = {
                    let session = self.session.borrow();
                    session.ds().ok().map(|ds| ds.uid)
                };
                self.control.push_control_input(
                    doc,
                    ViewportId(0),
                    request.id.clone(),
                    batch.events,
                );
                None
            }
            other => Some(
                Reply::error(request.id.clone(), format!("unknown method `{other}`")).to_json(),
            ),
        }
    }

    /// One control request, for the window-level tests.
    #[cfg(test)]
    pub fn test_control(
        &mut self,
        line: &str,
        cx: &mut Context<Self>,
    ) -> Option<serde_json::Value> {
        self.control(line, cx)
    }

    /// The events the control channel has queued, for the window-level tests.
    #[cfg(test)]
    pub fn test_queued_input(&self) -> usize {
        self.control.pending_input().len()
    }

    /// Answer the engine's requests for the shell after a command: the Inspector's tabs and
    /// Dev Mode, the shortcut sheet, the version compare window.
    ///
    /// Taken in one statement so no borrow is held across a handler; a request no surface here
    /// owns is put back rather than dropped, since another panel may own it.
    fn drain_ui_requests(&mut self, cx: &mut Context<Self>) {
        let requests = {
            let canvas = self.engine_canvas.read(cx);
            let session = canvas.session_handle();
            let requests = std::mem::take(&mut session.borrow_mut().ui_requests);
            requests
        };
        let mut unanswered = Vec::new();
        for request in requests {
            match request.kind.as_str() {
                "panel.design" => {
                    self.inspector
                        .update(cx, |inspector, cx| inspector.open_tab(0, cx));
                }
                "panel.prototype" => {
                    self.inspector
                        .update(cx, |inspector, cx| inspector.open_tab(1, cx));
                }
                "panel.designPrototype" => self.inspector.update(cx, |inspector, cx| {
                    let next = if inspector.tab() == 1 { 0 } else { 1 };
                    inspector.open_tab(next, cx);
                }),
                "panel.devMode" => self
                    .inspector
                    .update(cx, |inspector, cx| inspector.toggle_dev_mode(cx)),
                "panel.shortcuts" => {
                    self.shortcuts.borrow_mut().show();
                    cx.notify();
                }
                "view.versionCompare" => {
                    *self.version_compare.borrow_mut() = CompareView::requested(&request.data);
                    self.dialogs.open(Dialog::VersionCompare);
                    cx.notify();
                }
                // The copy-as menu ids: the shell puts what they name on the
                // system clipboard.
                "edit.copyAsText" => {
                    if let Some(text) = self.copy_as_text(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    }
                }
                "edit.copyAsCss" => {
                    if let Some(code) = self.copy_as_css(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(code));
                    }
                }
                "edit.copyAsSvg" => {
                    if let Some(svg) = self.copy_as_svg(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(svg));
                    }
                }
                "edit.copyAsPng" => {
                    if let Some(image) = self.copy_as_png(cx) {
                        cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image));
                    }
                }
                _ => unanswered.push(request),
            }
        }
        if !unanswered.is_empty() {
            let canvas = self.engine_canvas.read(cx);
            let session = canvas.session_handle();
            session.borrow_mut().ui_requests.extend(unanswered);
        }
    }

    /// A checkpoint of every open document every [`AUTOSAVE_SECS`], as the reference ticks it:
    /// the first tick only starts the clock, a pending vector click delays it, and each open
    /// document is checkpointed through the engine's `version.autosave`.
    ///
    /// There is no delayed wake-up here, so the checkpoint lands on the next frame after it is
    /// due rather than exactly on time.
    fn autosave_tick(&mut self) {
        let now = now_seconds();
        if self.next_autosave.is_some_and(|next| now < next) {
            return;
        }
        if self.next_autosave.is_some() && self.session.borrow().click_pending() {
            return;
        }
        if self.next_autosave.is_some() {
            let (active, count) = {
                let session = self.session.borrow();
                (session.active, session.docs.len())
            };
            for index in 0..count {
                self.session.borrow_mut().active = index;
                let _ = self
                    .session
                    .borrow_mut()
                    .execute("version.autosave", &serde_json::json!({}));
            }
            self.session.borrow_mut().active = active;
        }
        self.next_autosave = Some(now + crate::engine::clock::AUTOSAVE_SECS);
    }

    /// Ages the autosave clock past its deadline, for the window tests.
    #[cfg(test)]
    pub fn test_age_autosave(&mut self, cx: &mut Context<Self>) {
        self.next_autosave = Some(now_seconds() - 1.0);
        cx.notify();
    }

    /// Run a command that may talk to a server without waiting for it.
    ///
    /// The engine's [`start_background`](figcraft_engine::Session::start_background)
    /// runs the command until it needs an answer from the server; `done` gets
    /// the result then, or at once when no answer was needed. A failure is
    /// reported where the rest of the shell reports one, and runs no
    /// completion.
    ///
    /// A command already waiting is replaced, as the engine replaces its job:
    /// one completion per command, and the newer call owns the result.
    // No server-backed surface calls this yet; the mechanism is here for the
    // panels that will, so it is dead only in a build without tests.
    #[cfg_attr(not(test), expect(dead_code))]
    fn run_background(
        &mut self,
        id: &str,
        params: serde_json::Value,
        done: BackgroundDone,
        cx: &mut Context<Self>,
    ) {
        self.background_waiting.retain(|(command, _)| command != id);
        let result = self.session.borrow_mut().start_background(id, params);
        self.drain_ui_requests(cx);
        match result {
            Ok(Some(value)) => done(self, cx, value),
            Ok(None) => self.background_waiting.push((id.to_owned(), done)),
            Err(error) => self.background_failed(id, &error, cx),
        }
        cx.notify();
    }

    /// Stop waiting for command `id`: its answer is dropped when it arrives.
    // No caller yet, for the same reason as [`Self::run_background`].
    #[cfg_attr(not(test), expect(dead_code))]
    fn cancel_background(&mut self, id: &str) {
        self.session.borrow_mut().cancel_background(id);
        self.background_waiting.retain(|(command, _)| command != id);
    }

    /// Hand the results of finished background commands to their completions.
    ///
    /// Run every frame, because an answer arrives on the engine's time (a
    /// server reply), not on a key or a click: there is no event to hang it on.
    /// A result whose completion was cancelled is dropped, and an error is
    /// reported even when nothing waits for it any more, as the reference does.
    fn background_done(&mut self, cx: &mut Context<Self>) {
        loop {
            let next = self.session.borrow_mut().take_background_done();
            let Some((id, result)) = next else {
                break;
            };
            self.drain_ui_requests(cx);
            let done = take_waiting(&mut self.background_waiting, &id);
            match (result, done) {
                (Ok(value), Some(done)) => done(self, cx, value),
                (Ok(_), None) => {}
                (Err(error), _) => self.background_failed(&id, &error, cx),
            }
        }
    }

    /// Report a background command's failure the way a failed command is
    /// reported: in the log and in the status message.
    ///
    /// One that needs a selection is quietly ignored with nothing selected:
    /// the engine declines it, and that is not a failure worth a toast.
    fn background_failed(
        &mut self,
        id: &str,
        error: &figcraft_engine::EngineError,
        cx: &mut Context<Self>,
    ) {
        if error.is_nothing_selected() {
            return;
        }
        let message = error.to_string();
        eprintln!("spool_background_command_failed id={id} error={message}");
        self.save_status = Some((format!("{id}: {message}").into(), true));
        cx.notify();
    }

    /// Play the pointer events the control channel queued, and answer the batch once a frame
    /// has fed them to the engine. Keys, text, touches and scrolls are queued but not played yet.
    fn play_control_input(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let events = self.control.take_input();
        if events.is_empty() {
            return;
        }
        let queued = events.len();
        for event in events {
            match event {
                crate::engine::framework::InputEvent::Move { x, y } => {
                    self.control_pointer(figcraft_engine::tools::PointerKind::Move, x, y, cx);
                }
                crate::engine::framework::InputEvent::ButtonDown {
                    x,
                    y,
                    button: crate::engine::framework::PointerButton::Primary,
                } => self.control_pointer(figcraft_engine::tools::PointerKind::Down, x, y, cx),
                crate::engine::framework::InputEvent::ButtonUp {
                    x,
                    y,
                    button: crate::engine::framework::PointerButton::Primary,
                } => self.control_pointer(figcraft_engine::tools::PointerKind::Up, x, y, cx),
                crate::engine::framework::InputEvent::KeyPress { key, modifiers } => {
                    let modifiers = control_modifiers(modifiers);
                    self.engine_canvas
                        .update(cx, |canvas, cx| canvas.control_key(&key, modifiers, cx));
                }
                crate::engine::framework::InputEvent::KeyRelease { key, modifiers } => {
                    let modifiers = control_modifiers(modifiers);
                    self.engine_canvas
                        .update(cx, |canvas, cx| canvas.control_key_up(&key, modifiers, cx));
                }
                crate::engine::framework::InputEvent::Text { text } => {
                    self.engine_canvas
                        .update(cx, |canvas, cx| canvas.control_text(&text, window, cx));
                }
                crate::engine::framework::InputEvent::Scroll { dx, dy, modifiers } => {
                    // A control scroll carries no position: it acts at the canvas origin
                    // (a pan does not care, a zoom anchors there).
                    self.engine_canvas.update(cx, |canvas, cx| {
                        canvas.control_scroll(
                            dx,
                            dy,
                            gpui::point(0.0, 0.0),
                            control_mods(modifiers),
                            cx,
                        )
                    });
                }
                _ => {}
            }
        }
        // The frame took the batch: its acknowledgement goes out.
        for ack in self.control.take_input_acks(ViewportId(0)) {
            self.control.push_reply(crate::engine::framework::Reply::ok(
                ack.id.clone(),
                serde_json::json!({ "queued": queued }),
            ));
        }
    }

    /// Take the socket's lines into the control channel, and keep the ones whose
    /// reply comes from a later frame.
    fn serve_control(&mut self, cx: &mut Context<Self>) {
        loop {
            let Some(incoming) = self
                .control_server
                .as_ref()
                .and_then(crate::engine::control_server::ControlServer::try_recv)
            else {
                break;
            };
            let id = serde_json::from_str::<serde_json::Value>(&incoming.line)
                .ok()
                .and_then(|line| line.get("id").cloned())
                .unwrap_or(serde_json::Value::Null);
            match self.control(&incoming.line, cx) {
                // Answered now: the connection writes it.
                Some(answer) => {
                    incoming.gate.answer(answer.to_string());
                }
                // Queued: the outbox answers it once a frame took it.
                None => self.control_waiting.push((id, incoming.gate)),
            }
        }
    }

    /// Send the outbox's replies to the connections waiting for them.
    ///
    /// A reply no connection waits for stays in the outbox: it is another
    /// consumer's (a test's, or a surface added later), and taking it would be
    /// losing it.
    fn drain_control_replies(&mut self) {
        let mut kept = Vec::new();
        for reply in self.control.drain_outbox() {
            let id = reply.id.clone();
            let line = reply.to_json().to_string();
            let position = self
                .control_waiting
                .iter()
                .position(|(waiting, _)| *waiting == id);
            match position {
                Some(position) => {
                    let (_, gate) = self.control_waiting.remove(position);
                    gate.answer(line);
                }
                None => kept.push(reply),
            }
        }
        for reply in kept {
            self.control.push_reply(reply);
        }
    }

    /// One injected pointer event, at a window point.
    fn control_pointer(
        &mut self,
        kind: figcraft_engine::tools::PointerKind,
        x: f64,
        y: f64,
        cx: &mut Context<Self>,
    ) {
        let at = gpui::point(x as f32, y as f32);
        self.engine_canvas.update(cx, |canvas, cx| {
            canvas.control_pointer(kind, at, crate::engine::canvas::Mods::default(), cx)
        });
    }

    /// The control server to serve, for the window-level tests.
    #[cfg(test)]
    pub fn test_set_control_server(
        &mut self,
        server: crate::engine::control_server::ControlServer,
    ) {
        self.control_server = Some(server);
    }

    /// The replies the control channel has ready, for the window-level tests.
    #[cfg(test)]
    pub fn test_outbox(&mut self) -> Vec<crate::engine::framework::Reply> {
        self.control.drain_outbox()
    }

    /// Run an engine command and its requests, for the window-level tests.
    #[cfg(test)]
    pub fn test_run_engine_command(
        &mut self,
        id: &str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        self.run_engine_command(id, params, cx);
    }

    /// Run a background command, for the window-level tests.
    #[cfg(test)]
    pub(crate) fn test_run_background(
        &mut self,
        id: &str,
        params: serde_json::Value,
        done: BackgroundDone,
        cx: &mut Context<Self>,
    ) {
        self.run_background(id, params, done, cx);
    }

    /// Cancel a background command, for the window-level tests.
    #[cfg(test)]
    pub(crate) fn test_cancel_background(&mut self, id: &str) {
        self.cancel_background(id);
    }

    /// Whether command `id` is waiting for a server, for the window-level tests.
    #[cfg(test)]
    pub(crate) fn test_waiting_for(&self, id: &str) -> bool {
        self.background_waiting
            .iter()
            .any(|(command, _)| command == id)
    }

    /// The selected text layers' characters, one per line: what Copy as text puts on the
    /// clipboard.
    fn copy_as_text(&self, cx: &App) -> Option<String> {
        let session = self.engine_canvas.read(cx).session_handle();
        let session = session.borrow();
        let doc = session.doc().ok()?;
        let texts: Vec<String> = session
            .selection()
            .iter()
            .filter_map(|id| doc.node(*id))
            .filter_map(|node| node.kind.text().map(|text| text.characters.clone()))
            .collect();
        Some(texts.join("\n"))
    }

    /// The first selected layer's code as CSS puts on the clipboard.
    fn copy_as_css(&self, cx: &App) -> Option<String> {
        use figcraft_engine::codegen::CodeLang;

        let session = self.engine_canvas.read(cx).session_handle();
        let session = session.borrow();
        let doc = session.doc().ok()?;
        let first = *session.selection().first()?;
        Some(figcraft_engine::codegen::code_for(
            doc,
            first,
            CodeLang::Css,
        ))
    }

    /// The selection as SVG, as Copy as SVG puts it on the clipboard.
    fn copy_as_svg(&self, cx: &App) -> Option<String> {
        let session = self.engine_canvas.read(cx).session_handle();
        let session = session.borrow();
        let doc = session.doc().ok()?;
        figcraft_engine::cmd::file::copy_svg(doc, &session.selection())
    }

    /// The selection rendered at 2x and PNG-encoded, as Copy as PNG puts it on the
    /// clipboard.
    fn copy_as_png(&self, cx: &App) -> Option<gpui::Image> {
        use std::sync::atomic::{AtomicU64, Ordering};

        static NEXT: AtomicU64 = AtomicU64::new(1);

        let session = self.engine_canvas.read(cx).session_handle();
        let session = session.borrow();
        let doc = session.doc().ok()?;
        let mut pixmap = figcraft_engine::cmd::file::copy_png(doc, &session.selection())?;
        // Clipboard images are read as sRGB.
        figcraft_render::to_srgb(&mut pixmap, doc.color_profile);
        let (width, height) = (pixmap.width(), pixmap.height());
        let buffer = image::RgbaImage::from_raw(width, height, figcraft_render::to_rgba8(&pixmap))?;
        let mut bytes = Vec::new();
        image::DynamicImage::ImageRgba8(buffer)
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .ok()?;
        Some(gpui::Image {
            format: gpui::ImageFormat::Png,
            bytes,
            id: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }

    /// Open a rename on the selection — `Enter` or `F2`.
    ///
    /// The Inspector owns the one rename model, whichever surface asked for it:
    /// the Layers panel states a rename request and this states the same kind of
    /// request, so a name typed from the canvas is the same buffer, the same
    /// commit, and the same Escape behaviour as one typed from the panel.
    ///
    /// Only a single selection. Figma renames the layer it has selected and
    /// does nothing otherwise, and renaming forty layers into one string would
    /// not be a rename.
    fn rename_selection(&mut self, cx: &mut Context<Self>) {
        // The engine's selection, and the engine's identity.
        let ids = self.engine_canvas.read(cx).selection();
        let [id] = ids.as_slice() else {
            return;
        };
        self.inspector.update(cx, |inspector, cx| {
            inspector.open_rename(*id, cx);
            cx.notify();
        });
    }

    /// Save the open project and report what actually happened.
    ///
    /// Goes through the engine's document, so there is exactly one save path,
    /// and says what could not be written rather than implying everything
    /// persisted.
    fn save_project(&mut self, cx: &mut Context<Self>) {
        // The ENGINE's document is what is saved, because the engine is what the
        // user has been editing.
        let Some(root) = self.project_root.clone() else {
            self.save_status = Some(("No project open".into(), true));
            cx.notify();
            return;
        };
        let document = {
            let canvas = self.engine_canvas.read(cx);
            canvas.with_session(|session| session.doc().ok().cloned())
        };
        let Some(document) = document else {
            self.save_status = Some(("Save failed: no open document".into(), true));
            cx.notify();
            return;
        };
        let status = match crate::engine::source_edits::save_engine_document(&root, &document) {
            Ok(outcome)
                if outcome.written.is_empty()
                    && outcome.unsupported.is_empty()
                    && outcome.notes.is_empty() =>
            {
                "No changes to save".to_owned()
            }
            Ok(outcome) => {
                let mut parts = Vec::new();
                if !outcome.written.is_empty() {
                    parts.push(format!("Saved {} file(s)", outcome.written.len()));
                }
                if !outcome.unsupported.is_empty() {
                    let names: Vec<&str> = outcome
                        .unsupported
                        .iter()
                        .map(|edit| edit.node.as_str())
                        .collect();
                    parts.push(format!("not saved: {}", names.join(", ")));
                }
                // The notes are project-level facts the save wants the user to
                // know -- that the metadata is version 2 and was left alone, for
                // instance. They are not failures, so they are not counted as
                // such.
                parts.extend(outcome.notes.iter().cloned());
                if parts.is_empty() {
                    "No changes to save".to_owned()
                } else {
                    parts.join("; ")
                }
            }
            Err(error) => format!("Save failed: {error}"),
        };
        let failed = status.starts_with("Save failed");
        eprintln!("spool_save_command {status}");
        self.save_status = Some((status.into(), failed));
        cx.notify();
    }

    /// The New Project affordance, and the prompt when one is open.
    ///
    /// Deliberately a button and a typed path. GPUI has no file dialog, and this
    /// milestone is not the place to add a platform dependency and a second way
    /// to choose a directory; the project's location is one string and is typed.
    fn new_project_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let button = div()
            .id("new-project-button")
            // GPUI's hook for locating an element from a test; a no-op in release builds.
            .debug_selector(|| "new-project-button".to_owned())
            .flex()
            .items_center()
            .gap_1()
            .px(px(9.0))
            .py(px(5.0))
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.new_project = match this.new_project.take() {
                    Some(_) => None,
                    None => Some(NewProjectPrompt::opening()),
                };
                cx.notify();
            }))
            .child("+");
        let button = div().relative().child(button);
        if self.new_project.is_none() {
            return button;
        }
        div()
            .relative()
            .child(button)
            .child(self.new_project_prompt())
    }

    /// The open prompt: the path being typed, and what Enter will do with it.
    fn new_project_prompt(&self) -> impl IntoElement {
        let buffer = self
            .new_project
            .as_ref()
            .map(|prompt| prompt.buffer.as_str())
            .unwrap_or_default();
        let shown = if buffer.is_empty() {
            format!("{}MyProject.spool", home_directory_prefix())
        } else {
            buffer.to_owned()
        };
        div()
            .id("new-project-prompt")
            .absolute()
            .top(px(34.0))
            .left(px(0.0))
            .w(px(360.0))
            .p(px(10.0))
            .rounded_lg()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .shadow_lg()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("New Spool Project"),
            )
            .child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().canvas))
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .text_xs()
                    .text_color(if buffer.is_empty() {
                        rgb(theme::tokens_now().text_tertiary)
                    } else {
                        rgb(theme::tokens_now().text)
                    })
                    .child(shown),
            )
            .child(div().text_xs().text_color(rgb(theme::tokens_now().text_tertiary)).child(
                "The directory name is the project name. Enter creates and opens it; Esc cancels.",
            ))
    }

    /// The menu bar: the engine's catalog, each top-level menu a title that opens the
    /// ported popup.
    fn menu_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Read where it draws: the appearance can change at runtime.
        let t = theme::tokens_now();
        div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(8.0))
            .h(px(26.0))
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .children({
                let mut titles = Vec::new();
                for (index, node) in crate::engine::menus::tree().iter().enumerate() {
                    let Some(title) = node.title() else { continue };
                    let items = node.items().to_vec();
                    let title = title.to_owned();
                    titles.push(
                        div()
                            .id(SharedString::from(format!("menu-{index}")))
                            .debug_selector(move || format!("menu-{index}"))
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded_md()
                            .text_xs()
                            .text_color(rgb(t.text_secondary))
                            .hover(|style| style.bg(rgb(t.hover)))
                            .cursor_pointer()
                            .child(SharedString::from(title))
                            .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                                let at = event.position();
                                this.menu = Some(menu_of(&items));
                                this.menu_state.borrow_mut().toggle(
                                    "shell-menu",
                                    crate::engine::panel_menu::Rect::new(
                                        f32::from(at.x),
                                        f32::from(at.y),
                                        0.0,
                                        0.0,
                                    ),
                                );
                                if !this.menu_state.borrow().is_open("shell-menu") {
                                    this.menu = None;
                                }
                                cx.notify();
                            })),
                    );
                }
                titles
            })
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Read where it draws: the appearance can change at runtime.
        let t = theme::tokens_now();
        let left = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.0))
                    .rounded_md()
                    .bg(rgb(t.selected_row))
                    .text_color(rgb(t.accent))
                    .text_sm()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("S"),
            )
            .child(
                // The wordmark opens About until the app menu is ported.
                div()
                    .id("about-spool")
                    .text_size(px(15.0))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(t.text))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _event, _window, cx| {
                        this.dialogs.open(Dialog::Credits);
                        cx.notify();
                    }))
                    .child("Spool"),
            )
            .child(div().w(px(1.0)).h(px(22.0)).bg(rgb(t.border)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(div().text_sm().text_color(rgb(t.text)).child("Fieldnotes"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.text_tertiary))
                            .child(format!("Website  /  {}", PAGES[self.selected_page])),
                    ),
            )
            .child(self.new_project_button(cx));

        let mut tools = div()
            .flex()
            .items_center()
            .gap(px(3.0))
            .p(px(4.0))
            .rounded_lg()
            .bg(rgb(t.panel))
            .border_1()
            .border_color(rgb(t.border));
        for (index, (icon, label, _shortcut, tool)) in TOOLS.iter().enumerate() {
            let selected = self.engine_tool_is_highlighted(engine_tool_name(*tool), cx);
            let background = if selected { t.hover } else { t.panel };
            let foreground = if selected { t.text } else { t.text_secondary };
            let tool = engine_tool_name(*tool);
            tools = tools.child(
                div()
                    .id(SharedString::from(format!("top-tool-{index}")))
                    // GPUI's hook for locating an element from a test; a
                    // no-op in release builds. Lets the interaction tests click
                    // the actual toolbar button instead of calling the command
                    // the button is bound to.
                    .debug_selector(|| format!("tool-{label}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(9.0))
                    .py(px(7.0))
                    .rounded_md()
                    .bg(rgb(background))
                    .hover(|style| style.bg(rgb(t.hover)))
                    .active(|style| style.opacity(0.78))
                    .text_sm()
                    .text_color(rgb(foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_engine_tool(tool, cx);
                    }))
                    .child(*icon)
                    .child(div().text_xs().child(*label)),
            );
        }

        let present = div()
            .id("present-button")
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.0))
            .py(px(8.0))
            .rounded_md()
            .bg(rgb(t.selected_row))
            .hover(|style| style.bg(rgb(0x343954)))
            .active(|style| style.opacity(0.78))
            .text_sm()
            .text_color(rgb(t.accent))
            .on_click(cx.listener(|this, _, window, cx| {
                this.start_presentation(window, cx);
            }))
            .child("▶")
            .child("Present");

        let mut share = div().relative().child(
            div()
                .id("share-button")
                .flex()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .py(px(8.0))
                .rounded_md()
                .bg(rgb(t.field))
                .border_1()
                .border_color(rgb(t.border))
                .hover(|style| style.bg(rgb(t.hover)))
                .active(|style| style.opacity(0.78))
                .text_sm()
                .text_color(rgb(t.text))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.share_open = !this.share_open;
                    this.export_open = false;
                    cx.notify();
                }))
                .child("↗")
                .child("Share"),
        );
        if self.share_open {
            share = share.child(share_popover());
        }

        let mut export = div().relative().child(
            div()
                .id("export-button")
                .flex()
                .items_center()
                .gap_2()
                .px(px(12.0))
                .py(px(8.0))
                .rounded_md()
                .bg(rgb(t.field))
                .border_1()
                .border_color(rgb(t.border))
                .hover(|style| style.bg(rgb(t.hover)))
                .active(|style| style.opacity(0.78))
                .text_sm()
                .text_color(rgb(t.text))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.export_open = !this.export_open;
                    this.share_open = false;
                    cx.notify();
                }))
                .child("⇧")
                .child("Export"),
        );
        if self.export_open {
            export = export.child(export_popover());
        }

        let agent = div()
            .id("agent-toggle")
            .flex()
            .items_center()
            .gap_2()
            .px(px(12.0))
            .py(px(8.0))
            .rounded_md()
            .bg(rgb(t.selected_row))
            .hover(|style| style.bg(rgb(0x343954)))
            .active(|style| style.opacity(0.78))
            .text_sm()
            .text_color(rgb(t.text))
            .on_click(cx.listener(|this, _, _, cx| {
                this.ai_open = !this.ai_open;
                cx.notify();
            }))
            .child("✦")
            .child(if self.ai_open {
                "Hide agent"
            } else {
                "Ask Spool"
            });

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(62.0))
            .px(px(14.0))
            .bg(rgb(t.bg))
            .border_b_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .child(left)
            .child(tools)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(self.zoom_control(cx))
                    .child(present)
                    .child(share)
                    .child(export)
                    .child(agent)
                    .child(self.language_control(cx))
                    .child(self.notices_button(cx)),
            )
    }

    /// The bell: the session's messages, with a dot while some are unread. The list marks them
    /// read when it closes, as the reference's does.
    fn notices_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = self.notices.unread();
        let open = self.notices.is_open();
        let mut bell = div().relative().child(
            div()
                .id("alerts-button")
                .debug_selector(|| "alerts-button".to_owned())
                // The bell is the list's menu button: a button carrying the
                // list's expanded state, so assistive technology announces
                // whether the notices are open.
                .role(Role::Button)
                .aria_label(if unread == 0 {
                    "Alerts".to_owned()
                } else {
                    format!("Alerts, {unread} unread")
                })
                .aria_expanded(open)
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.0))
                .py(px(8.0))
                .rounded_md()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.notices.set_open(!this.notices.is_open());
                    cx.notify();
                }))
                .child("Alerts")
                .when(unread > 0, |button| {
                    button.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .min_w(px(14.0))
                            .h(px(14.0))
                            .rounded_full()
                            .bg(rgb(theme::tokens_now().accent))
                            .text_color(rgb(theme::tokens_now().bg))
                            .text_size(px(9.0))
                            .child(unread.to_string()),
                    )
                }),
        );
        if open {
            let now = figcraft_engine::cmd::comment::now_secs();
            let mut rows = div()
                .id("alerts-rows")
                .flex()
                .flex_col()
                .max_h(px(320.0))
                .overflow_y_scroll();
            let mut any = false;
            for (index, notice) in self.notices.recent().enumerate() {
                any = true;
                let unread = !notice.read;
                let time = crate::engine::canvas::comments::ago_long(notice.at, now);
                // The selector carries the words, so a window test can assert what the
                // row says rather than only that some row is there.
                let shown = time.clone();
                let text = notice.text.clone();
                let copied = text.clone();
                rows = rows.child(
                    div()
                        .id(SharedString::from(format!("alert-{index}")))
                        .debug_selector(move || format!("alert-{index}"))
                        .flex()
                        .items_start()
                        .gap_2()
                        .px(px(14.0))
                        .py(px(8.0))
                        .text_xs()
                        .text_color(rgb(if unread {
                            theme::tokens_now().text
                        } else {
                            theme::tokens_now().text_secondary
                        }))
                        .when(unread, |row| {
                            row.child(
                                div()
                                    .debug_selector(move || format!("alert-unread-{index}"))
                                    .mt(px(4.0))
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(theme::tokens_now().accent)),
                            )
                        })
                        .child(
                            div().flex().flex_col().gap_1().child(text).child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .debug_selector(move || format!("alert-time-{index}-{shown}"))
                                    .text_color(rgb(theme::tokens_now().text_tertiary))
                                    .child(time)
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("alert-copy-{index}")))
                                            .debug_selector(move || format!("alert-copy-{index}"))
                                            .text_color(rgb(theme::tokens_now().accent))
                                            .cursor_pointer()
                                            .hover(|style| {
                                                style.text_color(rgb(theme::tokens_now().text))
                                            })
                                            .child("Copy")
                                            .on_click(cx.listener(move |_, _, _, cx| {
                                                cx.write_to_clipboard(
                                                    gpui::ClipboardItem::new_string(copied.clone()),
                                                );
                                            })),
                                    ),
                            ),
                        ),
                );
            }
            let mut list = div()
                .id("alerts-list")
                .debug_selector(|| "alerts-list".to_owned())
                // The popup is a menu, the role its trigger's expanded state
                // describes.
                .role(Role::Menu)
                .absolute()
                .top(px(40.0))
                .right(px(0.0))
                .flex()
                .flex_col()
                .w(px(320.0))
                .max_h(px(360.0))
                .rounded_lg()
                .bg(rgb(theme::tokens_now().field))
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .shadow_lg();
            if any {
                list = list.child(rows).child(
                    div()
                        .id("alerts-clear")
                        .debug_selector(|| "alerts-clear".to_owned())
                        .px(px(14.0))
                        .py(px(8.0))
                        .border_t_1()
                        .border_color(rgb(theme::BORDER_SOFT))
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .child("Clear all")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notices.clear();
                            cx.notify();
                        })),
                );
            } else {
                list = list.child(
                    div()
                        .px(px(14.0))
                        .py(px(8.0))
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child("Nothing yet."),
                );
            }
            bell = bell.child(list);
        }
        bell
    }

    fn zoom_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // The engine's own camera, so the readout cannot drift from what the
        // canvas is actually showing.
        let label = format!(
            "{}%",
            (self.engine_canvas.read(cx).view().zoom * 100.0).round() as i64
        );
        let mut control = div().relative().child(
            div()
                .id("zoom-control")
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.0))
                .py(px(8.0))
                .rounded_md()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.zoom_open = !this.zoom_open;
                    this.share_open = false;
                    this.export_open = false;
                    cx.notify();
                }))
                .child(label)
                .child("⌄"),
        );
        if self.zoom_open {
            control = control.child(self.zoom_menu(cx));
        }
        control
    }

    fn zoom_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .top(px(38.0))
            .right(px(0.0))
            .flex()
            .flex_col()
            .gap_1()
            .w(px(116.0))
            .p(px(6.0))
            .rounded_lg()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .shadow_lg()
            .child(self.zoom_option("25%", Some(25), cx))
            .child(self.zoom_option("50%", Some(50), cx))
            .child(self.zoom_option("100%", Some(100), cx))
            .child(self.zoom_option("200%", Some(200), cx))
            .child(div().h(px(1.0)).my(px(3.0)).bg(rgb(theme::BORDER_SOFT)))
            .child(self.zoom_option("Fit", None, cx))
    }

    fn zoom_option(
        &self,
        label: &'static str,
        zoom_percent: Option<u32>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id(SharedString::from(format!("zoom-option-{label}")))
            .px(px(9.0))
            .py(px(8.0))
            .rounded_md()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .on_click(cx.listener(move |this, _, _, cx| {
                // The engine's own camera commands, so the zoom a menu item
                // asks for is the zoom the engine's keymap and the CLI ask
                // for.
                match zoom_percent {
                    Some(percent) => {
                        this.run_engine_command(
                            "view.set",
                            serde_json::json!({ "zoom": f64::from(percent) / 100.0 }),
                            cx,
                        );
                    }
                    None => {
                        this.run_engine_command("view.zoomFit", serde_json::json!({}), cx);
                    }
                }
                this.zoom_open = false;
                cx.notify();
            }))
            .child(label)
    }

    /// The command palette, over everything while it is open: the query row and the
    /// matching commands, each with its shortcut. Clicking a row runs it, exactly as
    /// Enter on the first match does.
    fn palette_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let platform = figcraft_engine::keymap::Platform::current();
        let mut rows = div().flex().flex_col().py(px(4.0));
        for (index, entry) in palette::filter(&self.palette_query)
            .into_iter()
            .take(12)
            .enumerate()
        {
            let shortcut = entry.shortcut(platform).unwrap_or_default();
            let label = entry.label.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("palette-row-{index}")))
                    .debug_selector(move || format!("palette-row-{index}"))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_4()
                    .px(px(14.0))
                    .py(px(7.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_palette_entry(&entry, cx);
                        cx.notify();
                    }))
                    .child(label)
                    .child(
                        div()
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .child(shortcut),
                    ),
            );
        }
        div()
            .absolute()
            .top(px(72.0))
            .left(px(0.0))
            .right(px(0.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .id("palette")
                    .debug_selector(|| "palette".to_owned())
                    .flex()
                    .flex_col()
                    .w(px(560.0))
                    .max_h(px(420.0))
                    .overflow_hidden()
                    .rounded_lg()
                    .bg(rgb(theme::tokens_now().field))
                    .border_1()
                    .border_color(rgb(theme::tokens_now().border))
                    .shadow_lg()
                    .child(
                        div()
                            .id("palette-query")
                            .debug_selector(|| "palette-query".to_owned())
                            .px(px(14.0))
                            .py(px(10.0))
                            .border_b_1()
                            .border_color(rgb(theme::BORDER_SOFT))
                            .text_sm()
                            .text_color(rgb(theme::tokens_now().text))
                            .child(format!("{}|", self.palette_query)),
                    )
                    .child(rows),
            )
    }

    /// The language menu's button: the current language's code, and a caret.
    ///
    /// Choosing a language is [`i18n::set`] and a repaint. Nothing re-renders
    /// itself: every string is looked up through `tr` while it is drawn, so the
    /// next frame is the switch.
    fn language_control(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut control = div().relative().child(
            div()
                .id("language-control")
                .debug_selector(|| "language-control".to_owned())
                .flex()
                .items_center()
                .gap_2()
                .px(px(10.0))
                .py(px(8.0))
                .rounded_md()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.language_open = !this.language_open;
                    this.share_open = false;
                    this.export_open = false;
                    this.zoom_open = false;
                    cx.notify();
                }))
                .child(i18n::current_code().to_uppercase())
                .child("⌄"),
        );
        if self.language_open {
            control = control.child(self.language_menu(cx));
        }
        control
    }

    /// Every catalog by its own name, the current one marked.
    fn language_menu(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = i18n::current_code();
        let mut menu = div()
            .id("language-menu")
            .debug_selector(|| "language-menu".to_owned())
            .absolute()
            .top(px(38.0))
            .right(px(0.0))
            .flex()
            .flex_col()
            .gap_1()
            .w(px(200.0))
            .max_h(px(360.0))
            .overflow_y_scroll()
            .p(px(6.0))
            .rounded_lg()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .shadow_lg()
            .child(
                div()
                    .px(px(9.0))
                    .py(px(6.0))
                    .text_xs()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(i18n::tr("Language")),
            );
        for lang in i18n::languages() {
            let selected = lang.code == current;
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("language-option-{}", lang.code)))
                    .debug_selector(move || format!("language-option-{}", lang.code))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(9.0))
                    .py(px(8.0))
                    .rounded_md()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .text_xs()
                    .text_color(rgb(if selected {
                        theme::tokens_now().text
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        i18n::set(lang.code, None);
                        this.language_open = false;
                        cx.notify();
                    }))
                    .child(lang.name)
                    .when(selected, |row| row.child("✓")),
            );
        }
        menu
    }

    fn left_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut pages = div().flex().flex_col().gap_1().px(px(10.0)).pb(px(14.0));
        for (index, page) in PAGES.iter().enumerate() {
            let selected = self.selected_page == index;
            let background = if selected {
                theme::tokens_now().hover
            } else {
                theme::tokens_now().panel
            };
            let foreground = if selected {
                theme::tokens_now().text
            } else {
                theme::tokens_now().text_secondary
            };
            pages = pages.child(
                div()
                    .id(SharedString::from(format!("page-{index}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(30.0))
                    .px(px(9.0))
                    .rounded_md()
                    .bg(rgb(background))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .text_sm()
                    .text_color(rgb(foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_page = index;
                        cx.notify();
                    }))
                    .child(if selected { "◉" } else { "○" })
                    .child(*page),
            );
        }

        // Not `.cached(..)`: the engine panel paints its own rows, and caching
        // it inside a `cached_style` element has nothing to cache.
        let tree = self.engine_layers.clone();

        div()
            .id("left-sidebar")
            .debug_selector(|| "left-sidebar".to_owned())
            .flex()
            .flex_col()
            .w(px(self.left_width))
            .flex_shrink_0()
            .bg(rgb(theme::tokens_now().panel))
            .border_r_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .pt(px(15.0))
                    .pb(px(9.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child("PAGES"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .child("+"),
                    ),
            )
            .child(pages)
            .child(div().h(px(1.0)).bg(rgb(theme::BORDER_SOFT)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.0))
                    .pt(px(14.0))
                    .pb(px(8.0))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child("LAYERS"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .child("+"),
                    ),
            )
            .child(tree)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .justify_end()
                    .p(px(12.0))
                    .child(
                        div()
                            .id("prototype-workspace")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px(px(9.0))
                            .py(px(8.0))
                            .rounded_md()
                            .bg(rgb(theme::tokens_now().bg))
                            .border_1()
                            .border_color(rgb(theme::BORDER_SOFT))
                            .cursor_pointer()
                            // The Prototype workspace opens the Prototype tab,
                            // which is a MODE as well as a panel: the canvas
                            // draws the prototype's connections while it is
                            // open.
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inspector.update(cx, |inspector, cx| {
                                    inspector.open_tab(1, cx);
                                });
                            }))
                            .child(
                                div()
                                    .size(px(7.0))
                                    .rounded_full()
                                    .bg(rgb(theme::tokens_now().text_tertiary)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::tokens_now().text_secondary))
                                    .child("Prototype workspace"),
                            ),
                    ),
            )
    }

    fn tool_palette(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut palette = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w(px(58.0))
            .p(px(5.0))
            .rounded_lg()
            .bg(rgb(theme::tokens_now().panel))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for (index, (icon, label, _shortcut, tool)) in TOOLS.iter().enumerate() {
            let selected = self.engine_tool_is_highlighted(engine_tool_name(*tool), cx);
            let background = if selected {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().panel
            };
            let foreground = if selected {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().text_secondary
            };
            let tool = engine_tool_name(*tool);
            palette = palette.child(
                div()
                    .id(SharedString::from(format!("palette-tool-{index}")))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .w(px(46.0))
                    .h(px(43.0))
                    .rounded_md()
                    .bg(rgb(background))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .active(|style| style.opacity(0.78))
                    .text_color(rgb(foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_engine_tool(tool, cx);
                    }))
                    .child(div().text_sm().child(*icon))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .child(*label),
                    ),
            );
        }
        palette
    }

    fn canvas_area(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .relative()
            .overflow_hidden()
            .bg(rgb(theme::tokens_now().canvas))
            .child(self.engine_canvas.clone());

        // A new message starts the toast over and joins the session's log; one that has
        // shown its seconds goes.
        if self.save_status != self.status_shown {
            self.status_shown = self.save_status.clone();
            self.status_clock = ToastClock::Raised;
            if let Some((message, _)) = &self.save_status {
                let at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|since| since.as_secs())
                    .unwrap_or_default();
                self.notices.push(message, at);
            }
        }
        let showing = if self.save_status.is_some() {
            let shows = self.status_clock.shows(now_seconds());
            if shows {
                // The toast goes by itself: keep drawing until it does (the
                // reference asks for a repaint after the time left).
                cx.notify();
            } else {
                self.save_status = None;
                self.status_shown = None;
            }
            shows
        } else {
            false
        };
        if showing {
            if let Some((message, failed)) = &self.save_status {
                content = content.child(
                    div()
                        .absolute()
                        .left(px(16.0))
                        .bottom(px(16.0))
                        .rounded_md()
                        .px(px(10.0))
                        .py(px(6.0))
                        .bg(rgb(0x1b1e24))
                        .text_color(rgb(if *failed { 0xff8a8a } else { 0xd8dbe2 }))
                        .text_xs()
                        .child(message.clone()),
                );
            }
        }

        if self.ai_open {
            content = content.child(self.agent_panel(cx));
        }

        div()
            .flex()
            .flex_1()
            .gap_3()
            .p(px(12.0))
            .overflow_hidden()
            .bg(rgb(theme::tokens_now().canvas))
            .child(self.tool_palette(cx))
            .child(content)
    }

    fn agent_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .right(px(22.0))
            .bottom(px(20.0))
            .flex()
            .flex_col()
            .gap_3()
            .w(px(340.0))
            .p(px(16.0))
            .rounded_lg()
            .bg(rgb(0x1b1e24))
            .border_1()
            .border_color(rgb(0x343944))
            .shadow_lg()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .size(px(27.0))
                                    .rounded_full()
                                    .bg(rgb(theme::tokens_now().selected_row))
                                    .text_color(rgb(theme::tokens_now().accent))
                                    .child("✦"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(rgb(theme::tokens_now().text))
                                            .child("Spool Agent"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(theme::tokens_now().text_tertiary))
                                            .child("Local model · not connected"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("close-agent")
                            .px(px(5.0))
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai_open = false;
                                cx.notify();
                            }))
                            .child("×"),
                    ),
            )
            .child(
                div()
                    .text_size(px(17.0))
                    .line_height(px(22.0))
                    .text_color(rgb(theme::tokens_now().text))
                    .child("What should we make better?"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(agent_suggestion("✳", "Improve the selected section"))
                    .child(agent_suggestion("↗", "Create a responsive version"))
                    .child(agent_suggestion("◇", "Explore a visual direction")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(11.0))
                    .py(px(9.0))
                    .rounded_md()
                    .bg(rgb(theme::tokens_now().bg))
                    .border_1()
                    .border_color(rgb(theme::tokens_now().border))
                    .text_sm()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("Ask about this design…")
                    .child(
                        div()
                            .size(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(rgb(theme::tokens_now().selected_row))
                            .text_color(rgb(theme::tokens_now().accent))
                            .child("↑"),
                    ),
            )
    }

    /// Whether the home screen takes the editor's place: no project is open.
    ///
    /// The window-level field tests drive the editor through a shell built with
    /// no project, so in a test build they keep the editor they were written
    /// against; a person with no project open gets the home screen.
    fn shows_home(&self) -> bool {
        self.project_root.is_none() && !cfg!(test)
    }

    fn render_body(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div().flex().flex_1().overflow_hidden();
        if self.narrow {
            // One panel at a time, opened from the strip of buttons.
            body = body.child(self.mobile_panel_buttons(cx));
            if self.mobile_panel == Some(crate::engine::state::MobilePanel::Left) {
                body = body.child(self.left_sidebar(cx));
            }
            body = body.child(self.canvas_area(cx));
            if self.mobile_panel == Some(crate::engine::state::MobilePanel::Right) {
                body = body.child(self.inspector.clone());
            }
            return body;
        }
        body.child(self.left_sidebar(cx))
            .child(self.canvas_area(cx))
            // The Inspector is its own view: it reads the canvas, holds its own
            // interaction state, and repaints itself when the document changes.
            // Mounting it is the whole integration — the shell has no say in
            // what a property row looks like or what a drag means.
            .child(self.inspector.clone())
    }

    /// A narrow window's two buttons for the side panels; the open one closes again.
    fn mobile_panel_buttons(&self, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::engine::state::MobilePanel;
        let mut strip = div()
            .id("mobile-panels")
            .debug_selector(|| "mobile-panels".to_owned())
            .flex()
            .flex_col()
            .items_center()
            .flex_shrink_0()
            .w(px(crate::engine::state::MOBILE_STRIP))
            .pt(px(8.0))
            .gap_1();
        for (side, icon, selector) in [
            (MobilePanel::Left, "▤", "mobile-panel-left"),
            (MobilePanel::Right, "◫", "mobile-panel-right"),
        ] {
            let open = self.mobile_panel == Some(side);
            strip = strip.child(
                div()
                    .id(selector)
                    .debug_selector(move || selector.to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(40.0))
                    .h(px(40.0))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(theme::BORDER_SOFT))
                    .bg(rgb(if open {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().panel
                    }))
                    .text_color(rgb(if open {
                        theme::tokens_now().bg
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .cursor_pointer()
                    .child(icon)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mobile_panel = if open { None } else { Some(side) };
                        this.save_preferences(cx);
                        cx.notify();
                    })),
            );
        }
        strip
    }
}

/// The popup menu for one catalog section: its items, submenus and separators.
fn menu_of(nodes: &[crate::engine::menus::Node]) -> crate::engine::panel_menu::Menu {
    use crate::engine::menus::Node;
    use crate::engine::panel_menu::{Menu, MenuCommand};
    let mut menu = Menu::new();
    for node in nodes {
        match node {
            Node::Item(item) if item.id.is_empty() => menu = menu.separator(),
            Node::Item(item) => {
                let command = MenuCommand::new(item.id, serde_json::json!({}));
                menu = match item.shortcut(figcraft_engine::keymap::Platform::current()) {
                    Some(shortcut) => menu.item_with_shortcut(item.label, &shortcut, command),
                    None => menu.item(item.label, command),
                };
            }
            Node::Submenu { title, items } => {
                menu = menu.submenu(title.clone(), menu_of(items));
            }
            Node::Separator => menu = menu.separator(),
        }
    }
    menu
}

impl crate::engine::panel_menu::MenuHost for AppShell {
    fn run_menu_command(
        &mut self,
        command: crate::engine::panel_menu::MenuCommand,
        cx: &mut Context<Self>,
    ) {
        // The menu closes as its command runs, as the reference's does.
        self.menu = None;
        self.menu_state.borrow_mut().close();
        self.run_engine_command(&command.id, command.params, cx);
    }
}

impl crate::engine::dialog_updates::UpdatesHost for AppShell {
    fn close_updates(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(crate::engine::dialogs::Dialog::Updates);
        cx.notify();
    }
}

impl crate::engine::dialog_preferences::PreferencesHost for AppShell {
    fn open_updates(&mut self, cx: &mut Context<Self>) {
        self.dialogs.open(crate::engine::dialogs::Dialog::Updates);
        cx.notify();
    }

    fn close_preferences(&mut self, cx: &mut Context<Self>) {
        self.dialogs
            .close(crate::engine::dialogs::Dialog::Preferences);
        cx.notify();
    }
}

impl ExportHost for AppShell {
    fn run_export(&mut self, request: ExportRequest, cx: &mut Context<Self>) {
        let _ = self
            .session
            .borrow_mut()
            .execute(request.command, &request.params);
        self.dialogs.close(Dialog::Export);
        cx.notify();
    }

    fn close_export(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::Export);
        cx.notify();
    }
}

impl MissingFontsHost for AppShell {
    fn close_missing_fonts(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::MissingFonts);
        cx.notify();
    }

    fn toast_missing_fonts(&mut self, message: &str, cx: &mut Context<Self>) {
        self.save_status = Some((SharedString::from(message.to_owned()), false));
        cx.notify();
    }
}

impl BatchRenameHost for AppShell {
    fn close_batch_rename(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::BatchRename);
        cx.notify();
    }

    fn run_batch_rename(&mut self, params: serde_json::Value, cx: &mut Context<Self>) {
        let _ = self
            .session
            .borrow_mut()
            .execute("object.batchRename", &params);
        cx.notify();
    }
}

impl CheckDesignsHost for AppShell {
    fn close_check_designs(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::CheckDesigns);
        cx.notify();
    }

    fn toast_check_designs(&mut self, message: &str, cx: &mut Context<Self>) {
        self.save_status = Some((SharedString::from(message.to_owned()), false));
        cx.notify();
    }

    fn reveal_layer(&mut self, layer: figcraft_doc::NodeId, cx: &mut Context<Self>) {
        let _ = self
            .session
            .borrow_mut()
            .execute("select.set", &serde_json::json!({ "ids": [layer] }));
        cx.notify();
    }
}

impl SampledColorHost for AppShell {
    fn close_sampled_color(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::SampledColor);
        cx.notify();
    }

    fn run_sampled_color(
        &mut self,
        command: &'static str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let made = self.session.borrow_mut().execute(command, &params).is_ok();
        if made {
            self.dialogs.close(Dialog::SampledColor);
        }
        cx.notify();
        made
    }
}

impl MenuInputHost for AppShell {
    fn close_menu_input(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::MenuInput);
        cx.notify();
    }

    fn run_menu_input(
        &mut self,
        command: &'static str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let _ = self.session.borrow_mut().execute(command, &params);
        self.dialogs.close(Dialog::MenuInput);
        cx.notify();
    }
}

impl ImportReportHost for AppShell {
    fn close_import_report(&mut self, cx: &mut Context<Self>) {
        *self.import_report.borrow_mut() = None;
        self.dialogs.close(Dialog::ImportReport);
        cx.notify();
    }
}

impl VersionCompareHost for AppShell {
    fn close_version_compare(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::VersionCompare);
        cx.notify();
    }
}

impl ColorProfileHost for AppShell {
    fn close_color_profile(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::ColorProfile);
        cx.notify();
    }
}

impl DialogsHost for AppShell {
    fn session(&self) -> &Rc<RefCell<figcraft_engine::Session>> {
        &self.session
    }
    fn find(&self) -> &FindHandle {
        &self.find_state
    }
    fn credits(&self) -> &CreditsHandle {
        &self.credits
    }
    fn export(&self) -> &ExportHandle {
        &self.export
    }
    fn missing_fonts(&self) -> &MissingFontsHandle {
        &self.missing_fonts
    }
    fn batch_rename(&self) -> &BatchRenameHandle {
        &self.batch_rename
    }
    fn check_designs(&self) -> &CheckDesignsHandle {
        &self.check_designs
    }
    fn sampled_color(&self) -> &SampledColorHandle {
        &self.sampled_color
    }
    fn menu_input(&self) -> &MenuInputHandle {
        &self.menu_input
    }
    fn branch_review(&self) -> &BranchHandle {
        &self.branch_review
    }
    fn import_report(&self) -> &ImportReportHandle {
        &self.import_report
    }
    fn version_compare(&self) -> &VersionCompareHandle {
        &self.version_compare
    }
    fn color_profile(&self) -> &ColorProfileHandle {
        &self.color_profile
    }
}

impl BranchHost for AppShell {
    /// Close the review.
    fn close_branch_review(&mut self, cx: &mut Context<Self>) {
        self.branch_review.borrow_mut().review = None;
        self.dialogs.close(Dialog::BranchReview);
        cx.notify();
    }

    /// Open the review of the branch the banner names.
    fn open_branch_review(&mut self, cx: &mut Context<Self>) {
        let session = self.engine_canvas.read(cx).session_handle();
        let opened = {
            let session = session.borrow();
            ReviewView::open(&session, None)
        };
        if let Some(view) = opened {
            *self.branch_review.borrow_mut() = view;
        }
        cx.notify();
    }

    /// Run a branch command with the chosen resolutions.
    fn run_branch(
        &mut self,
        command: &'static str,
        params: serde_json::Value,
        cx: &mut Context<Self>,
    ) -> bool {
        let session = self.engine_canvas.read(cx).session_handle();
        let ran = session.borrow_mut().execute(command, &params).is_ok();
        cx.notify();
        ran
    }
}

impl AppShell {
    /// The branch-tab banner, when the shown document is a branch tab.
    fn branch_banner_over(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let banner = {
            // The review dialog covers the banner's place while it is open.
            if self.branch_review.borrow().review.is_some() {
                return None;
            }
            let session = self.engine_canvas.read(cx).session_handle();
            let session = session.borrow();
            let ds = session.ds().ok()?;
            if ds.focus.is_some() || ds.preview.is_some() {
                return None;
            }
            let (main, id) = ds.branch_of.clone()?;
            Banner::for_branch(&session, main, &id)?
        };
        Some(branch_banner(&banner, cx))
    }
}

impl FindHost for AppShell {
    /// Close the dialog: the shell owns whether it is open.
    fn close_find(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::Find);
        self.find_toast = None;
        cx.notify();
    }

    /// Show a short message under the dialog.
    fn toast_find(&mut self, message: &str, cx: &mut Context<Self>) {
        self.find_toast = Some(SharedString::from(message.to_owned()));
        cx.notify();
    }
}

impl TabsHost for AppShell {
    /// Run a tab change through the engine.
    fn run_tab_command(&mut self, command: TabCommand, cx: &mut Context<Self>) {
        self.run_engine_command(command.id, command.params, cx);
    }
}

impl HomeHost for AppShell {
    /// Open the shell's own New Project prompt, the one surface there is.
    fn new_project(&mut self, cx: &mut Context<Self>) {
        if self.new_project.is_none() {
            self.new_project = Some(NewProjectPrompt::opening());
        }
        cx.notify();
    }

    /// Show a sidebar section, or a folder's page.
    fn show_section(&mut self, section: Section, cx: &mut Context<Self>) {
        self.home.show_section(section);
        cx.notify();
    }

    /// Store the search text and route it to both sections.
    fn search(&mut self, query: &str, cx: &mut Context<Self>) {
        self.home.set_query(query);
        cx.notify();
    }

    /// Open the Preferences window.
    fn preferences(&mut self, cx: &mut Context<Self>) {
        self.dialogs
            .open(crate::engine::dialogs::Dialog::Preferences);
        cx.notify();
    }
}

impl RecentsHost for AppShell {
    /// Open a recent file through the shell's project path.
    fn open_recent(&mut self, path: &str, cx: &mut Context<Self>) {
        self.open_path(path, cx);
    }

    /// Order the recent files by `sort` from now on.
    fn set_recents_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.home.recents.sort = sort;
        cx.notify();
    }
}

impl ProjectsHost for AppShell {
    /// Open a library file through the shell's project path.
    fn open_project(&mut self, path: &str, cx: &mut Context<Self>) {
        self.open_path(path, cx);
    }

    /// Show a library page: the section it belongs to, or the folder's page.
    fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        match page {
            Page::All => self.home.show_section(Section::Projects),
            Page::Folders => self.home.show_section(Section::Folders),
            Page::Favorites => self.home.show_section(Section::Favorites),
            Page::Folder(id) => self.home.show_folder(&id),
        }
        cx.notify();
    }

    /// Order the library by `sort` from now on.
    fn set_projects_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.home.projects_state.borrow_mut().sort = sort;
        cx.notify();
    }

    /// Show the library as cards or a table from now on.
    fn set_projects_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.home.projects_state.borrow_mut().view = view;
        cx.notify();
    }

    /// No favorites store exists behind the library yet, so there is nothing to
    /// record.
    fn favorite(&mut self, _favorite: Favorite, _change: Toggle, _cx: &mut Context<Self>) {}

    /// The shell owns no library to move files in yet.
    fn move_files(&mut self, _paths: &[String], _folder: Option<&str>, _cx: &mut Context<Self>) {}

    /// The shell owns no library to create folders in yet.
    fn create_folder(&mut self, _name: &str, _files: &[String], _cx: &mut Context<Self>) {}

    /// The shell owns no library to rename folders in yet.
    fn rename_folder(&mut self, _id: &str, _name: &str, _cx: &mut Context<Self>) {}

    /// The shell owns no library to delete folders from yet.
    fn delete_folder(&mut self, _id: &str, _cx: &mut Context<Self>) {}

    /// The shell owns no library to remove files from yet.
    fn remove_files(&mut self, _paths: &[String], _cx: &mut Context<Self>) {}

    /// No file picker exists in the shell yet.
    fn add_file(&mut self, _folder: Option<&str>, _cx: &mut Context<Self>) {}

    /// No file picker exists in the shell yet.
    fn locate_file(&mut self, _path: &str, _cx: &mut Context<Self>) {}
}

/// The toolbar's window onto the shell's engine.
///
/// A plain host object, not an entity: the toolbar owns it inside its own
/// entity, and every method works on the shared session directly. The shell
/// observes the toolbar so a change repaints the canvas.
struct ShellToolbarHost {
    session: Rc<RefCell<figcraft_engine::Session>>,
    mode: Mode,
    /// Whether the palette is open: the shell writes it every frame.
    palette_shown: Rc<Cell<bool>>,
    /// A press of the Actions button, for the shell to take.
    palette_toggle: Rc<Cell<bool>>,
}

impl ToolbarHost for ShellToolbarHost {
    fn context(&self) -> ToolbarContext {
        let session = self.session.borrow();
        let board = session
            .ds()
            .is_ok_and(|ds| figcraft_engine::board::is_board(&ds.doc));
        ToolbarContext {
            board,
            dev_mode: false,
            draw_mode: self.mode == Mode::Draw,
        }
    }

    fn active_tool(&self) -> figcraft_engine::ToolId {
        self.session.borrow().tool.tool
    }

    fn set_tool(&mut self, tool: figcraft_engine::ToolId) {
        let (id, params) = crate::engine::toolbar::tool_command(tool);
        if let Err(error) = self.session.borrow_mut().execute(id, &params) {
            eprintln!("spool_engine_command_failed id={id} error={error}");
        }
    }

    fn mode(&self) -> Mode {
        self.mode
    }

    fn actions_open(&self) -> bool {
        self.palette_shown.get()
    }

    fn toggle_actions(&mut self) {
        self.palette_toggle.set(true);
    }

    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    /// Place the board item the templates picker chose, through the engine.
    fn pick_board_item(&mut self, choice: crate::engine::widget_board_picker::BoardChoice) {
        let (id, params) = choice.command();
        if let Err(error) = self.session.borrow_mut().execute(id, &params) {
            eprintln!("spool_engine_command_failed id={id} error={error}");
        }
    }
}

impl CreditsHost for AppShell {
    /// Close the credits: the dialogs registry owns whether it is open.
    fn close_credits(&mut self, cx: &mut Context<Self>) {
        self.dialogs.close(Dialog::Credits);
        cx.notify();
    }
}

impl Render for AppShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::diagnostics::count("shell_render", 1);
        let render_start = crate::diagnostics::start();
        // The window's title follows the front document, with the unsaved mark.
        {
            let session = self.session.borrow();
            let title = match session.doc() {
                Ok(doc) => format!(
                    "{}{} – Spool",
                    doc.name,
                    if doc.dirty().is_empty() { "" } else { " •" }
                ),
                Err(_) => "Spool".to_owned(),
            };
            window.set_window_title(&title);
        }
        // While the control port is open the UI may be asked from another
        // thread, and GPUI has no way to wake an idle window from one: keep a
        // frame coming so a queued request is drained and answered. Only with
        // SPOOL_CONTROL_PORT set.
        if self.control_server.is_some() {
            window.request_animation_frame();
        }
        // The toolbar's Actions button shares the palette through two cells: it
        // reads whether it is open, and a press is taken here.
        self.palette_shown.set(self.palette_open);
        if self.palette_toggle.take() {
            self.palette_open = !self.palette_open;
            if self.palette_open {
                self.palette_query.clear();
            }
        }
        // The presentation's host cannot act itself (it gets no context), so
        // whatever it queued is carried out before this frame is built.
        self.drain_present_actions(cx);
        // A multi-selection rename from the layers panel opens the batch rename window.
        if let Some(ids) = self
            .engine_layers
            .update(cx, |panel, _| panel.take_batch_rename())
        {
            let model = self
                .session
                .borrow()
                .doc()
                .map(|doc| BatchRenameModel::open(doc, &ids))
                .ok();
            if let Some(model) = model {
                *self.batch_rename.borrow_mut() = BatchRenameState::new(model);
                self.dialogs.open(Dialog::BatchRename);
            }
        }
        // The Inspector's Check designs button opens the review.
        if self
            .inspector
            .update(cx, |inspector, _| inspector.take_check_designs())
        {
            *self.check_designs.borrow_mut() = Shown::open();
            self.dialogs.open(Dialog::CheckDesigns);
        }
        // The Inspector's colour profile row opens the profile window.
        if self
            .inspector
            .update(cx, |inspector, _| inspector.take_color_profile())
        {
            if let Ok(doc) = self.session.borrow().doc() {
                *self.color_profile.borrow_mut() = ColorProfileState::new(doc.color_profile);
                self.dialogs.open(Dialog::ColorProfile);
            }
        }
        self.open_pending(cx);
        self.serve_control(cx);
        self.play_control_input(window, cx);
        self.drain_control_replies();
        // Background completions arrive on the engine's time, not on an event:
        // every frame is where they get their chance to run.
        self.background_done(cx);
        self.autosave_tick();
        // Both panels are fitted to the window: they give way before the canvas
        // does. A window too narrow for both shows one at a time instead, with
        // the strip of buttons beside it.
        let avail = f32::from(window.viewport_size().width);
        self.narrow = avail < crate::engine::state::NARROW_WIDTH;
        if self.narrow {
            let (left, right) = crate::engine::state::narrow_widths(avail, self.mobile_panel);
            if let Some(left) = left {
                self.left_width = left;
            }
            if let Some(right) = right {
                self.inspector
                    .update(cx, |inspector, _| inspector.set_width(right));
            }
        } else {
            let (left, right) = crate::engine::state::fit_panels(
                avail,
                Some(self.left_width),
                Some(INSPECTOR_DEFAULT),
            );
            self.left_width = left;
            self.inspector
                .update(cx, |inspector, _| inspector.set_width(right));
        }
        // What the layout settled on is what the next run opens with.
        self.save_preferences(cx);
        // The open documents, in the strip under the top bar.
        let tabs_model = self.engine_canvas.read(cx).with_session(TabsModel::read);
        let tabs = crate::engine::tabs::tabs_strip(&tabs_model, &self.tabs, cx);
        // The home screen is the whole surface: the editor's chrome belongs to a
        // document, not to it.
        let home = self.shows_home();
        // The prompt owns the keyboard, and on the home screen nothing else
        // holds it: the root takes the focus while it is open.
        if home && self.new_project.is_some() && !self.root_focus.is_focused(window) {
            window.focus(&self.root_focus, cx);
        }
        let element = div()
            .id("spool-shell")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme::tokens_now().bg))
            .text_color(rgb(theme::tokens_now().text))
            .on_drop::<gpui::ExternalPaths>(cx.listener(
                |this, paths: &gpui::ExternalPaths, _window, cx| this.drop_paths(paths, cx),
            ))
            // The engine's keymap dispatches figcraft command ids as GPUI
            // actions. The shell's root is in the dispatch path for every action
            // in the window, so this is where a shortcut becomes an engine
            // command -- the same route a menu item, the command palette, the
            // CLI and a future agent take, so an edit made by a key and an edit
            // made by a click are the same edit.
            .on_action({
                let engine_canvas = self.engine_canvas.clone();
                let inspector = self.inspector.clone();
                let shell = cx.entity();
                move |action: &crate::engine::keymap::RunCommand, window, cx| {
                    let id = action.id.clone();
                    let params = action.params.clone();
                    // An open palette owns the keyboard: its letters are text,
                    // not shortcuts, so every action goes on to the key handler
                    // (which the palette branch reads).
                    if shell.read(cx).palette_open {
                        cx.propagate();
                        return;
                    }
                    // A TEXT SESSION IS ABOVE THE CANVAS.
                    //
                    // figcraft's own keymap says where each shortcut is live:
                    // the canvas context is "on the canvas (not while editing
                    // text)" and the text context is live only while editing
                    // text. The GPUI bindings Spool installs carry no context,
                    // so the shell enforces the engine's own rule here.
                    //
                    // Without it, typing a letter that is also a shortcut
                    // switches tools instead of typing: `L` is the line tool
                    // and `O` is the ellipse, `H` flips horizontally, and
                    // `Enter` descends the selection instead of ending a line.
                    //
                    // The key keeps travelling when the shortcut is skipped,
                    // because the character the user typed arrives as the
                    // platform's text input, and the key event is what tells
                    // the platform to send it.
                    if engine_canvas.read(cx).is_editing_text()
                        && !crate::engine::keymap::live_while_editing_text(&id)
                    {
                        cx.propagate();
                        return;
                    }
                    // A TEXT FIELD IS ABOVE THE CANVAS TOO.
                    //
                    // The engine's own text session is not the only place a
                    // character can be typed: every field in the Inspector is
                    // a text field, and the letters the engine's keymap binds
                    // as tool shortcuts -- `v`, `a`, `c`, `f`, `o`, `p`, `r`,
                    // `t` -- are letters in a colour code and in a name.
                    //
                    // GPUI dispatches a key binding BEFORE any `on_key_down`
                    // runs, and an action that is answered stops the key
                    // there: so a shortcut that ran while a field was open
                    // would switch the tool and the character would never
                    // reach the field. Skipping the shortcut lets the key
                    // travel on to the field that wants it.
                    if inspector.read(cx).has_text_field(window, cx)
                        && !crate::engine::keymap::live_while_editing_text(&id)
                    {
                        cx.propagate();
                        return;
                    }
                    // The Variables window's draft is a text field too, and its
                    // body is outside the Inspector's own.
                    if shell.read(cx).variables_draft_open(cx)
                        && !crate::engine::keymap::live_while_editing_text(&id)
                    {
                        cx.propagate();
                        return;
                    }
                    // The New Project prompt is a text field too: its letters
                    // are not shortcuts while it is open.
                    if shell.read(cx).new_project.is_some()
                        && !crate::engine::keymap::live_while_editing_text(&id)
                    {
                        cx.propagate();
                        return;
                    }
                    // DEV MODE IS A MODE, AND THE ENGINE ONLY QUEUES A REQUEST
                    // FOR IT.
                    //
                    // `view.devMode` is figcraft's Shift+D, and the engine's
                    // command just asks for the panel to change -- it does not
                    // change it. So the shell is what answers, the way it
                    // answers the escape ladder: by switching the Inspector's
                    // tab, which is what the request meant.
                    // THE SHORTCUT SHEET IS A PANEL, AND THE ENGINE ONLY ASKS.
                    //
                    // `help.shortcuts` is a `ui(s, "panel.shortcuts")`
                    // command: the engine queues a request for the surface
                    // and the UI is what answers it, the same way Dev Mode's
                    // request is answered by switching the Inspector's tab.
                    // THE PALETTE'S SHORTCUT IS AN ACTION: GPUI dispatches
                    // bindings before `on_key_down`, so the keymap's app.actions
                    // lands here, not in `handle_key`. Answering it opens the
                    // ported palette instead of running the engine's command,
                    // which only queues an unanswered UI request.
                    // CROP MODE IS THE CANVAS'S, AND THE ENGINE ONLY STARTS IT.
                    // `image.crop` switches the fill to Crop and answers which
                    // layer and fill it was; the canvas then shows the bar.
                    if id == "image.crop" {
                        shell.update(cx, |shell, cx| {
                            let canvas = shell.engine_canvas.clone();
                            let answer = canvas.update(cx, |canvas, cx| {
                                canvas.run_engine_command("image.crop", params, cx)
                            });
                            if let Some(answer) = answer {
                                let layer = answer["id"].as_u64().map(figcraft_doc::NodeId);
                                let index = answer["index"].as_u64().unwrap_or(0) as usize;
                                if let Some(layer) = layer {
                                    canvas.update(cx, |canvas, cx| {
                                        canvas.begin_crop(layer, index, cx);
                                    });
                                }
                            }
                        });
                        return;
                    }
                    if id == "app.actions" {
                        shell.update(cx, |shell, cx| {
                            shell.palette_open = !shell.palette_open;
                            if shell.palette_open {
                                shell.palette_query.clear();
                            }
                            cx.notify();
                        });
                        return;
                    }
                    if id == "app.preferences" {
                        shell.update(cx, |shell, cx| shell.preferences(cx));
                        return;
                    }
                    if id == "help.shortcuts" {
                        shell.update(cx, |shell, cx| {
                            shell.shortcuts.borrow_mut().show();
                            cx.notify();
                        });
                        return;
                    }
                    // CLOSING A FILE IS THE ENGINE'S, and the window goes only
                    // with the last one: the engine closes the tab, remembers it
                    // for `file.reopenClosed`, and keeps the session. Cmd+W binds
                    // both this and CloseWindow; while a file is left, the file's
                    // meaning wins.
                    if id == "file.close" {
                        let last = shell.update(cx, |shell, cx| {
                            shell.run_engine_command("file.close", params, cx);
                            shell.session.borrow().docs.is_empty()
                        });
                        if last {
                            window.remove_window();
                        }
                        return;
                    }
                    if id == "view.devMode" {
                        inspector.update(cx, |inspector, cx| {
                            inspector.toggle_dev_mode(cx);
                        });
                        return;
                    }
                    // RENAME IS THE INSPECTOR'S, AND THE ENGINE ONLY ASKS.
                    //
                    // `object.rename` without a name is the engine asking the
                    // UI to rename a layer, which is what the Inspector's
                    // rename session is for. So the shell answers the request
                    // the way it answers Dev Mode's: by opening the rename,
                    // and the name the user types reaches the document through
                    // the engine's own `object.rename` when they commit it.
                    if id == "object.rename" && params.get("name").is_none() {
                        inspector.update(cx, |inspector, cx| {
                            inspector.open_rename_for_the_selection(cx);
                        });
                        return;
                    }
                    // FIND IS THE DIALOG'S, AND THE ENGINE ONLY ASKS.
                    //
                    // `edit.findReplace` with no query is Cmd+F: the engine
                    // queues the request and the Find dialog answers it. With a
                    // query it is a real edit, and goes to the engine below.
                    if id == "edit.findReplace" && params.get("find").is_none() {
                        shell.update(cx, |shell, cx| {
                            shell.dialogs.open(Dialog::Find);
                            shell.find_toast = None;
                            cx.notify();
                        });
                        return;
                    }
                    // A BRANCH REVIEW IS THE SHELL'S DIALOG: the command asks
                    // for the review of the branch it names (or the shown one).
                    if id == "branch.review" {
                        shell.update(cx, |shell, cx| {
                            let opened = {
                                let session = shell.session.borrow();
                                ReviewView::open(
                                    &session,
                                    params.get("id").and_then(serde_json::Value::as_str),
                                )
                            };
                            if let Some(view) = opened {
                                *shell.branch_review.borrow_mut() = view;
                                shell.dialogs.open(Dialog::BranchReview);
                            }
                            cx.notify();
                        });
                        return;
                    }
                    // COMPARING VERSIONS IS THE SHELL'S DIALOG TOO: its window
                    // reads the two sides from the command's parameters.
                    if id == "version.compare" {
                        shell.update(cx, |shell, cx| {
                            *shell.version_compare.borrow_mut() = CompareView::requested(&params);
                            shell.dialogs.open(Dialog::VersionCompare);
                            cx.notify();
                        });
                        return;
                    }
                    // MENUS CANNOT PASS A VALUE THEMSELVES: the shell gathers it
                    // in the menu input window, which then runs the command.
                    let menu_value = match id.as_str() {
                        "text.link" => Some(MenuInput::Link(String::new())),
                        "vector.offset" => Some(MenuInput::Offset(0.0)),
                        "vector.simplify" => Some(MenuInput::Simplify(
                            crate::engine::dialog_menu_input::SIMPLIFY_DEFAULT,
                        )),
                        "object.moveToPage" => Some(MenuInput::MoveToPage),
                        "motion.fromStates" => Some(MenuInput::MotionFromStates),
                        _ => None,
                    };
                    if let Some(input) = menu_value {
                        shell.update(cx, |shell, cx| {
                            *shell.menu_input.borrow_mut() = MenuInputState::new(input);
                            shell.dialogs.open(Dialog::MenuInput);
                            cx.notify();
                        });
                        return;
                    }
                    // THE EYEDROPPER ASKS FOR THE CREATE-FROM-COLOR WINDOW: it
                    // carries the picked colour, and the window reads the
                    // document it was picked in for its name and collection.
                    // THE MENU ASKS FOR THE COLOUR PROFILE WINDOW: it starts on
                    // the file's current profile, as the reference sets it.
                    if id == "dialog.colorProfile" {
                        shell.update(cx, |shell, cx| {
                            let current = shell.session.borrow().doc().map(|d| d.color_profile);
                            if let Ok(current) = current {
                                *shell.color_profile.borrow_mut() = ColorProfileState::new(current);
                                shell.dialogs.open(Dialog::ColorProfile);
                            }
                            cx.notify();
                        });
                        return;
                    }
                    if id == "dialog.createFromColor" {
                        shell.update(cx, |shell, cx| {
                            let model = {
                                let session = shell.session.borrow();
                                match session.ds() {
                                    Ok(ds) => SampledColor::request(&params, ds.uid, &ds.doc),
                                    Err(_) => None,
                                }
                            };
                            if let Some(model) = model {
                                *shell.sampled_color.borrow_mut() = SampledColorState::new(model);
                                shell.dialogs.open(Dialog::SampledColor);
                            }
                            cx.notify();
                        });
                        return;
                    }
                    shell.update(cx, |shell, cx| {
                        shell.run_engine_command(&id, params, cx);
                    });
                }
            })
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                this.handle_key(
                    event.keystroke.key.as_str(),
                    // What the platform actually typed, when it is a character:
                    // `key` is the unshifted name (`;` for `:`) and shifted
                    // symbols and capitals live here.
                    event.keystroke.key_char.as_deref(),
                    event.keystroke.modifiers,
                    window,
                    cx,
                );
            }))
            .children((!home).then(|| self.top_bar(cx)))
            .children((!home).then(|| self.menu_bar(cx)))
            .children((!home).then_some(tabs))
            // With no project open the home screen IS the surface; once a
            // project is, the editor is exactly what it was, so nothing in it
            // moves.
            .child(if home {
                crate::engine::home::home(&self.home, cx).into_any_element()
            } else {
                self.render_body(cx).into_any_element()
            })
            // The New Project prompt hangs under the top bar's button - but the
            // home screen has no top bar, and its New design file card opens the
            // same prompt, so it is drawn here when home is the surface.
            .child(if home && self.new_project.is_some() {
                div()
                    .absolute()
                    .top(px(40.0))
                    .left(px(16.0))
                    // The keys go to the root's handler from here: nothing else
                    // on this screen holds the keyboard.
                    .track_focus(&self.root_focus)
                    .child(self.new_project_prompt())
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            // The menu bar's popup, over whatever it opened on.
            .child(match self.menu.clone() {
                Some(menu) => {
                    let viewport = window.viewport_size();
                    crate::engine::panel_menu::menu_popup(
                        "shell-menu",
                        &menu,
                        Rc::clone(&self.menu_state),
                        crate::engine::panel_menu::Size {
                            width: f32::from(viewport.width),
                            height: f32::from(viewport.height),
                        },
                        cx,
                    )
                    .unwrap_or_else(|| div().into_any_element())
                }
                None => div().into_any_element(),
            })
            // The floating tool pill, over the canvas's foot.
            .child(if home {
                div().into_any_element()
            } else {
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .bottom(px(16.0))
                    .flex()
                    .justify_center()
                    .child(self.toolbar.clone())
                    .into_any_element()
            })
            .child(if self.shortcuts.borrow().is_open() {
                div()
                    .absolute()
                    .left(px(0.0))
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .flex()
                    .justify_center()
                    .items_end()
                    .pb(px(16.0))
                    .child(crate::engine::panel_shortcuts::shortcuts_panel(
                        &self.shortcuts,
                        cx,
                    ))
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            // Every open dialog, from the one base that owns them.
            .child({
                // The registry moves out for the call so the host can be borrowed
                // mutably, and goes back before the element is returned.
                let registry = std::mem::take(&mut self.dialogs);
                let shown = crate::engine::dialogs::show(&registry, self, window, cx);
                self.dialogs = registry;
                div()
                    .absolute()
                    .top(px(72.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(shown)
                    .child(match &self.find_toast {
                        Some(message) => div()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded_md()
                            .bg(rgb(theme::tokens_now().field))
                            .text_xs()
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child(message.clone())
                            .into_any_element(),
                        None => div().into_any_element(),
                    })
            })
            // The branch-tab banner, over the canvas while a branch tab shows.
            .children(self.branch_banner_over(cx))
            // The card the files wait behind, before they open.
            .child(if self.pending_opens.is_empty() {
                div().into_any_element()
            } else {
                let doc_name = self
                    .session
                    .borrow()
                    .doc()
                    .map(|doc| doc.name.clone())
                    .unwrap_or_default();
                div()
                    .absolute()
                    .top(px(72.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .id("pending-open-card")
                            .debug_selector(|| "pending-open-card".to_owned())
                            .w(px(480.0))
                            .p(px(16.0))
                            .rounded_lg()
                            .bg(rgb(theme::tokens_now().panel))
                            .border_1()
                            .border_color(rgb(theme::tokens_now().border))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rgb(theme::tokens_now().text))
                                    .child(self.pending_opens.title(&doc_name)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(theme::tokens_now().text_secondary))
                                    .child("Opening the file…"),
                            ),
                    )
                    .into_any_element()
            })
            // The branch review, over everything while it is open.
            .child(if self.branch_review.borrow().review.is_some() {
                div()
                    .absolute()
                    .top(px(72.0))
                    .left(px(0.0))
                    .right(px(0.0))
                    .flex()
                    .justify_center()
                    .child(branch_review_dialog(&self.branch_review, cx))
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            // The command palette, over everything while it is open.
            .child(if self.palette_open {
                self.palette_overlay(cx).into_any_element()
            } else {
                div().into_any_element()
            })
            // The presentation, over everything while it is open.
            .child(if let Some(present) = &self.present {
                // The presenter's clock moves with the window's frames: its
                // overlays, videos and transition progress read it.
                present.borrow_mut().tick(now_seconds());
                div()
                    .id("present-overlay")
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .size_full()
                    // A click is where the shell has `cx` again: the host
                    // could only queue what a bar asked for (close, or a
                    // link), so the queue is drained here.
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drain_present_actions(cx);
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.drain_present_actions(cx);
                            cx.notify();
                        }),
                    )
                    .child(present_element(
                        Rc::clone(present),
                        self.present_focus.clone(),
                    ))
                    .into_any_element()
            } else {
                div().into_any_element()
            });
        // One kind for the frame's count and its time, as `ui.inspect` reads them.
        crate::diagnostics::record("shell_render", render_start);
        element
    }
}

pub(crate) fn agent_suggestion(icon: &'static str, label: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap_2()
        .px(px(10.0))
        .py(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(
            div()
                .text_color(rgb(theme::tokens_now().accent))
                .child(icon),
        )
        .child(label)
}

fn share_popover() -> impl IntoElement {
    div()
        .absolute()
        .top(px(40.0))
        .right(px(0.0))
        .flex()
        .flex_col()
        .gap_2()
        .w(px(240.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .shadow_lg()
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child("Share this project"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Invites and shared links will be available here."),
        )
        .child(
            div()
                .mt(px(4.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().selected_row))
                .text_xs()
                .text_color(rgb(theme::tokens_now().accent))
                .child("Sharing not connected"),
        )
}

fn export_popover() -> impl IntoElement {
    div()
        .absolute()
        .top(px(40.0))
        .right(px(0.0))
        .flex()
        .flex_col()
        .gap_1()
        .w(px(205.0))
        .p(px(7.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .shadow_lg()
        .child(popover_row("Export selection…", "⇧ E"))
        .child(popover_row("Export page…", ""))
        .child(div().h(px(1.0)).my(px(4.0)).bg(rgb(theme::BORDER_SOFT)))
        .child(popover_row("Copy as SVG", ""))
        .child(popover_row("Copy properties", ""))
}

fn popover_row(label: &'static str, shortcut: &'static str) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(9.0))
        .py(px(8.0))
        .rounded_md()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(label)
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(shortcut),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, TestAppContext, VisualTestContext};

    fn path(value: &str) -> PathBuf {
        PathBuf::from(value)
    }

    /// A launch that named nothing is the ordinary empty state. It is not an
    /// error, and it must not be reported as one.
    #[test]
    fn naming_no_project_is_not_an_error() {
        assert_eq!(project_request(None, None), None);
    }

    /// A `.spool` path on the command line is the product's own way in.
    #[test]
    fn a_command_line_path_is_a_project_request() {
        assert_eq!(
            project_request(Some(path("/tmp/MyProject.spool")), None),
            Some(ProjectRequest::Project(path("/tmp/MyProject.spool"))),
        );
    }

    /// `SPOOL_PROJECT` still works for development, and is labelled as such
    /// rather than being indistinguishable from the product path.
    #[test]
    fn the_development_override_is_a_distinct_request() {
        assert_eq!(
            project_request(None, Some(path("fixtures/landing"))),
            Some(ProjectRequest::DevelopmentOverride(path(
                "fixtures/landing"
            ))),
        );
    }

    /// The command line wins. A person who typed a path meant that path, and an
    /// inherited `SPOOL_PROJECT` must not silently redirect it.
    #[test]
    fn the_command_line_wins_over_the_development_override() {
        assert_eq!(
            project_request(
                Some(path("/tmp/MyProject.spool")),
                Some(path("fixtures/landing")),
            ),
            Some(ProjectRequest::Project(path("/tmp/MyProject.spool"))),
        );
    }

    /// The three states are genuinely distinct types, so no caller can handle an
    /// unusable project and a missing one the same way by accident.
    #[test]
    fn the_two_requests_are_not_interchangeable() {
        assert_ne!(
            ProjectRequest::Project(path("a.spool")),
            ProjectRequest::DevelopmentOverride(path("a.spool")),
        );
    }

    /// The focus gate defers to the engine only for the chords the engine binds.
    ///
    /// Both directions are the bug: a `true` for a chord the engine does not
    /// bind makes the command dead whenever the canvas has focus, which is the
    /// normal case, and a `false` for one it does bind runs the chord twice.
    #[test]
    fn the_focus_gate_defers_only_for_chords_the_engine_binds() {
        use crate::commands::{Command, Direction};
        use crate::tools::Traversal;

        let cases = [
            (Command::Undo, true),
            (Command::SelectAll, true),
            (Command::Delete, true),
            (Command::Duplicate, true),
            (Command::Save, false),
            (Command::Redo, false),
            (Command::Traverse(Traversal::Ascend), false),
            (Command::Traverse(Traversal::Descend), false),
            (
                Command::Nudge {
                    direction: Direction::Left,
                    coarse: false,
                },
                false,
            ),
        ];
        for (command, covered) in cases {
            assert_eq!(engine_covers(command), covered, "{command:?}");
        }
    }

    /// A character key types the character the platform produced, not the key's
    /// unshifted name: `:` from `;` and `A` from `a`. Typing key names instead
    /// is what made capitals and shifted symbols impossible to enter.
    #[test]
    fn a_shifted_key_types_what_was_typed() {
        let mut prompt = NewProjectPrompt::opening();
        for (key, typed) in [(";", ":"), ("a", "A")] {
            assert_eq!(prompt.apply_key(key, Some(typed)), PromptEffect::Continue);
        }
        assert_eq!(prompt.buffer, ":A");
    }

    /// The backslash is a character like any other, so a Windows drive path is
    /// typeable rather than being swallowed as a named key.
    #[test]
    fn a_windows_path_can_be_typed() {
        let mut prompt = NewProjectPrompt::opening();
        for (key, typed) in [("c", "C"), (";", ":"), ("\\", "\\"), ("d", "d")] {
            assert_eq!(prompt.apply_key(key, Some(typed)), PromptEffect::Continue);
        }
        assert_eq!(prompt.buffer, "C:\\d");
    }

    /// Enter commits even when the platform reports a newline for it: the key's
    /// name decides, so the newline is never pasted into the path.
    #[test]
    fn enter_commits_rather_than_inserting_a_newline() {
        let mut prompt = NewProjectPrompt::opening();
        for (key, typed) in [("/", "/"), ("m", "m")] {
            prompt.apply_key(key, Some(typed));
        }
        assert_eq!(
            prompt.apply_key("enter", Some("\n")),
            PromptEffect::Commit(path("/m")),
        );
    }

    /// Backspace deletes even when the platform reports a control character
    /// for the key: the name decides, and the control character is not typed.
    #[test]
    fn backspace_deletes_with_a_control_character() {
        let mut prompt = NewProjectPrompt::opening();
        prompt.apply_key("a", Some("a"));
        prompt.apply_key("b", Some("b"));
        assert_eq!(
            prompt.apply_key("backspace", Some("\u{7f}")),
            PromptEffect::Continue,
        );
        assert_eq!(prompt.buffer, "a");
    }

    /// Tab is a named key that reports a control character on some platforms.
    /// It does nothing to a path, and must not insert that character.
    #[test]
    fn tab_inserts_nothing() {
        let mut prompt = NewProjectPrompt::opening();
        prompt.apply_key("a", Some("a"));
        assert_eq!(prompt.apply_key("tab", Some("\t")), PromptEffect::Continue);
        assert_eq!(prompt.buffer, "a");
    }

    /// A finished command's result goes to exactly one completion, and only to
    /// its own command: a second result for the same id has nothing left to
    /// run, and the other command keeps waiting.
    #[test]
    fn a_completion_is_taken_once_and_only_for_its_command() {
        let mut waiting: Vec<(String, BackgroundDone)> = vec![
            ("a".to_owned(), Box::new(|_, _, _| {})),
            ("b".to_owned(), Box::new(|_, _, _| {})),
        ];
        assert!(take_waiting(&mut waiting, "a").is_some());
        assert!(
            take_waiting(&mut waiting, "a").is_none(),
            "the answer was already handed over"
        );
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].0, "b", "the other command keeps its completion");
    }

    #[test]
    fn a_saved_project_is_resumed_only_while_it_is_there() {
        let folder = std::env::temp_dir().join(format!("spool-resume-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        let here = folder.to_string_lossy().to_string();
        let preferences = Preferences {
            project: Some(here.clone()),
            ..Preferences::default()
        };
        assert_eq!(
            resume_project(None, &preferences),
            Some(PathBuf::from(&here)),
            "the last project reopens"
        );
        let asked = PathBuf::from("/asked");
        assert_eq!(
            resume_project(Some(asked.clone()), &preferences),
            Some(asked),
            "what was asked for wins"
        );
        let gone = Preferences {
            project: Some(folder.join("gone").to_string_lossy().to_string()),
            ..Preferences::default()
        };
        assert_eq!(
            resume_project(None, &gone),
            None,
            "a vanished project is the defaults, not an error"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The preferences round-trip through their file, and anything unreadable
    /// is the defaults: a broken preference is never an error the editor has to
    /// stop for.
    #[test]
    fn preferences_round_trip_and_garbage_reads_as_defaults() {
        let folder = std::env::temp_dir().join(format!("spool-preferences-{}", std::process::id()));
        let path = folder.join("preferences.json");
        let _ = std::fs::remove_dir_all(&folder);

        // Nothing kept yet: the defaults, not an error.
        assert_eq!(read_preferences(&path), Preferences::default());

        let kept = Preferences {
            left_width: 321.0,
            inspector_width: 432.0,
            mobile_panel: Some(crate::engine::state::MobilePanel::Right),
            project: Some("/a/project".to_owned()),
        };
        write_preferences(&path, &kept).expect("the preferences are written");
        assert_eq!(read_preferences(&path), kept, "what was written comes back");

        std::fs::write(&path, "not json at all").expect("garbage is written");
        assert_eq!(read_preferences(&path), Preferences::default());

        // A field of the wrong shape falls back on its own, keeping the rest.
        std::fs::write(&path, r#"{"left_width": "wide", "inspector_width": 300.0}"#)
            .expect("a partial file is written");
        let partial = read_preferences(&path);
        assert_eq!(partial.left_width, Preferences::default().left_width);
        assert_eq!(partial.inspector_width, 300.0);

        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Render the shell into the window at the size the real app opens at.
    fn draw(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1480.0), px(960.0)),
            |_, _| shell.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The language menu opens from the top bar and choosing a language
    /// switches the UI language.
    ///
    /// The language is global, so it is put back before the assertion: another
    /// test running in parallel must not inherit a French UI.
    #[gpui::test]
    fn choosing_a_language_in_the_menu_switches_the_ui_language(cx: &mut TestAppContext) {
        let (shell, window) = cx.add_window_view(|_, cx| AppShell::new_with_project(None, cx));
        draw(&shell, window);
        let button = window
            .debug_bounds("language-control")
            .expect("the language control is in the top bar");
        window.simulate_click(button.center(), Modifiers::none());
        window.run_until_parked();
        draw(&shell, window);
        assert!(
            window.debug_bounds("language-menu").is_some(),
            "the control opens the language menu"
        );
        let french = window
            .debug_bounds("language-option-fr")
            .expect("French is listed");
        window.simulate_click(french.center(), Modifiers::none());
        window.run_until_parked();
        let code = i18n::current_code();
        i18n::set("en", None);
        assert_eq!(code, "fr");
    }

    /// ⌘K opens the command palette, typing narrows its rows, and Escape closes
    /// it. The rows are read through their debug selectors, so the assertion is
    /// about what was drawn rather than about the fields behind it.
    #[gpui::test]
    fn the_command_palette_opens_filters_and_closes(cx: &mut TestAppContext) {
        let (shell, window) = cx.add_window_view(|_, cx| AppShell::new_with_project(None, cx));
        draw(&shell, window);
        assert!(
            window.debug_bounds("palette-query").is_none(),
            "the palette starts closed"
        );

        // The canvas takes the keyboard, as after any click on it.
        let canvas = window
            .debug_bounds("engine-canvas")
            .expect("the canvas is laid out");
        window.simulate_click(canvas.center(), Modifiers::none());
        window.run_until_parked();

        window.simulate_keystrokes("cmd-k");
        window.run_until_parked();
        draw(&shell, window);
        assert!(
            window.debug_bounds("palette-query").is_some(),
            "⌘K opens the palette"
        );
        assert!(
            window.debug_bounds("palette-row-0").is_some(),
            "an empty query lists commands"
        );

        // A query nothing matches empties the list: filtering is what the rows
        // show, not just what the field holds.
        window.simulate_keystrokes("z z z z");
        window.run_until_parked();
        draw(&shell, window);
        let query = window.update(|_, cx| shell.read(cx).palette_query.clone());
        assert!(
            query.starts_with("zzzz"),
            "the typed characters reached the query: {query:?}"
        );
        assert!(
            window.debug_bounds("palette-row-0").is_none(),
            "no command matches `zzzz`"
        );

        window.simulate_keystrokes("escape");
        window.run_until_parked();
        draw(&shell, window);
        assert!(
            window.debug_bounds("palette-query").is_none(),
            "Escape closes the palette"
        );
    }
}
