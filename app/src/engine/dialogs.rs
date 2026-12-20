//! The dialogs base: the registry, the shared card chrome and the dispatch.
//!
//! Ported from figcraft's `ui-egui/src/dialogs.rs`. Every dialog in the app is
//! one entry in [`Dialog`]; [`DialogRegistry`] says which are open, and
//! [`show`] draws the open one from the already-ported dialog modules
//! ([`crate::engine::dialog_find`], [`crate::engine::dialog_credits`],
//! [`crate::engine::dialog_export`], [`crate::engine::dialog_missing_fonts`],
//! [`crate::engine::dialog_batch_rename`], [`crate::engine::dialog_check_designs`],
//! [`crate::engine::dialog_sampled_color`]).
//!
//! # What this module owns
//!
//! 1. **The registry.** [`Dialog`] names each ported dialog and its stable id;
//!    [`DialogRegistry`] holds the open ones, most recent first.
//! 2. **The chrome.** [`dialog_card`] is the modal furniture every dialog
//!    repeats: the scrim behind it, the title row with its close button, the
//!    card, and the footer row for the dialog's buttons.
//! 3. **The dispatch.** [`show`] draws the front-most open dialog from the
//!    module that owns it, so a surface mounts one call instead of one per
//!    dialog.
//!
//! # The reference
//!
//! figcraft keeps each dialog's state as a field of its `UiState` (`find`,
//! `batch_rename`, `missing_fonts`, `about`, `export_preview`, ...) and
//! `dialogs::show` draws each one that is set, in a fixed order. Here the same
//! set is one enum and one ordered list: the ids are the registry's keys, and
//! the order of the list is the order the dialogs were opened, so the last one
//! opened is the one on top.
//!
//! # Where this differs from figcraft, and why
//!
//! - **The registry is the open state, not a field per dialog.** figcraft's
//!   `UiState` grew one field per dialog, and `open()` had to list them all
//!   again. One enum means a new dialog is one variant, and `open()` cannot
//!   forget it.
//! - **The chrome is drawn, not egui's `Window`.** GPUI has no window widget,
//!   so the scrim, the title row and the footer are elements here, with the
//!   same padding and title row the reference's `window()` gives.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{
    div, px, rgb, rgba, AnyElement, App, ClickEvent, Context, Div, SharedString, Stateful, Window,
};

use crate::engine::dialog_batch_rename::{batch_rename_dialog, BatchRenameHandle, BatchRenameHost};
use crate::engine::dialog_branch::{branch_review_dialog, BranchHandle, BranchHost};
use crate::engine::dialog_check_designs::{
    check_designs_dialog, CheckDesignsHandle, CheckDesignsHost,
};
use crate::engine::dialog_color_profile::{
    color_profile_dialog, ColorProfileHandle, ColorProfileHost,
};
use crate::engine::dialog_credits::{credits_dialog, CreditsHandle, CreditsHost};
use crate::engine::dialog_export::{export_dialog, ExportHandle, ExportHost};
use crate::engine::dialog_find::{find_dialog, FindHandle, FindHost};
use crate::engine::dialog_import_report::{
    import_report_dialog, ImportReportHandle, ImportReportHost,
};
use crate::engine::dialog_menu_input::{menu_input_dialog, MenuInputHandle, MenuInputHost};
use crate::engine::dialog_missing_fonts::{
    missing_fonts_dialog, MissingFontsHandle, MissingFontsHost,
};
use crate::engine::dialog_preferences::{preferences_dialog, PreferencesHost};
use crate::engine::dialog_sampled_color::{
    sampled_color_dialog, SampledColorHandle, SampledColorHost,
};
use crate::engine::dialog_updates::{updates_dialog, UpdateState, UpdatesHost};
use crate::engine::dialog_version_compare::{
    version_compare_dialog, VersionCompareHandle, VersionCompareHost,
};
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The registry
// ═══════════════════════════════════════════════════════════════════════════

