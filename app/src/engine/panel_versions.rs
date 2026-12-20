//! The Versions panel: the document's saved versions, its branches and the
//! version preview.
//!
//! Ported from figcraft's `ui-egui/src/panels/versions.rs`. That file is the
//! specification: the same rows in the same order, the same labels, the same
//! relative dates, the same autosave folding, the same empty states and the
//! same enable/disable behaviour.
//!
//! # What this module owns
//!
//! 1. [`VersionsModel`] -- what the panel shows: the version history newest
//!    first, the file's branches, and the version being previewed. It is read
//!    from the engine's [`DocState`](figcraft_engine::DocState); nothing is
//!    invented here.
//! 2. [`VersionsPanelState`] -- the panel's own state: the save/rename form,
//!    the delete confirmation, the unfolded autosave runs and the open row
//!    menu.
//! 3. [`versions_section`] -- the drawing.
//!
//! # The engine owns the document
//!
//! Every change is an engine command built with the engine's own parameter
//! names: `file.saveVersion`, `version.rename`, `version.delete`,
//! `version.restore`, `version.preview`, `version.exitPreview`,
//! `version.compare`, `version.duplicate`, `branch.create`, `branch.open`,
//! `branch.review` and `branch.archive`. [`VersionAction::apply`] changes the
//! panel's state and returns the command the host must run, so a change made
//! from this panel and a change made from the CLI are the same change.
//!
//! # Versions are document metadata
//!
//! The model is the engine's: [`figcraft_engine::DocState::versions`] (oldest
//! first), [`figcraft_engine::DocState::branches`] and
//! [`figcraft_engine::DocState::preview`]. The panel copies the fields it
//! draws -- id, name, description, time, autosave flag -- and never keeps a
//! second version store of its own.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use figcraft_engine::branches::BranchState;
use figcraft_engine::cmd::comment::now_secs;
use figcraft_engine::Session;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, FontWeight, SharedString};
use serde_json::{json, Value};

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// Dates
// ═══════════════════════════════════════════════════════════════════════════

/// Seconds since `then` (Unix seconds); `None` for unknown or future times.
///
/// figcraft's `comments::age`, unchanged: a version saved with no time, or on
/// a clock ahead of this one, reads as no date rather than as a negative one.
pub fn age(now: u64, then: u64) -> Option<u64> {
    (then != 0 && now >= then).then(|| now - then)
}

/// "Just now", "5 minutes ago", "Yesterday", "3 weeks ago"…
///
/// figcraft's `comments::ago_long`, word for word, with `now` passed in so a
/// test can pin the clock.
pub fn ago_long(now: u64, then: u64) -> String {
    let Some(d) = age(now, then) else {
        return String::new();
    };
    let n = |div: u64| usize::try_from(d / div).unwrap_or(usize::MAX);
    match d {
        0..60 => "Just now".to_owned(),
        60..3600 => plural(n(60), "minute"),
        3600..86_400 => plural(n(3600), "hour"),
        86_400..172_800 => "Yesterday".to_owned(),
        172_800..604_800 => plural(n(86_400), "day"),
        604_800..2_592_000 => plural(n(604_800), "week"),
        2_592_000..31_536_000 => plural(n(2_592_000), "month"),
        _ => plural(n(31_536_000), "year"),
    }
}

/// "1 minute ago", "5 minutes ago": the reference's English plural.
fn plural(n: usize, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// The folded autosave line's label.
pub fn autosave_label(n: usize) -> String {
    if n == 1 {
        "1 autosave version".to_owned()
    } else {
        format!("{n} autosave versions")
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One saved version, as the panel lists it.
///
/// A copy of the engine's `figcraft_format::Version` fields the panel draws:
/// the snapshot itself stays in the engine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionRow {
    /// Unique within the file.
    pub id: String,
    pub name: String,
    pub description: String,
    /// When it was saved (Unix seconds).
    pub time: u64,
    /// Saved automatically (a checkpoint) rather than by the user.
    pub auto: bool,
}

/// One branch, as the panel lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BranchRow {
    /// Unique among the file's branches.
    pub id: String,
    pub name: String,
    /// When it was made (Unix seconds).
    pub time: u64,
    /// Where the branch is in its life.
    pub state: BranchState,
}

impl BranchRow {
    /// Whether the branch is still open for work.
    pub fn is_active(&self) -> bool {
        self.state == BranchState::Active
    }

    /// figcraft's word for the branch's state.
    pub fn state_label(&self) -> &'static str {
        match self.state {
            BranchState::Active => "Active",
            BranchState::Merged => "Merged",
            BranchState::Archived => "Archived",
        }
    }
}

/// What the panel shows: the version history, the branches, and the version
/// being previewed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionsModel {
    /// The history, oldest first: the engine's own order.
    pub rows: Vec<VersionRow>,
    /// The branches of the file shown, in the engine's order.
    pub branches: Vec<BranchRow>,
    /// The id of the version shown on the canvas in place of the document.
    pub previewing: Option<String>,
}

