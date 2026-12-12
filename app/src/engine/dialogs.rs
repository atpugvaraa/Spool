//! The dialogs base: the registry, the shared card chrome and the dispatch.
//!
//! Ported from figcraft's `ui-egui/src/dialogs.rs`. Every dialog in the app is
//! one entry in [`Dialog`]; [`DialogRegistry`] says which are open, and
//! [`show`] draws the open one from the already-ported dialog modules
//! ([`crate::engine::dialog_find`], [`crate::engine::dialog_credits`],
//! [`crate::engine::dialog_export`], [`crate::engine::dialog_missing_fonts`],
//! [`crate::engine::dialog_batch_rename`], [`crate::engine::dialog_check_designs`]).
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
    AnyElement, App, ClickEvent, Context, Div, SharedString, Stateful, Window, div, px, rgb, rgba,
};

use crate::engine::dialog_batch_rename::{BatchRenameHandle, BatchRenameHost, batch_rename_dialog};
use crate::engine::dialog_check_designs::{
    CheckDesignsHandle, CheckDesignsHost, check_designs_dialog,
};
use crate::engine::dialog_credits::{CreditsHandle, CreditsHost, credits_dialog};
use crate::engine::dialog_export::{ExportHandle, ExportHost, export_dialog};
use crate::engine::dialog_find::{FindHandle, FindHost, find_dialog};
use crate::engine::dialog_missing_fonts::{
    MissingFontsHandle, MissingFontsHost, missing_fonts_dialog,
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
}

impl Dialog {
    /// Every dialog, in the order the reference's `show` draws them.
    pub const ALL: [Dialog; 6] = [
        Dialog::Find,
        Dialog::Credits,
        Dialog::Export,
        Dialog::MissingFonts,
        Dialog::BatchRename,
        Dialog::CheckDesigns,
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
                .text_color(rgb(theme::TEXT))
                .child(title.to_owned()),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-close")))
                .debug_selector(move || format!("{id}-close"))
                .text_sm()
                .text_color(rgb(theme::TEXT_MUTED))
                .cursor_pointer()
                .hover(|style| style.text_color(rgb(theme::TEXT)))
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
                .bg(rgb(theme::WINDOW))
                .border_1()
                .border_color(rgb(theme::BORDER))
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
    FindHost + CreditsHost + ExportHost + MissingFontsHost + BatchRenameHost + CheckDesignsHost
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
    };
    div()
        .id(SharedString::from(format!("dialog-open-{}", dialog.id())))
        .debug_selector(move || format!("dialog-open-{}", dialog.id()))
        .child(card)
        .into_any_element()
}