/// One of the app's dialogs: the registry's key and the module that draws it.
///
/// The ids are stable names, not labels: they are what a control channel, a
/// saved session or a test says to name a dialog, so they do not change with
/// its title.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dialog {
    /// Find and replace, drawn by [`crate::engine::dialog_find`].
    Find,
    /// About and credits, drawn by [`crate::engine::dialog_credits`].
    Credits,
    /// Export, drawn by [`crate::engine::dialog_export`].
    Export,
    /// Missing fonts, drawn by [`crate::engine::dialog_missing_fonts`].
    MissingFonts,
    /// Batch rename, drawn by [`crate::engine::dialog_batch_rename`].
    BatchRename,
    /// Check designs, drawn by [`crate::engine::dialog_check_designs`].
    CheckDesigns,
    /// Create from color, drawn by [`crate::engine::dialog_sampled_color`].
    SampledColor,
    /// A menu command's value, drawn by [`crate::engine::dialog_menu_input`].
    MenuInput,
    /// What an import or export left out, drawn by [`crate::engine::dialog_import_report`].
    ImportReport,
    /// A branch's review, drawn by [`crate::engine::dialog_branch`].
    BranchReview,
    /// Two versions compared, drawn by [`crate::engine::dialog_version_compare`].
    VersionCompare,
    /// The file's colour profile, drawn by [`crate::engine::dialog_color_profile`].
    ColorProfile,
    /// The app's own settings, drawn by [`crate::engine::dialog_preferences`].
    Preferences,
    /// Software updates, drawn by [`crate::engine::dialog_updates`].
    Updates,
}

impl Dialog {
    /// Every dialog, in the order the reference's `show` draws them.
    pub const ALL: [Dialog; 14] = [
        Dialog::Find,
        Dialog::Credits,
        Dialog::Export,
        Dialog::MissingFonts,
        Dialog::BatchRename,
        Dialog::CheckDesigns,
        Dialog::SampledColor,
        Dialog::MenuInput,
        Dialog::ImportReport,
        Dialog::BranchReview,
        Dialog::VersionCompare,
        Dialog::ColorProfile,
        Dialog::Preferences,
        Dialog::Updates,
    ];

    /// The dialog's stable id, for a registry key, a test or a control message.
    pub fn id(self) -> &'static str {
        match self {
            Dialog::Find => "find",
            Dialog::Credits => "credits",
            Dialog::Export => "export",
            Dialog::MissingFonts => "missing-fonts",
            Dialog::BatchRename => "batch-rename",
            Dialog::CheckDesigns => "check-designs",
            Dialog::SampledColor => "sampled-color",
            Dialog::MenuInput => "menu-input",
            Dialog::ImportReport => "import-report",
            Dialog::BranchReview => "branch-review",
            Dialog::VersionCompare => "version-compare",
            Dialog::ColorProfile => "color-profile",
            Dialog::Preferences => "preferences",
            Dialog::Updates => "updates",
        }
    }

    /// The dialog an id names, or `None` for an id no dialog has.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|dialog| dialog.id() == id)
    }

    /// The dialog's title, as its chrome shows it.
    pub fn title(self) -> &'static str {
        match self {
            Dialog::Find => "Find and replace",
            Dialog::Credits => "Credits",
            Dialog::Export => "Export",
            Dialog::MissingFonts => "Missing fonts",
            Dialog::BatchRename => "Batch rename",
            Dialog::CheckDesigns => "Check designs",
            Dialog::SampledColor => "Create from color",
            Dialog::MenuInput => "Menu input",
            Dialog::ImportReport => "Import report",
            Dialog::BranchReview => "Review and merge",
            Dialog::VersionCompare => "Compare versions",
            Dialog::ColorProfile => "Color profile",
            Dialog::Preferences => "Preferences",
            Dialog::Updates => "Software updates",
        }
    }
}

/// Which dialogs are open, and in which order they were opened.
///
/// The registry is the open state: a dialog's own module may hold more (the
/// Find query, the export settings), but whether it is on screen is here. The
/// last entry is the front-most, drawn by [`show`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialogRegistry {
    /// The open dialogs, oldest first, without duplicates.
    open: Vec<Dialog>,
}

impl DialogRegistry {
    /// No dialog open.
    pub fn new() -> Self {
        Self::default()
    }

    /// The open dialogs' names, oldest first, for `ui.inspect`.
    pub fn open_names(&self) -> Vec<String> {
        self.open
            .iter()
            .map(|dialog| format!("{dialog:?}"))
            .collect()
    }

    /// Whether `dialog` is open.
    pub fn is_open(&self, dialog: Dialog) -> bool {
        self.open.contains(&dialog)
    }