impl VersionsModel {
    /// Read the model from the engine's session.
    ///
    /// A session with no document is the empty model rather than an error: the
    /// panel shows its empty state.
    pub fn read(session: &Session) -> Self {
        let Ok(ds) = session.ds() else {
            return Self::default();
        };
        let rows = ds
            .versions
            .iter()
            .map(|v| VersionRow {
                id: v.id.clone(),
                name: v.name.clone(),
                description: v.description.clone(),
                time: v.time,
                auto: v.auto,
            })
            .collect();
        // The branches belong to the file, not to a branch tab: figcraft reads
        // them from the main file's tab.
        let branches = session
            .docs
            .get(figcraft_engine::branches::file_tab(session))
            .map(|main| {
                main.branches
                    .iter()
                    .map(|b| BranchRow {
                        id: b.id.clone(),
                        name: b.name.clone(),
                        time: b.time,
                        state: b.state,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let previewing = ds.preview.as_ref().map(|p| p.id.clone());
        Self {
            rows,
            branches,
            previewing,
        }
    }

    /// The history newest first: the order the panel lists it in.
    pub fn listed(&self) -> impl DoubleEndedIterator<Item = &VersionRow> {
        self.rows.iter().rev()
    }

    /// The version with `id`, if the history holds it.
    pub fn row(&self, id: &str) -> Option<&VersionRow> {
        self.rows.iter().find(|r| r.id == id)
    }

    /// The version being previewed, if any.
    pub fn previewing_row(&self) -> Option<&VersionRow> {
        self.previewing.as_deref().and_then(|id| self.row(id))
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// An engine command the panel asks its host to run.
#[derive(Clone, Debug, PartialEq)]
pub struct VersionCommand {
    /// The engine's command id.
    pub id: String,
    /// The engine's parameters, in the engine's own spelling.
    pub params: Value,
}

impl VersionCommand {
    pub fn new(id: impl Into<String>, params: Value) -> Self {
        Self {
            id: id.into(),
            params,
        }
    }
}

/// What the panel can ask for.
///
/// One variant per click in figcraft's reference, including the clicks that
/// only change the panel's own state: [`VersionsPanelState::apply`] is what
/// decides which of them also asks the engine for something.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionAction {
    /// Close the panel: reset its state and end a preview.
    Close,
    /// Show a version on the canvas.
    Preview(String),
    /// Go back to the document.
    ExitPreview,
    /// Fold or unfold a run of autosaves.
    ToggleGroup(String),
    /// Open or close the save form.
    New,
    /// Open or close the new branch form.
    NewBranch,
    /// Save the form.
    Submit,
    /// Give the form up.
    CancelForm,
    /// Put the cursor in one form field.
    Focus(FormField),
    /// Put a version back in the document.
    Restore(String),
    /// Compare a version with a later one, or with the current file.
    Compare(String, Option<String>),
    /// Open the form over an existing version.
    Edit(String),
    /// Open a version as a new document.
    Duplicate(String),
    /// Ask before deleting a version.
    AskDelete(String),
    /// Delete the version.
    Delete(String),
    /// Keep the version.
    CancelDelete,
    /// Open a branch.
    OpenBranch(String),
    /// Review a branch.
    ReviewBranch(String),
    /// Archive a branch.
    ArchiveBranch(String),
    /// Open or close a row's More menu.
    ToggleMenu(MenuTarget),
}

impl VersionAction {
    /// The engine command this click asks for, when it asks for one directly.
    ///
    /// `None` for the clicks that are the panel's own state ([`Self::Submit`]
    /// builds its command from the form, in [`VersionsPanelState::apply`]).
    pub fn command(&self) -> Option<VersionCommand> {
        Some(match self {
            Self::Close | Self::ExitPreview => {
                VersionCommand::new("version.exitPreview", json!({}))
            }
            Self::Preview(id) => VersionCommand::new("version.preview", json!({ "id": id })),
            Self::Restore(id) => VersionCommand::new("version.restore", json!({ "id": id })),
            Self::Compare(from, to) => VersionCommand::new(
                "version.compare",
                json!({ "from": from, "to": to, "show": true }),
            ),
            Self::Duplicate(id) => VersionCommand::new("version.duplicate", json!({ "id": id })),
            Self::Delete(id) => VersionCommand::new("version.delete", json!({ "id": id })),
            Self::OpenBranch(id) => VersionCommand::new("branch.open", json!({ "id": id })),
            Self::ReviewBranch(id) => VersionCommand::new("branch.review", json!({ "id": id })),
            Self::ArchiveBranch(id) => VersionCommand::new("branch.archive", json!({ "id": id })),
            Self::ToggleGroup(_)
            | Self::New
            | Self::NewBranch
            | Self::Submit
            | Self::CancelForm
            | Self::Focus(_)
            | Self::Edit(_)
            | Self::AskDelete(_)
            | Self::CancelDelete
            | Self::ToggleMenu(_) => return None,
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// Which field of a form has the cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormField {
    Name,
    Description,
}

impl FormField {
    /// The next field, skipping the description a branch has no use for.
    pub fn next(self, branch: bool) -> Self {
        match (self, branch) {
            (Self::Name, false) => Self::Description,
            _ => Self::Name,
        }
    }
}

/// Title and description being written; `id` is the version being edited
/// (`None` = a new one). A new branch's form has a name only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionForm {
    /// The version being renamed, if any.
    pub id: Option<String>,
    /// Whether this is a branch's form rather than a version's.
    pub branch: bool,
    pub name: TextDraft,
    pub description: TextDraft,
    /// The field the cursor is in.
    pub focus: FormField,
}

impl VersionForm {
    /// A form over `name` and `description`; `id` is the version being edited.
    pub fn new(id: Option<String>, name: &str, description: &str) -> Self {
        Self {
            id,
            branch: false,
            name: TextDraft::selected(name),
            description: TextDraft::selected(description),
            focus: FormField::Name,
        }
    }

    /// A new branch's form: a name and nothing else.
    pub fn branch() -> Self {
        Self {
            branch: true,
            ..Self::new(None, "", "")
        }
    }

    /// Whether this is the save form (a new version), not a rename or branch.
    pub fn is_new_version(&self) -> bool {
        self.id.is_none() && !self.branch
    }

    /// Whether the form may be submitted: a rename needs a name, a new
    /// version does not (the engine numbers it).
    pub fn can_submit(&self) -> bool {
        self.id.is_none() || !self.name.text().trim().is_empty()
    }
}

/// Which row's More menu is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Version(String),
    Branch(String),
}

/// The panel's own state.
///
/// A cell the surface that hosts the panel owns, so the form, the menu and the
/// unfolded autosaves survive repaints while the panel itself stays a function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VersionsPanelState {
    /// The save form (new version) or the edit form of a version or branch.
    pub form: Option<VersionForm>,
    /// The version waiting for delete confirmation.
    pub confirm_delete: Option<String>,
    /// Runs of autosaves shown unfolded (keyed by their newest version's id).
    pub open_groups: BTreeSet<String>,
    /// The row whose More menu is open.
    pub menu: Option<MenuTarget>,
}

impl VersionsPanelState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the section is part-way through something.
    pub fn is_busy(&self) -> bool {
        self.form.is_some() || self.confirm_delete.is_some()
    }

    /// Give up whatever the section was part-way through.
    pub fn cancel(&mut self) -> bool {
        if self.form.take().is_some() {
            return true;
        }
        self.confirm_delete.take().is_some()
    }

    /// Apply one click: change the panel's state and return the engine command
    /// it asks for, if any.
    ///
    /// `rows` is the history, oldest first, so [`VersionAction::Edit`] can
    /// open the form over the version's own name and description.
    pub fn apply(&mut self, action: VersionAction, rows: &[VersionRow]) -> Option<VersionCommand> {
        match action {
            VersionAction::Close => {
                *self = Self::default();
                VersionAction::ExitPreview.command()
            }
            VersionAction::ToggleGroup(id) => {
                if !self.open_groups.remove(&id) {
                    self.open_groups.insert(id);
                }
                None
            }
            VersionAction::ToggleMenu(target) => {
                self.menu = if self.menu.as_ref() == Some(&target) {
                    None
                } else {
                    Some(target)
                };
                None
            }
            VersionAction::New => {
                self.confirm_delete = None;
                self.menu = None;
                self.form = if self.form.as_ref().is_some_and(VersionForm::is_new_version) {
                    None
                } else {
                    Some(VersionForm::new(None, "", ""))
                };
                None
            }
            VersionAction::NewBranch => {
                self.confirm_delete = None;
                self.menu = None;
                self.form = if self.form.as_ref().is_some_and(|f| f.branch) {
                    None
                } else {
                    Some(VersionForm::branch())
                };
                None
            }
            VersionAction::Submit => self.submit(),
            VersionAction::CancelForm => {
                self.form = None;
                None
            }
            VersionAction::Focus(field) => {
                if let Some(form) = self.form.as_mut() {
                    form.focus = field;
                }
                None
            }
            VersionAction::Edit(id) => {
                let row = rows.iter().find(|r| r.id == id)?;
                self.confirm_delete = None;
                self.menu = None;
                self.form = Some(VersionForm::new(Some(id), &row.name, &row.description));
                None
            }
            VersionAction::AskDelete(id) => {
                self.form = None;
                self.menu = None;
                self.confirm_delete = Some(id);
                None
            }
            VersionAction::CancelDelete => {
                self.confirm_delete = None;
                None
            }
            action @ (VersionAction::Preview(_)
            | VersionAction::ExitPreview
            | VersionAction::Restore(_)
            | VersionAction::Compare(_, _)
            | VersionAction::Duplicate(_)
            | VersionAction::Delete(_)
            | VersionAction::OpenBranch(_)
            | VersionAction::ReviewBranch(_)
            | VersionAction::ArchiveBranch(_)) => {
                self.menu = None;
                if matches!(action, VersionAction::Delete(_)) {
                    self.confirm_delete = None;
                }
                action.command()
            }
        }
    }

    /// The command the form asks for, if the form can be submitted.
    fn submit(&mut self) -> Option<VersionCommand> {
        let form = self.form.take()?;
        let name = form.name.text().trim().to_owned();
        let description = form.description.text().trim().to_owned();
        if form.branch {
            Some(VersionCommand::new(
                "branch.create",
                json!({ "name": name }),
            ))
        } else if let Some(id) = &form.id {
            if name.is_empty() {
                // The engine refuses an empty rename: keep the form open.
                self.form = Some(form);
                return None;
            }
            Some(VersionCommand::new(
                "version.rename",
                json!({ "id": id, "name": name, "description": description }),
            ))
        } else {
            Some(VersionCommand::new(
                "file.saveVersion",
                json!({ "name": name, "description": description }),
            ))
        }
    }

    /// Handle one keystroke.
    ///
    /// Returns the action the key asks for, if the key was the section's own.
    /// Escape is claimed only while the section has something to give up:
    /// otherwise it belongs to the editor's Escape ladder.
    pub fn handle_key(&mut self, key: &str) -> Option<VersionAction> {
        if let Some(form) = self.form.as_mut() {
            if key == "escape" {
                return Some(VersionAction::CancelForm);
            }
            if key == "tab" {
                form.focus = form.focus.next(form.branch);
                return None;
            }
            // Enter submits from the name field; from the description only
            // with the command modifier, as in the reference (a plain Enter
            // belongs to the description text).
            if key == "enter" && form.focus == FormField::Name {
                return Some(VersionAction::Submit);
            }
            if key == "enter" && form.focus == FormField::Description {
                return None;
            }
            if key == "cmd-enter" && form.focus == FormField::Description {
                return Some(VersionAction::Submit);
            }
            let draft = match form.focus {
                FormField::Name => &mut form.name,
                FormField::Description => &mut form.description,
            };
            if draft.handle_key(key) == KeyOutcome::Commit {
                return Some(VersionAction::Submit);
            }
            return None;
        }
        if self.confirm_delete.is_some() && key == "escape" {
            return Some(VersionAction::CancelDelete);
        }
        None
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the versions panel must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the command.
pub trait VersionsHost: Sized + 'static {
    /// Run a command through the engine.
    fn run_version_command(&mut self, command: VersionCommand, cx: &mut Context<Self>);
}

const DOT_X: f32 = 20.0;
const TEXT_X: f32 = 36.0;
const ROW_H: f32 = 50.0;
const NAME_Y: f32 = 17.0;

/// The Versions panel, as an element.
pub fn versions_section<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let now = now_secs();
    let mut panel = column().w_full().pb(px(16.0));
    panel = panel.child(header(model, state, cx));
    // The save form sits under the header, above the branches.
    let save_form = state
        .borrow()
        .form
        .as_ref()
        .filter(|f| f.is_new_version())
        .cloned();
    if let Some(form) = save_form {
        panel = panel.child(div().pt(px(12.0)));
        panel = panel.child(form_row(
            &form,
            "Save",
            "version-form",
            16.0,
            state,
            &model.rows,
            cx,
        ));
        panel = panel.child(div().pt(px(12.0)));
        panel = panel.child(separator());
    }
    panel = panel.child(branch_section(model, state, cx, now));
    panel = panel.child(div().pt(px(8.0)));
    panel = panel.child(separator());
    panel = panel.child(div().pt(px(4.0)));
    panel = panel.child(current_row(model, state, cx));
    panel = panel.child(version_rows(model, state, cx, now));
    if model.rows.is_empty() {
        panel = panel.child(empty_note());
    }
    panel
}

/// The header: the title, the close button and the save button.
fn header<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let new_open = state
        .borrow()
        .form
        .as_ref()
        .is_some_and(VersionForm::is_new_version);
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(48.0))
        .px(px(16.0))
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("Version history"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(icon_button(
                    "version-close",
                    "×",
                    false,
                    VersionAction::Close,
                    state,
                    &model.rows,
                    cx,
                ))
                .child(icon_button(
                    "version-new",
                    "＋",
                    new_open,
                    VersionAction::New,
                    state,
                    &model.rows,
                    cx,
                )),
        )
}

/// A small square button with a glyph in it.
fn icon_button<T: VersionsHost>(
    selector: &'static str,
    glyph: &'static str,
    active: bool,
    action: VersionAction,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut button = div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded_md()
        .text_sm()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(click(state, rows, action)));
    if active {
        button = button.bg(rgb(theme::tokens_now().hover));
    }
    button.child(glyph)
}

// ── Branches ───────────────────────────────────────────────────────────────

/// The branches: the header, the new-branch form, the rows and the empty note.
fn branch_section<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
    now: u64,
) -> Div {
    let mut section = column().gap_1();
    section = section.child(section_header(
        "Branches",
        "Create branch",
        "branch-create",
        VersionAction::NewBranch,
        state,
        &model.rows,
        cx,
    ));
    let branch_form = state.borrow().form.as_ref().filter(|f| f.branch).cloned();
    if let Some(form) = branch_form {
        section = section.child(form_row(
            &form,
            "Create",
            "branch-form",
            16.0,
            state,
            &model.rows,
            cx,
        ));
        section = section.child(div().h(px(8.0)));
    }
    for branch in &model.branches {
        section = section.child(branch_row(branch, state, &model.rows, cx, now));
    }
    if model.branches.is_empty() {
        section = section.child(
            div()
                .id("branches-empty")
                .debug_selector(|| "branches-empty".to_owned())
                .px(px(16.0))
                .py(px(6.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("No branches. A branch is a copy of the file to try changes in, then review and merge."),
        );
    }
    section
}

/// A section header: its title and one action.
fn section_header<T: VersionsHost>(
    title: &'static str,
    action_label: &'static str,
    selector: &'static str,
    action: VersionAction,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .px(px(16.0))
        .py(px(6.0))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(title),
        )
        .child(
            div()
                .id(selector)
                .debug_selector(move || selector.to_owned())
                .flex()
                .items_center()
                .gap_1()
                .px(px(6.0))
                .py(px(3.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child("＋")
                .child(action_label)
                .on_click(cx.listener(click(state, rows, action))),
        )
}

/// One branch: its name, state and date, with its More menu.
fn branch_row<T: VersionsHost>(
    branch: &BranchRow,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
    now: u64,
) -> Div {
    let id = branch.id.clone();
    let open = state.borrow().menu == Some(MenuTarget::Branch(id.clone()));
    let selector = format!("branch-row-{id}");
    let mut block = column();
    block = block.child(
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_start()
            .min_h(px(44.0))
            .px(px(16.0))
            .py(px(6.0))
            .gap_2()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(click(state, rows, VersionAction::OpenBranch(id.clone()))))
            .child(
                column()
                    .flex_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if branch.is_active() {
                                theme::tokens_now().text
                            } else {
                                theme::tokens_now().text_secondary
                            }))
                            .truncate()
                            .child(branch.name.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(theme::tokens_now().text_secondary))
                            .child(format!(
                                "{} · {}",
                                branch.state_label(),
                                ago_long(now, branch.time)
                            )),
                    ),
            )
            .child(more_button(
                &format!("branch-more-{id}"),
                MenuTarget::Branch(id.clone()),
                state,
                rows,
                cx,
            )),
    );
    if open {
        block = block.child(branch_menu(branch, state, rows, cx));
    }
    block
}

