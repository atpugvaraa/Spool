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