    /// Open `dialog`, bringing it to the front if it was already open.
    pub fn open(&mut self, dialog: Dialog) {
        self.open.retain(|open| *open != dialog);
        self.open.push(dialog);
    }

    /// Close `dialog`. Returns whether it was open.
    pub fn close(&mut self, dialog: Dialog) -> bool {
        let before = self.open.len();
        self.open.retain(|open| *open != dialog);
        self.open.len() != before
    }

    /// Open `dialog` if it is closed, close it if it is open.
    pub fn toggle(&mut self, dialog: Dialog) {
        if self.is_open(dialog) {
            self.close(dialog);
        } else {
            self.open(dialog);
        }
    }

    /// Close every dialog.
    pub fn close_all(&mut self) {
        self.open.clear();
    }

    /// Close the front-most dialog, as Escape does. Returns it.
    pub fn close_front(&mut self) -> Option<Dialog> {
        self.open.pop()
    }

    /// The dialog drawn on top: the one opened last.
    pub fn front(&self) -> Option<Dialog> {
        self.open.last().copied()
    }

    /// Whether any dialog is open.
    pub fn any_open(&self) -> bool {
        !self.open.is_empty()
    }

    /// The open dialogs, oldest first.
    pub fn open_dialogs(&self) -> impl Iterator<Item = Dialog> + '_ {
        self.open.iter().copied()
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The chrome
// ═══════════════════════════════════════════════════════════════════════════

/// A dialog card's padding on every side, in points.
pub const DIALOG_MARGIN: f32 = 20.0;

/// A dialog's title row height, in points.
pub const DIALOG_TITLE_HEIGHT: f32 = 36.0;

/// The gap between a dialog card and the app window's edges, in points.
pub const DIALOG_GAP: f32 = 16.0;

/// What a dialog needs around its body, top to bottom: its padding, its title
/// row and a gap to the app window's edges, in points.
pub const DIALOG_CHROME: f32 = 2.0 * DIALOG_MARGIN + DIALOG_TITLE_HEIGHT + 2.0 * DIALOG_GAP;

/// The shortest a dialog body is drawn, in points.
pub const DIALOG_BODY_MIN: f32 = 64.0;

/// The scrim's colour: black at 40 %, so the app shows through and the dialog
/// in front is what stays readable.
const SCRIM: u32 = 0x00000066;

/// The tallest a dialog's body is drawn in an app window `height` points tall;
/// the rest scrolls.
///
/// figcraft's `max_body_height`: the same subtraction of
/// [`DIALOG_CHROME`], never below [`DIALOG_BODY_MIN`], so a short window still
/// leaves the body usable and a tall dialog never grows past both edges.
pub fn max_body_height(height: f32) -> f32 {
    (height - DIALOG_CHROME).max(DIALOG_BODY_MIN)
}

/// The dim layer behind a modal dialog, covering the whole window.
pub fn dialog_scrim() -> Stateful<Div> {
    div()
        .id("dialog-scrim")
        .debug_selector(|| "dialog-scrim".to_owned())
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .size_full()
        .flex()
        .justify_center()
        .items_center()
        .bg(rgba(SCRIM))
}

/// A dialog's title row: the title, and the × that closes it.
pub fn dialog_title(
    id: &'static str,
    title: &str,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{id}-title")))
        .debug_selector(move || format!("{id}-title"))
        .flex()
        .items_center()
        .justify_between()
        .h(px(DIALOG_TITLE_HEIGHT))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(title.to_owned()),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-close")))
                .debug_selector(move || format!("{id}-close"))
                .text_sm()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                .child("×")
                .on_click(on_close),
        )
}

/// A dialog's footer row: its buttons, right-aligned.
pub fn dialog_footer(id: &'static str, buttons: impl IntoElement) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("{id}-footer")))
        .debug_selector(move || format!("{id}-footer"))
        .flex()
        .items_center()
        .justify_end()
        .gap_2()
        .pt(px(8.0))
        .child(buttons)
}