/// A branch's More menu: open it, review it, archive it while it is active.
fn branch_menu<T: VersionsHost>(
    branch: &BranchRow,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> Div {
    let id = branch.id.clone();
    let mut menu = menu_box();
    menu = menu.child(menu_item(
        format!("branch-menu-{id}-open"),
        "Open",
        VersionAction::OpenBranch(id.clone()),
        state,
        rows,
        cx,
    ));
    menu = menu.child(menu_item(
        format!("branch-menu-{id}-review"),
        "Review and merge",
        VersionAction::ReviewBranch(id.clone()),
        state,
        rows,
        cx,
    ));
    if branch.is_active() {
        menu = menu.child(menu_item(
            format!("branch-menu-{id}-archive"),
            "Archive",
            VersionAction::ArchiveBranch(id),
            state,
            rows,
            cx,
        ));
    }
    menu
}

// ── The timeline ───────────────────────────────────────────────────────────

/// The timeline's line and dot for a row: the line continues above and/or
/// below the dot; a filled dot marks the current version.
fn timeline(top: bool, bottom: bool, current: bool, dot_y: f32) -> Div {
    let mut gutter = div().relative().w(px(TEXT_X)).flex_none();
    if top {
        gutter = gutter.child(
            div()
                .absolute()
                .left(px(DOT_X))
                .top(px(0.0))
                .h(px(dot_y))
                .w(px(1.0))
                .bg(rgb(theme::tokens_now().border)),
        );
    }
    if bottom {
        gutter = gutter.child(
            div()
                .absolute()
                .left(px(DOT_X))
                .top(px(dot_y))
                .bottom(px(0.0))
                .w(px(1.0))
                .bg(rgb(theme::tokens_now().border)),
        );
    }
    let dot = if current {
        div()
            .absolute()
            .left(px(DOT_X - 4.0))
            .top(px(dot_y - 4.0))
            .size(px(8.0))
            .rounded_full()
            .bg(rgb(theme::tokens_now().accent))
    } else {
        div()
            .absolute()
            .left(px(DOT_X - 3.5))
            .top(px(dot_y - 3.5))
            .size(px(7.0))
            .rounded_full()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
    };
    gutter.child(dot)
}

// ── The current version ────────────────────────────────────────────────────

/// The current version's row; `active` when it is what the canvas shows.
fn current_row<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let active = model.previewing.is_none();
    let more = !model.rows.is_empty();
    let mut row = div()
        .id("version-current")
        .debug_selector(|| "version-current".to_owned())
        .flex()
        .items_stretch()
        .h(px(36.0))
        .w_full()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(timeline(false, more, true, 18.0))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .pr(px(16.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("Current version"),
        );
    if active {
        row = row.bg(rgb(theme::tokens_now().selected_row));
    } else {
        row = row.on_click(cx.listener(click(state, &model.rows, VersionAction::ExitPreview)));
    }
    row
}

// ── The version history ────────────────────────────────────────────────────

/// The version rows, newest first, with runs of autosaves folded.
fn version_rows<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
    now: u64,
) -> Div {
    let rows: Vec<VersionRow> = model.listed().cloned().collect();
    let last = rows.len().saturating_sub(1);
    let mut list = column();
    let mut i = 0;
    let mut group_end = 0;
    while let Some(row) = rows.get(i) {
        // Two or more autosaves in a row fold into one line (open while one of
        // them is shown).
        if i >= group_end {
            let run = rows.iter().skip(i).take_while(|r| r.auto).count();
            if run >= 2 {
                group_end = i + run;
                let open = state.borrow().open_groups.contains(&row.id)
                    || rows
                        .iter()
                        .skip(i)
                        .take(run)
                        .any(|r| model.previewing.as_deref() == Some(r.id.as_str()));
                list = list.child(autosave_group(
                    &row.id,
                    run,
                    open,
                    group_end > last && !open,
                    state,
                    &model.rows,
                    cx,
                ));
                if !open {
                    i = group_end;
                    continue;
                }
            }
        }
        let confirm = state.borrow().confirm_delete.as_deref() == Some(row.id.as_str());
        let editing = state
            .borrow()
            .form
            .as_ref()
            .is_some_and(|f| f.id.as_deref() == Some(row.id.as_str()));
        if confirm {
            list = list.child(inline_row(
                i == last,
                confirm_row(row, state, &model.rows, cx),
            ));
        } else if editing {
            if let Some(form) = state.borrow().form.clone() {
                list = list.child(inline_row(
                    i == last,
                    form_row(
                        &form,
                        "Save",
                        "version-edit-form",
                        TEXT_X,
                        state,
                        &model.rows,
                        cx,
                    ),
                ));
            }
        } else {
            let previous = rows.get(i + 1).map(|r| r.id.as_str());
            let previewing = model.previewing.as_deref() == Some(row.id.as_str());
            list = list.child(version_row(
                row,
                previous,
                i == last,
                previewing,
                state,
                &model.rows,
                cx,
                now,
            ));
        }
        i += 1;
    }
    list
}