/// The modal chrome around a dialog's body: the scrim, the card, its title row
/// with the close button, and the footer row for the dialog's buttons.
///
/// The body scrolls once it outgrows the window; the title row and the footer
/// stay put. `id` is the selector prefix a test or a control message uses:
/// `{id}-card`, `{id}-title`, `{id}-close`, `{id}-footer`.
pub fn dialog_card(
    id: &'static str,
    title: &str,
    body: impl IntoElement,
    footer: impl IntoElement,
    on_close: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    dialog_scrim()
        .child(
            div()
                .id(SharedString::from(format!("{id}-card")))
                .debug_selector(move || format!("{id}-card"))
                .max_w(px(560.0))
                .flex()
                .flex_col()
                .p(px(DIALOG_MARGIN))
                .rounded_lg()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .child(dialog_title(id, title, on_close))
                .child(
                    div()
                        .id(SharedString::from(format!("{id}-body")))
                        .debug_selector(move || format!("{id}-body"))
                        .flex_1()
                        .min_h(px(0.0))
                        .overflow_y_scroll()
                        .child(body),
                )
                .child(dialog_footer(id, footer)),
        )
        .into_any_element()
}

// ═══════════════════════════════════════════════════════════════════════════
// The dispatch
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface showing dialogs must provide: the host behaviour each
/// ported dialog asks of it, and the state handle each one draws.
///
/// The six host traits are already each dialog's own contract; combining them
/// is what lets [`show`] draw any of them from one call. A surface that only
/// mounts some of the dialogs still implements the rest as one-line methods:
/// the dispatch is the one place that knows every dialog.
pub trait DialogsHost:
    FindHost
    + CreditsHost
    + ExportHost
    + MissingFontsHost
    + BatchRenameHost
    + CheckDesignsHost
    + SampledColorHost
    + MenuInputHost
    + ImportReportHost
    + BranchHost
    + VersionCompareHost
    + ColorProfileHost
    + PreferencesHost
    + UpdatesHost
{
    /// The engine session the dialogs read and act on.
    fn session(&self) -> &Rc<RefCell<Session>>;
    /// Find and replace's state.
    fn find(&self) -> &FindHandle;
    /// About and credits' state.
    fn credits(&self) -> &CreditsHandle;
    /// Export's state.
    fn export(&self) -> &ExportHandle;
    /// Missing fonts' state.
    fn missing_fonts(&self) -> &MissingFontsHandle;
    /// Batch rename's state.
    fn batch_rename(&self) -> &BatchRenameHandle;
    /// Check designs' state.
    fn check_designs(&self) -> &CheckDesignsHandle;
    /// Create from color's state.
    fn sampled_color(&self) -> &SampledColorHandle;
    /// Menu input's state.
    fn menu_input(&self) -> &MenuInputHandle;
    /// Import report's state.
    fn import_report(&self) -> &ImportReportHandle;
    /// The branch review's state.
    fn branch_review(&self) -> &BranchHandle;
    /// The version comparison's state.
    fn version_compare(&self) -> &VersionCompareHandle;
    /// The colour profile dialog's state.
    fn color_profile(&self) -> &ColorProfileHandle;
}