/// The folded line for `n` autosaves in a row.
fn autosave_group<T: VersionsHost>(
    group_id: &str,
    n: usize,
    open: bool,
    last: bool,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    let selector = format!("autosave-group-{group_id}");
    let action = VersionAction::ToggleGroup(group_id.to_owned());
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector({
            let selector = selector.clone();
            move || selector.clone()
        })
        .flex()
        .items_stretch()
        .h(px(32.0))
        .w_full()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(click(state, rows, action)))
        .child(timeline(true, !last, false, 16.0))
        .child(
            div()
                .flex_1()
                .flex()
                .items_center()
                .gap_2()
                .pr(px(16.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(if open { "▾" } else { "▸" })
                .child(autosave_label(n)),
        )
}

/// One version row: the timeline, its name, date, description and More menu.
#[expect(
    clippy::too_many_arguments,
    reason = "a row reads independent pieces of the version list"
)]
fn version_row<T: VersionsHost>(
    row: &VersionRow,
    previous: Option<&str>,
    last: bool,
    previewing: bool,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
    now: u64,
) -> Div {
    let id = row.id.clone();
    let open = state.borrow().menu == Some(MenuTarget::Version(id.clone()));
    let selector = format!("version-row-{id}");
    let mut block = column();
    let mut line = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_stretch()
        .min_h(px(ROW_H))
        .w_full()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(click(
            state,
            rows,
            if previewing {
                VersionAction::ExitPreview
            } else {
                VersionAction::Preview(id.clone())
            },
        )))
        .child(timeline(true, !last, false, NAME_Y));
    if previewing {
        line = line.bg(rgb(theme::tokens_now().selected_row));
    }
    let mut text = column()
        .flex_1()
        .py(px(8.0))
        .pr(px(16.0))
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme::tokens_now().text))
                        .truncate()
                        .child(row.name.clone()),
                )
                .child(more_button(
                    &format!("version-more-{id}"),
                    MenuTarget::Version(id.clone()),
                    state,
                    rows,
                    cx,
                )),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(ago_long(now, row.time)),
        );
    if !row.description.is_empty() {
        text = text.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .line_clamp(3)
                .child(row.description.clone()),
        );
    }
    line = line.child(text);
    block = block.child(line);
    if open {
        block = block.child(version_menu(row, previous, state, rows, cx));
    }
    block
}