/// Draw the front-most open dialog, from the module that owns it.
///
/// figcraft's `dialogs::show`, one at a time: the registry says what is open
/// and in what order, and each variant names the ported module that draws it.
/// The wrapper's selector is `dialog-open-{id}`, so a test can see which one
/// was drawn without knowing the dialog's internals.
pub fn show<T: DialogsHost>(
    registry: &DialogRegistry,
    host: &mut T,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(dialog) = registry.front() else {
        return div().into_any_element();
    };
    let card = match dialog {
        Dialog::Find => find_dialog(host.find(), host.session(), cx),
        Dialog::Credits => credits_dialog(host.credits(), window, cx),
        Dialog::Export => export_dialog(host.export(), host.session(), cx),
        Dialog::MissingFonts => missing_fonts_dialog(host.missing_fonts(), host.session(), cx),
        Dialog::BatchRename => batch_rename_dialog(host.batch_rename(), host.session(), cx),
        Dialog::CheckDesigns => check_designs_dialog(host.check_designs(), host.session(), cx),
        Dialog::SampledColor => {
            sampled_color_dialog(host.sampled_color(), host.session(), window, cx)
        }
        Dialog::MenuInput => menu_input_dialog(host.menu_input(), host.session(), window, cx),
        Dialog::ImportReport => import_report_dialog(host.import_report(), cx),
        Dialog::BranchReview => branch_review_dialog(host.branch_review(), cx),
        Dialog::VersionCompare => version_compare_dialog(host.version_compare(), cx),
        Dialog::ColorProfile => color_profile_dialog(host.color_profile(), host.session(), cx),
        Dialog::Preferences => preferences_dialog(cx),
        // No updating backend is built yet: the window shows that state.
        Dialog::Updates => updates_dialog(&UpdateState::Unavailable, cx),
    };
    div()
        .id(SharedString::from(format!("dialog-open-{}", dialog.id())))
        .debug_selector(move || format!("dialog-open-{}", dialog.id()))
        .child(card)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::color::ColorProfile;
    use figcraft_doc::NodeId;
    use gpui::{point, size, Entity, Render, TestAppContext, VisualTestContext};
    use serde_json::Value;

    use crate::engine::dialog_batch_rename::BatchRenameState;
    use crate::engine::dialog_branch::ReviewView;
    use crate::engine::dialog_check_designs::Shown;
    use crate::engine::dialog_color_profile::ColorProfileState;
    use crate::engine::dialog_credits::CreditsState;
    use crate::engine::dialog_export::{ExportDialogModel, ExportDialogState, ExportRequest};
    use crate::engine::dialog_find::FindState;
    use crate::engine::dialog_import_report::Report;
    use crate::engine::dialog_menu_input::{MenuInput, MenuInputState};
    use crate::engine::dialog_missing_fonts::MissingFontsState;
    use crate::engine::dialog_sampled_color::{SampledColor, SampledColorState};
    use crate::engine::dialog_version_compare::CompareView;

    // ── The registry ────────────────────────────────────────────────────────

    #[test]
    fn every_dialog_id_round_trips_and_names_one_dialog() {
        let mut ids = Vec::new();
        for dialog in Dialog::ALL {
            assert_eq!(
                Dialog::from_id(dialog.id()),
                Some(dialog),
                "{} parses back",
                dialog.id()
            );
            ids.push(dialog.id());
        }
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), Dialog::ALL.len(), "no two dialogs share an id");
        assert_eq!(
            Dialog::from_id("font-sizes"),
            None,
            "an unknown id names none"
        );
    }

    #[test]
    fn the_registry_keeps_each_dialog_once_and_the_last_opened_on_top() {
        let mut registry = DialogRegistry::new();
        assert!(!registry.any_open());
        assert_eq!(registry.front(), None);

        registry.open(Dialog::Find);
        registry.open(Dialog::Credits);
        registry.open(Dialog::Find);
        assert_eq!(
            registry.open_dialogs().collect::<Vec<_>>(),
            vec![Dialog::Credits, Dialog::Find],
            "opening again moves it to the front, it does not duplicate it"
        );
        assert_eq!(registry.front(), Some(Dialog::Find));

        assert_eq!(registry.close_front(), Some(Dialog::Find));
        assert_eq!(registry.front(), Some(Dialog::Credits));
        assert!(registry.close(Dialog::Credits), "it was open");
        assert!(!registry.close(Dialog::Credits), "it is not open twice");
        assert!(!registry.any_open());

        registry.toggle(Dialog::Export);
        assert!(registry.is_open(Dialog::Export));
        registry.toggle(Dialog::Export);
        assert!(!registry.is_open(Dialog::Export));

        registry.open(Dialog::BatchRename);
        registry.open(Dialog::CheckDesigns);
        registry.close_all();
        assert!(!registry.any_open());
    }

    // ── The chrome ──────────────────────────────────────────────────────────

    #[test]
    fn a_short_window_keeps_a_usable_body_and_a_tall_one_gets_the_rest() {
        assert_eq!(
            max_body_height(900.0),
            900.0 - DIALOG_CHROME,
            "a tall window leaves the body everything but the chrome"
        );
        assert_eq!(
            max_body_height(0.0),
            DIALOG_BODY_MIN,
            "a window shorter than the chrome still leaves the minimum"
        );
        assert_eq!(
            max_body_height(DIALOG_CHROME + 10.0),
            10.0_f32.max(DIALOG_BODY_MIN)
        );
    }

    /// A surface that draws the chrome and nothing else.
    struct Chrome;

    impl Render for Chrome {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            dialog_card(
                "chrome",
                "Chrome",
                div().child("body"),
                div().child("footer button"),
                cx.listener(|_, _, _, _| {}),
            )
        }
    }

    #[gpui::test]
    fn the_chrome_draws_the_scrim_title_close_body_and_footer(cx: &mut TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Chrome);
        draw(&root, window);
        for selector in [
            "dialog-scrim",
            "chrome-card",
            "chrome-title",
            "chrome-close",
            "chrome-body",
            "chrome-footer",
        ] {
            bounds(window, selector);
        }
    }

    // ── The dispatch ────────────────────────────────────────────────────────

    /// A surface that holds every ported dialog's state, so the dispatch can
    /// draw any of them.
    struct Surface {
        registry: DialogRegistry,
        session: Rc<RefCell<Session>>,
        find: FindHandle,
        credits: CreditsHandle,
        export: ExportHandle,
        missing_fonts: MissingFontsHandle,
        batch_rename: BatchRenameHandle,
        check_designs: CheckDesignsHandle,
        sampled_color: SampledColorHandle,
        menu_input: MenuInputHandle,
        import_report: ImportReportHandle,
        branch_review: BranchHandle,
        version_compare: VersionCompareHandle,
        color_profile: ColorProfileHandle,
    }

    impl Surface {
        fn new() -> Self {
            let session = Session::new();
            let export = {
                let doc = session.doc().expect("a document");
                let page = session.page().expect("a page");
                ExportDialogState::new(ExportDialogModel::from_document(doc, page, &[]))
            };
            Self {
                registry: DialogRegistry::new(),
                session: Rc::new(RefCell::new(session)),
                find: Rc::new(RefCell::new(FindState::default())),
                credits: Rc::new(RefCell::new(CreditsState::default())),
                export: Rc::new(RefCell::new(export)),
                missing_fonts: Rc::new(RefCell::new(MissingFontsState::default())),
                batch_rename: Rc::new(RefCell::new(BatchRenameState::default())),
                check_designs: Rc::new(RefCell::new(Shown::default())),
                sampled_color: Rc::new(RefCell::new(SampledColorState::new(SampledColor {
                    uid: 0,
                    color: "#FF0000".to_owned(),
                    variable: false,
                    name: "Color 1".to_owned(),
                    collection: None,
                }))),
                menu_input: Rc::new(RefCell::new(MenuInputState::new(MenuInput::Link(
                    String::new(),
                )))),
                import_report: Rc::new(RefCell::new(Some(
                    Report::from_export("a.fig", &serde_json::json!({"warnings": ["x"]}))
                        .expect("a report"),
                ))),
                branch_review: Rc::new(RefCell::new(ReviewView::new(1, "b1".to_owned()))),
                version_compare: Rc::new(RefCell::new(CompareView::new(None, None))),
                color_profile: Rc::new(RefCell::new(ColorProfileState::new(ColorProfile::Srgb))),
            }
        }
    }

    impl FindHost for Surface {
        fn close_find(&mut self, _cx: &mut Context<Self>) {}
        fn toast_find(&mut self, _message: &str, _cx: &mut Context<Self>) {}
    }

    impl CreditsHost for Surface {
        fn close_credits(&mut self, _cx: &mut Context<Self>) {}
    }

    impl ExportHost for Surface {
        fn run_export(&mut self, _request: ExportRequest, _cx: &mut Context<Self>) {}
        fn close_export(&mut self, _cx: &mut Context<Self>) {}
    }

    impl MissingFontsHost for Surface {
        fn close_missing_fonts(&mut self, _cx: &mut Context<Self>) {}
        fn toast_missing_fonts(&mut self, _message: &str, _cx: &mut Context<Self>) {}
    }

    impl BatchRenameHost for Surface {
        fn close_batch_rename(&mut self, _cx: &mut Context<Self>) {}
        fn run_batch_rename(&mut self, _params: Value, _cx: &mut Context<Self>) {}
    }

    impl ColorProfileHost for Surface {
        fn close_color_profile(&mut self, _cx: &mut Context<Self>) {}
    }

    impl crate::engine::dialog_preferences::PreferencesHost for Surface {
        fn close_preferences(&mut self, _cx: &mut Context<Self>) {}

        fn open_updates(&mut self, _cx: &mut Context<Self>) {}
    }

    impl crate::engine::dialog_updates::UpdatesHost for Surface {
        fn close_updates(&mut self, _cx: &mut Context<Self>) {}
    }

    impl VersionCompareHost for Surface {
        fn close_version_compare(&mut self, _cx: &mut Context<Self>) {}
    }

    impl BranchHost for Surface {
        fn close_branch_review(&mut self, _cx: &mut Context<Self>) {}

        fn open_branch_review(&mut self, _cx: &mut Context<Self>) {}

        fn run_branch(
            &mut self,
            _command: &'static str,
            _params: Value,
            _cx: &mut Context<Self>,
        ) -> bool {
            false
        }
    }

    impl ImportReportHost for Surface {
        fn close_import_report(&mut self, _cx: &mut Context<Self>) {}
    }

    impl MenuInputHost for Surface {
        fn close_menu_input(&mut self, _cx: &mut Context<Self>) {}

        fn run_menu_input(
            &mut self,
            _command: &'static str,
            _params: Value,
            _cx: &mut Context<Self>,
        ) {
        }
    }

    impl SampledColorHost for Surface {
        fn close_sampled_color(&mut self, _cx: &mut Context<Self>) {}

        fn run_sampled_color(
            &mut self,
            _command: &'static str,
            _params: Value,
            _cx: &mut Context<Self>,
        ) -> bool {
            true
        }
    }

    impl CheckDesignsHost for Surface {
        fn close_check_designs(&mut self, _cx: &mut Context<Self>) {}
        fn toast_check_designs(&mut self, _message: &str, _cx: &mut Context<Self>) {}
        fn reveal_layer(&mut self, _layer: NodeId, _cx: &mut Context<Self>) {}
    }

    impl DialogsHost for Surface {
        fn session(&self) -> &Rc<RefCell<Session>> {
            &self.session
        }
        fn find(&self) -> &FindHandle {
            &self.find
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
        fn import_report(&self) -> &ImportReportHandle {
            &self.import_report
        }
        fn branch_review(&self) -> &BranchHandle {
            &self.branch_review
        }
        fn version_compare(&self) -> &VersionCompareHandle {
            &self.version_compare
        }
        fn color_profile(&self) -> &ColorProfileHandle {
            &self.color_profile
        }
    }

    impl Render for Surface {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // The registry moves out for the call so the host can be borrowed
            // mutably, and goes back before the element is returned.
            let registry = std::mem::take(&mut self.registry);
            let drawn = show(&registry, self, window, cx);
            self.registry = registry;
            drawn
        }
    }

    /// The selector [`show`] gives the wrapper of `dialog`.
    fn drawn(dialog: Dialog) -> &'static str {
        match dialog {
            Dialog::Find => "dialog-open-find",
            Dialog::Credits => "dialog-open-credits",
            Dialog::Export => "dialog-open-export",
            Dialog::MissingFonts => "dialog-open-missing-fonts",
            Dialog::BatchRename => "dialog-open-batch-rename",
            Dialog::CheckDesigns => "dialog-open-check-designs",
            Dialog::SampledColor => "dialog-open-sampled-color",
            Dialog::MenuInput => "dialog-open-menu-input",
            Dialog::ImportReport => "dialog-open-import-report",
            Dialog::BranchReview => "dialog-open-branch-review",
            Dialog::VersionCompare => "dialog-open-version-compare",
            Dialog::ColorProfile => "dialog-open-color-profile",
            Dialog::Preferences => "dialog-open-preferences",
            Dialog::Updates => "dialog-open-updates",
        }
    }

    #[gpui::test]
    fn the_open_dialog_is_the_one_drawn(cx: &mut TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Surface::new());
        for dialog in Dialog::ALL {
            window.update(|_, cx| {
                root.update(cx, |surface, _| {
                    surface.registry = DialogRegistry::new();
                    surface.registry.open(dialog);
                });
            });
            draw(&root, window);
            bounds(window, drawn(dialog));
            for other in Dialog::ALL {
                if other != dialog {
                    assert!(
                        window.debug_bounds(drawn(other)).is_none(),
                        "{} is open, so {} is not drawn",
                        dialog.id(),
                        other.id()
                    );
                }
            }
        }
    }

    #[gpui::test]
    fn no_open_dialog_draws_nothing(cx: &mut TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Surface::new());
        draw(&root, window);
        for dialog in Dialog::ALL {
            assert!(
                window.debug_bounds(drawn(dialog)).is_none(),
                "{} is closed",
                dialog.id()
            );
        }
    }

    // ── The harness ─────────────────────────────────────────────────────────

    fn draw<T: Render + 'static>(root: &Entity<T>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(900.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dialogs base draws {selector}"))
    }
}