/// A version's More menu.
fn version_menu<T: VersionsHost>(
    row: &VersionRow,
    previous: Option<&str>,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> Div {
    let id = row.id.clone();
    let mut menu = menu_box();
    menu = menu.child(menu_item(
        format!("version-menu-{id}-restore"),
        "Restore this version",
        VersionAction::Restore(id.clone()),
        state,
        rows,
        cx,
    ));
    menu = menu.child(menu_item(
        format!("version-menu-{id}-compare-current"),
        "Compare with current version",
        VersionAction::Compare(id.clone(), None),
        state,
        rows,
        cx,
    ));
    if let Some(previous) = previous {
        menu = menu.child(menu_item(
            format!("version-menu-{id}-compare-previous"),
            "Compare with previous version",
            VersionAction::Compare(previous.to_owned(), Some(id.clone())),
            state,
            rows,
            cx,
        ));
    }
    menu = menu.child(menu_item(
        format!("version-menu-{id}-rename"),
        "Rename",
        VersionAction::Edit(id.clone()),
        state,
        rows,
        cx,
    ));
    menu = menu.child(menu_item(
        format!("version-menu-{id}-duplicate"),
        "Duplicate",
        VersionAction::Duplicate(id.clone()),
        state,
        rows,
        cx,
    ));
    menu = menu.child(menu_item(
        format!("version-menu-{id}-delete"),
        "Delete",
        VersionAction::AskDelete(id),
        state,
        rows,
        cx,
    ));
    menu
}

/// The "⋯" that opens a row's More menu.
fn more_button<T: VersionsHost>(
    selector: &str,
    target: MenuTarget,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    let selector = selector.to_owned();
    // The listener is 'static: the shared state and the rows are owned in it,
    // not borrowed from the frame.
    let menu_state = Rc::clone(state);
    let menu_rows = rows.to_vec();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child("⋯")
        .on_click(cx.listener(move |host, _event, _window, cx| {
            // The button is inside the row, and the row opens the version: the
            // button keeps the click to itself.
            cx.stop_propagation();
            let command = menu_state
                .borrow_mut()
                .apply(VersionAction::ToggleMenu(target.clone()), &menu_rows);
            if let Some(command) = command {
                host.run_version_command(command, cx);
            }
            cx.notify();
        }))
}

// ── Inline rows ────────────────────────────────────────────────────────────

/// A row holding a form or a confirmation, with the timeline running past it.
fn inline_row(last: bool, inner: Div) -> Div {
    div()
        .flex()
        .items_stretch()
        .w_full()
        .child(timeline(true, !last, false, 20.0))
        .child(div().flex_1().py(px(8.0)).pr(px(16.0)).child(inner))
}

/// The delete confirmation for a version.
fn confirm_row<T: VersionsHost>(
    row: &VersionRow,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> Div {
    let mut confirm = column().gap_2();
    confirm = confirm.child(
        div()
            .id("version-confirm-text")
            .debug_selector(|| "version-confirm-text".to_owned())
            .text_xs()
            .text_color(rgb(theme::tokens_now().text))
            .child(format!("Delete “{}”? This can't be undone.", row.name)),
    );
    confirm = confirm.child(
        div()
            .flex()
            .justify_end()
            .gap_2()
            .child(button(
                "version-confirm-cancel",
                "Cancel",
                false,
                true,
                VersionAction::CancelDelete,
                state,
                rows,
                cx,
            ))
            .child(button(
                "version-confirm-delete",
                "Delete",
                true,
                true,
                VersionAction::Delete(row.id.clone()),
                state,
                rows,
                cx,
            )),
    );
    confirm
}

/// The title/description form, with Cancel and a primary button.
fn form_row<T: VersionsHost>(
    form: &VersionForm,
    submit: &'static str,
    selector_prefix: &'static str,
    indent: f32,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> Div {
    let mut fields = column().gap_2().pl(px(indent)).pr(px(16.0)).py(px(4.0));
    fields = fields.child(form_field(
        form,
        FormField::Name,
        if form.branch { "Branch name" } else { "Title" },
        selector_prefix,
        state,
        rows,
        cx,
    ));
    if !form.branch {
        fields = fields.child(form_field(
            form,
            FormField::Description,
            "Describe what changed",
            selector_prefix,
            state,
            rows,
            cx,
        ));
    }
    fields = fields.child(
        div()
            .flex()
            .justify_end()
            .gap_2()
            .child(button(
                match selector_prefix {
                    "branch-form" => "branch-form-cancel",
                    _ => "version-form-cancel",
                },
                "Cancel",
                false,
                true,
                VersionAction::CancelForm,
                state,
                rows,
                cx,
            ))
            .child(button(
                match selector_prefix {
                    "branch-form" => "branch-form-submit",
                    "version-edit-form" => "version-edit-submit",
                    _ => "version-form-submit",
                },
                submit,
                true,
                form.can_submit(),
                VersionAction::Submit,
                state,
                rows,
                cx,
            )),
    );
    fields
}

/// One form field: its value, a caret while it has the cursor, or the hint.
fn form_field<T: VersionsHost>(
    form: &VersionForm,
    field: FormField,
    hint: &'static str,
    selector_prefix: &'static str,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    let (text, focused) = match field {
        FormField::Name => (form.name.text(), form.focus == FormField::Name),
        FormField::Description => (
            form.description.text(),
            form.focus == FormField::Description,
        ),
    };
    let empty = text.is_empty();
    let shown = if empty {
        hint.to_owned()
    } else if focused {
        format!("{text}|")
    } else {
        text.to_owned()
    };
    let selector = format!(
        "{selector_prefix}-{}",
        match field {
            FormField::Name => "name",
            FormField::Description => "description",
        }
    );
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .px(px(8.0))
        .py(px(5.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(if focused {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().border
        }))
        .text_xs()
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .child(shown)
        .on_click(cx.listener(click(state, rows, VersionAction::Focus(field))))
}

// ── Small pieces ───────────────────────────────────────────────────────────

/// A button: Cancel, or the primary action.
#[expect(
    clippy::too_many_arguments,
    reason = "the button's parts are independent inputs of one control"
)]
fn button<T: VersionsHost>(
    selector: &'static str,
    label: &'static str,
    primary: bool,
    enabled: bool,
    action: VersionAction,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut button = div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .px(px(10.0))
        .py(px(5.0))
        .rounded_md()
        .text_xs()
        .text_color(rgb(if primary {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .bg(rgb(if primary {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().bg
        }))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(label);
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(click(state, rows, action)));
    } else {
        button = button.opacity(0.5);
    }
    button
}

/// One item of a row's More menu.
fn menu_item<T: VersionsHost>(
    selector: String,
    label: &'static str,
    action: VersionAction,
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    cx: &mut Context<T>,
) -> impl IntoElement {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .px(px(8.0))
        .py(px(5.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label)
        .on_click(cx.listener(click(state, rows, action)))
}

/// The box every row menu is drawn in.
fn menu_box() -> Div {
    column()
        .gap_1()
        .m(px(8.0))
        .p(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
}

/// The empty history's note.
fn empty_note() -> impl IntoElement {
    div()
        .id("versions-empty")
        .debug_selector(|| "versions-empty".to_owned())
        .pl(px(TEXT_X))
        .pr(px(16.0))
        .py(px(8.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child("No saved versions yet. Save a version to mark a point in your work you can come back to.")
}

/// A hairline between two groups of rows.
fn separator() -> Div {
    div().h(px(1.0)).w_full().bg(rgb(theme::BORDER_SOFT))
}

/// A plain vertical stack.
fn column() -> Div {
    div().flex().flex_col()
}

/// The click handler a control shares: apply the click to the panel's state,
/// then run the command it asked for.
fn click<T: VersionsHost>(
    state: &Rc<RefCell<VersionsPanelState>>,
    rows: &[VersionRow],
    action: VersionAction,
) -> impl Fn(&mut T, &gpui::ClickEvent, &mut gpui::Window, &mut Context<T>) + 'static {
    let state = Rc::clone(state);
    let rows = rows.to_vec();
    move |host, _event, _window, cx| {
        let command = state.borrow_mut().apply(action.clone(), &rows);
        if let Some(command) = command {
            host.run_version_command(command, cx);
        }
        cx.notify();
    }
}

// ── The preview banner ────────────────────────────────────────────────────

/// While a version is shown: a banner naming it, with Back and Restore.
///
/// figcraft draws it over the canvas. A surface that shows a preview can mount
/// it above the canvas; with no preview it draws nothing.
pub fn preview_banner<T: VersionsHost>(
    model: &VersionsModel,
    state: &Rc<RefCell<VersionsPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(row) = model.previewing_row() else {
        return div().into_any_element();
    };
    let now = now_secs();
    let id = row.id.clone();
    div()
        .id("version-preview-banner")
        .debug_selector(|| "version-preview-banner".to_owned())
        .flex()
        .items_center()
        .gap_3()
        .px(px(12.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child("◷")
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(format!("Viewing “{}”", row.name)),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(ago_long(now, row.time)),
        )
        .child(button(
            "version-banner-back",
            "Back to current",
            false,
            true,
            VersionAction::ExitPreview,
            state,
            &model.rows,
            cx,
        ))
        .child(button(
            "version-banner-restore",
            "Restore this version",
            true,
            true,
            VersionAction::Restore(id),
            state,
            &model.rows,
            cx,
        ))
        .into_any_element()
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, Entity, IntoElement, Render, TestAppContext, VisualTestContext};
    use serde_json::json;

    // ── Dates ──────────────────────────────────────────────────────────────

    #[test]
    fn the_relative_dates_are_figcrafts_words() {
        let now = 2_000_000_000;
        assert_eq!(ago_long(now, now - 30), "Just now");
        assert_eq!(ago_long(now, now - 60), "1 minute ago");
        assert_eq!(ago_long(now, now - 5 * 60), "5 minutes ago");
        assert_eq!(ago_long(now, now - 3_600), "1 hour ago");
        assert_eq!(ago_long(now, now - 3 * 3_600), "3 hours ago");
        assert_eq!(ago_long(now, now - 86_400), "Yesterday");
        assert_eq!(ago_long(now, now - 3 * 86_400), "3 days ago");
        assert_eq!(ago_long(now, now - 2 * 604_800), "2 weeks ago");
        assert_eq!(ago_long(now, now - 3 * 2_592_000), "3 months ago");
        assert_eq!(ago_long(now, now - 2 * 31_536_000), "2 years ago");
    }

    #[test]
    fn an_unknown_or_future_time_has_no_date() {
        assert_eq!(ago_long(100, 0), "", "a version with no time");
        assert_eq!(ago_long(100, 200), "", "a clock ahead of this one");
    }

    #[test]
    fn the_autosave_line_counts_versions() {
        assert_eq!(autosave_label(1), "1 autosave version");
        assert_eq!(autosave_label(2), "2 autosave versions");
    }

    // ── The model ──────────────────────────────────────────────────────────

    /// A session with a rectangle, two saved versions and a branch.
    fn session_with_history() -> (Session, Vec<String>, String) {
        let mut session = Session::new();
        session
            .execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 10, "height": 10}),
            )
            .expect("a rectangle");
        let first = session
            .execute(
                "file.saveVersion",
                &json!({"name": "Kickoff", "description": "one box"}),
            )
            .expect("the first version")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        session
            .execute(
                "shape.rectangle",
                &json!({"x": 20, "y": 0, "width": 10, "height": 10}),
            )
            .expect("another rectangle");
        let second = session
            .execute("file.saveVersion", &json!({"name": "Second"}))
            .expect("the second version")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        let branch = session
            .execute("branch.create", &json!({"name": "Experiment"}))
            .expect("a branch")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        // Creating a branch opens its tab and switches to it. The panel reads the
        // version history of the tab in front, and a branch tab keeps its own
        // history (one "Created" version), so go back to the file's tab.
        session
            .execute("doc.switch", &json!({"index": 0}))
            .expect("back to the file's tab");
        (session, vec![first, second], branch)
    }

    #[test]
    fn the_model_reads_the_engines_history_oldest_first() {
        let (session, ids, _) = session_with_history();
        let model = VersionsModel::read(&session);
        assert_eq!(model.rows.len(), 2);
        assert_eq!(model.rows[0].id, ids[0]);
        assert_eq!(model.rows[0].name, "Kickoff");
        assert_eq!(model.rows[0].description, "one box");
        assert!(model.rows[0].time > 0, "the engine stamps the time");
        assert!(!model.rows[0].auto, "a named version is not an autosave");
        assert_eq!(model.rows[1].id, ids[1]);
        assert_eq!(model.previewing, None);
        // The panel lists newest first.
        let listed: Vec<&str> = model.listed().map(|r| r.id.as_str()).collect();
        assert_eq!(listed, vec![ids[1].as_str(), ids[0].as_str()]);
    }

    #[test]
    fn the_model_reads_the_branches_and_the_preview() {
        let (mut session, ids, branch) = session_with_history();
        session
            .execute("version.preview", &json!({"id": ids[0]}))
            .expect("the preview");
        let model = VersionsModel::read(&session);
        assert_eq!(model.previewing.as_deref(), Some(ids[0].as_str()));
        assert_eq!(
            model.previewing_row().map(|r| r.name.as_str()),
            Some("Kickoff")
        );
        assert_eq!(model.branches.len(), 1);
        assert_eq!(model.branches[0].id, branch);
        assert_eq!(model.branches[0].name, "Experiment");
        assert!(model.branches[0].is_active());
        assert_eq!(model.branches[0].state_label(), "Active");
    }

    #[test]
    fn a_session_with_no_document_is_the_empty_model() {
        let session = Session::new();
        let model = VersionsModel::read(&session);
        assert_eq!(model, VersionsModel::default());
    }

    // ── The commands ──────────────────────────────────────────────────────

    #[test]
    fn a_version_click_builds_the_engines_command() {
        let action = VersionAction::Restore("v1".to_owned());
        let command = action.command().expect("restore runs a command");
        assert_eq!(command.id, "version.restore");
        assert_eq!(command.params, json!({"id": "v1"}));

        let command = VersionAction::Compare("v1".to_owned(), Some("v2".to_owned()))
            .command()
            .expect("compare runs a command");
        assert_eq!(command.id, "version.compare");
        assert_eq!(
            command.params,
            json!({"from": "v1", "to": "v2", "show": true})
        );

        // With the current file as the other side, `to` is null.
        let command = VersionAction::Compare("v1".to_owned(), None)
            .command()
            .expect("compare runs a command");
        assert_eq!(command.params["to"], Value::Null);
    }

    #[test]
    fn a_branch_click_builds_the_engines_command() {
        for (action, id) in [
            (VersionAction::OpenBranch("b".to_owned()), "branch.open"),
            (VersionAction::ReviewBranch("b".to_owned()), "branch.review"),
            (
                VersionAction::ArchiveBranch("b".to_owned()),
                "branch.archive",
            ),
        ] {
            let command = action.command().expect("a branch command");
            assert_eq!(command.id, id);
            assert_eq!(command.params, json!({"id": "b"}));
        }
    }

    // ── The panel's state ────────────────────────────────────────────────

    fn rows() -> Vec<VersionRow> {
        vec![
            VersionRow {
                id: "v1".to_owned(),
                name: "Kickoff".to_owned(),
                description: "one box".to_owned(),
                time: 10,
                auto: false,
            },
            VersionRow {
                id: "v2".to_owned(),
                name: "Second".to_owned(),
                description: String::new(),
                time: 20,
                auto: false,
            },
        ]
    }

    #[test]
    fn the_save_form_submits_the_engines_save_version() {
        let mut state = VersionsPanelState::new();
        assert!(state.apply(VersionAction::New, &rows()).is_none());
        let form = state.form.as_ref().expect("the save form");
        assert!(form.is_new_version());
        // Type a name and a description.
        state.form.as_mut().unwrap().name = TextDraft::selected("Draft");
        state.form.as_mut().unwrap().description = TextDraft::selected(" first ");
        let command = state
            .apply(VersionAction::Submit, &rows())
            .expect("the save command");
        assert_eq!(command.id, "file.saveVersion");
        assert_eq!(
            command.params,
            json!({"name": "Draft", "description": "first"}),
            "the engine gets the trimmed text"
        );
        assert!(state.form.is_none(), "the form closed");
    }

    #[test]
    fn a_rename_keeps_its_form_when_the_name_is_empty() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::Edit("v1".to_owned()), &rows());
        let form = state.form.as_ref().expect("the edit form");
        assert_eq!(form.id.as_deref(), Some("v1"));
        assert_eq!(form.name.text(), "Kickoff");
        assert_eq!(form.description.text(), "one box");
        // An empty rename is refused before it reaches the engine.
        state.form.as_mut().unwrap().name = TextDraft::selected("  ");
        assert!(state.apply(VersionAction::Submit, &rows()).is_none());
        assert!(state.form.is_some(), "the form stays open to be fixed");

        // A named rename is the engine's command.
        state.form.as_mut().unwrap().name = TextDraft::selected("Renamed");
        let command = state
            .apply(VersionAction::Submit, &rows())
            .expect("the rename command");
        assert_eq!(command.id, "version.rename");
        assert_eq!(
            command.params,
            json!({"id": "v1", "name": "Renamed", "description": "one box"})
        );
    }

    #[test]
    fn the_branch_form_creates_a_branch() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::NewBranch, &rows());
        assert!(state.form.as_ref().is_some_and(|f| f.branch));
        state.form.as_mut().unwrap().name = TextDraft::selected("Explore");
        let command = state
            .apply(VersionAction::Submit, &rows())
            .expect("the branch command");
        assert_eq!(command.id, "branch.create");
        assert_eq!(command.params, json!({"name": "Explore"}));
    }

    #[test]
    fn deleting_a_version_asks_first_and_then_runs_the_command() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::AskDelete("v2".to_owned()), &rows());
        assert_eq!(state.confirm_delete.as_deref(), Some("v2"));
        assert!(state.is_busy());
        let command = state
            .apply(VersionAction::Delete("v2".to_owned()), &rows())
            .expect("the delete command");
        assert_eq!(command.id, "version.delete");
        assert_eq!(command.params, json!({"id": "v2"}));
        assert!(state.confirm_delete.is_none(), "the question is answered");
    }

    #[test]
    fn cancelling_the_delete_keeps_the_version() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::AskDelete("v2".to_owned()), &rows());
        assert!(state.apply(VersionAction::CancelDelete, &rows()).is_none());
        assert!(state.confirm_delete.is_none());
        assert!(!state.is_busy());
    }

    #[test]
    fn an_autosave_run_folds_and_unfolds() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::ToggleGroup("a2".to_owned()), &rows());
        assert!(state.open_groups.contains("a2"));
        state.apply(VersionAction::ToggleGroup("a2".to_owned()), &rows());
        assert!(!state.open_groups.contains("a2"));
    }

    #[test]
    fn a_row_click_previews_and_a_menu_click_toggles() {
        let mut state = VersionsPanelState::new();
        let command = state
            .apply(VersionAction::Preview("v1".to_owned()), &rows())
            .expect("the preview command");
        assert_eq!(command.id, "version.preview");
        assert_eq!(command.params, json!({"id": "v1"}));

        state.apply(
            VersionAction::ToggleMenu(MenuTarget::Version("v1".to_owned())),
            &rows(),
        );
        assert_eq!(state.menu, Some(MenuTarget::Version("v1".to_owned())));
        state.apply(
            VersionAction::ToggleMenu(MenuTarget::Version("v1".to_owned())),
            &rows(),
        );
        assert_eq!(state.menu, None);
    }

    #[test]
    fn close_resets_the_panel_and_ends_the_preview() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::New, &rows());
        state.confirm_delete = Some("v1".to_owned());
        let command = state
            .apply(VersionAction::Close, &rows())
            .expect("the close command");
        assert_eq!(command.id, "version.exitPreview");
        assert_eq!(state, VersionsPanelState::default());
    }

    #[test]
    fn the_form_keys_are_the_sections_own() {
        let mut state = VersionsPanelState::new();
        state.apply(VersionAction::New, &rows());
        // Typing goes into the focused field.
        assert!(state.handle_key("a").is_none());
        assert_eq!(state.form.as_ref().unwrap().name.text(), "a");
        // Tab moves to the description; Enter there submits only with cmd,
        // as in the reference.
        state.handle_key("tab");
        assert_eq!(state.form.as_ref().unwrap().focus, FormField::Description);
        assert_eq!(
            state.handle_key("enter"),
            None,
            "a plain Enter belongs to the description text"
        );
        assert_eq!(state.handle_key("cmd-enter"), Some(VersionAction::Submit));
        // Escape gives the form up. (The form is still open: `handle_key` only
        // reports the action; the caller applies it.)
        assert_eq!(state.handle_key("escape"), Some(VersionAction::CancelForm));

        // With nothing open, Escape is the editor ladder's.
        let mut state = VersionsPanelState::new();
        assert_eq!(state.handle_key("escape"), None);
    }

    // ── The panel, in a window ────────────────────────────────────────────

    /// A host that draws the section and remembers what it was asked to run.
    struct Host {
        model: VersionsModel,
        state: Rc<RefCell<VersionsPanelState>>,
        asked: Rc<RefCell<Vec<VersionCommand>>>,
    }

    impl Host {
        fn new(model: VersionsModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(VersionsPanelState::new())),
                asked: Rc::new(RefCell::new(Vec::new())),
            }
        }
    }

    impl VersionsHost for Host {
        fn run_version_command(&mut self, command: VersionCommand, cx: &mut Context<Self>) {
            self.asked.borrow_mut().push(command);
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            let model = self.model.clone();
            let state = Rc::clone(&self.state);
            versions_section(&model, &state, cx)
        }
    }

    fn open_section(
        cx: &mut TestAppContext,
        model: VersionsModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        crate::engine::ui::test_window(cx, |_, _| Host::new(model))
    }

    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(320.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// `debug_bounds` takes a `&'static str`, so a selector built from ids is
    /// leaked: a test process is short-lived and the strings are few.
    fn static_str(text: impl std::fmt::Display) -> &'static str {
        Box::leak(text.to_string().into_boxed_str())
    }

    fn bounds(
        window: &mut VisualTestContext,
        selector: impl std::fmt::Display,
    ) -> gpui::Bounds<gpui::Pixels> {
        let selector = static_str(selector);
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the section draws {selector}"))
    }

    fn has(window: &mut VisualTestContext, selector: impl std::fmt::Display) -> bool {
        window.debug_bounds(static_str(selector)).is_some()
    }

    #[gpui::test]
    fn the_section_draws_the_history_newest_first(cx: &mut TestAppContext) {
        let (session, ids, _) = session_with_history();
        let model = VersionsModel::read(&session);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        assert!(
            window.debug_bounds("version-current").is_some(),
            "the current version's row"
        );
        let newest = bounds(window, format!("version-row-{}", ids[1]));
        let oldest = bounds(window, format!("version-row-{}", ids[0]));
        assert!(
            newest.origin.y < oldest.origin.y,
            "the newest version is listed first: {newest:?} {oldest:?}"
        );
        assert!(
            window.debug_bounds("branch-row-").is_none(),
            "a branch row is named by its id, not by a prefix"
        );
        assert!(
            window.debug_bounds("versions-empty").is_none(),
            "a history that has versions has no empty state"
        );
    }

    #[gpui::test]
    fn an_empty_history_shows_figcrafts_empty_state(cx: &mut TestAppContext) {
        let (root, window) = open_section(cx, VersionsModel::default());
        draw(&root, window);
        assert!(
            window.debug_bounds("versions-empty").is_some(),
            "the empty history's note"
        );
        assert!(
            window.debug_bounds("branches-empty").is_some(),
            "and the empty branches note"
        );
    }

    #[gpui::test]
    fn the_more_menu_opens_with_figcrafts_items(cx: &mut TestAppContext) {
        let (session, ids, _) = session_with_history();
        let model = VersionsModel::read(&session);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let more = bounds(window, format!("version-more-{}", ids[1]));
        window.simulate_click(more.center(), gpui::Modifiers::none());
        window.run_until_parked();

        // The newest version has an older one before it, so both comparisons
        // are offered; the oldest has only the current one.
        for item in [
            "restore",
            "compare-current",
            "compare-previous",
            "rename",
            "duplicate",
            "delete",
        ] {
            assert!(
                has(window, format!("version-menu-{}-{item}", ids[1])),
                "the menu offers {item}"
            );
        }
    }

    #[gpui::test]
    fn clicking_a_menu_item_asks_the_engine(cx: &mut TestAppContext) {
        let (session, ids, _) = session_with_history();
        let model = VersionsModel::read(&session);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let more = bounds(window, format!("version-more-{}", ids[0]));
        window.simulate_click(more.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let restore = bounds(window, format!("version-menu-{}-restore", ids[0]));
        window.simulate_click(restore.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "one command was asked for");
        assert_eq!(asked[0].id, "version.restore");
        assert_eq!(asked[0].params, json!({"id": ids[0]}));
    }

    #[gpui::test]
    fn the_save_form_opens_and_submits(cx: &mut TestAppContext) {
        let (session, ids, _) = session_with_history();
        let model = VersionsModel::read(&session);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        let plus = bounds(window, "version-new");
        window.simulate_click(plus.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window.debug_bounds("version-form-name").is_some(),
            "the save form's title field"
        );
        assert!(
            window.debug_bounds("version-form-description").is_some(),
            "the save form's description field"
        );

        let submit = bounds(window, "version-form-submit");
        window.simulate_click(submit.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].id, "file.saveVersion");
        assert_eq!(asked[0].params, json!({"name": "", "description": ""}));
        // The engine numbers an untitled version; the panel sent what was typed.
        let _ = ids;
    }
}
