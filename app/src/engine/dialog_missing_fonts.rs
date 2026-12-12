//! The Missing fonts dialog: what to do with text whose font is not installed.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/missing_fonts.rs`. The dialog lists
//! the families a document names that this computer does not have, with the text
//! layers using each, the family its text is drawn in meanwhile, and where it can
//! be downloaded from. Each family can be replaced with an installed one
//! (`font.replace`, one undo step) or downloaded from the font store
//! (`font.download`). It also lists fonts installed in another version than the
//! file was saved with, which may wrap or space differently.
//!
//! # What this module owns
//!
//! 1. **The model.** [`MissingFontsModel`] is the listing for one document:
//!    the missing families (each already grouped by family by the engine, with
//!    its layer count), the other-version fonts, and whether the installed fonts
//!    are indexed yet. [`list`] builds it; [`MissingFontsModel::refresh`] follows
//!    the document in front.
//! 2. **The decisions and the commands.** [`decide_download`] and
//!    [`answer_consent`] decide what a Download click does; [`replace_params`],
//!    [`download_params`], [`replace_font`] and [`download_font`] are the engine's
//!    own command shapes.
//! 3. **The dialog.** [`missing_fonts_dialog`] draws the model.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/dialogs/missing_fonts.rs` is the specification,
//! and `crates/ui-egui/src/missing_fonts_tests.rs` and
//! `crates/ui-egui/src/dialogs/missing_fonts_replace_tests.rs` name the behaviour
//! it must keep: a family lists the layers that use it, Replace takes it off the
//! list in one undo step, the Replace menu offers installed fonts only, and a
//! family the font store has asks before any download.
//!
//! # The engine, not a second font database
//!
//! The missing families are the engine's own [`fonts::missing`], the other
//! versions its [`fonts::used`], the installed families the text crate's
//! `family_names`, and downloads its `downloads`. This module never indexes
//! fonts itself; it only says what the engine found.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::Session;
use figcraft_engine::fonts::{self, Download, FontMatch, Missing, UsedFont};
use gpui::{Context, FocusHandle};
use serde_json::{json, Value};

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// How many text layers use a missing family, in words.
///
/// figcraft's `trn("{n} text layers", n)`: its English one is the singular
/// "1 text layer", and a family only a text style or a variable names has no
/// layer at all.
pub fn layers_label(layers: usize) -> String {
    match layers {
        0 => "only in a text style or variable".to_owned(),
        1 => "1 text layer".to_owned(),
        n => format!("{n} text layers"),
    }
}

/// The families a missing family's text draws in meanwhile, as one line.
pub fn shown_in_label(shown_in: &[String]) -> String {
    format!("Shown in {}", shown_in.join(", "))
}

/// A download's progress, as its row says it.
pub fn download_progress(done: u64, total: u64) -> String {
    let percent = if total == 0 {
        0
    } else {
        done.saturating_mul(100) / total
    };
    format!("Downloading… {percent}%")
}

/// The line under a font installed in another version than the file was saved
/// with: the version (or face) the file recorded and the one here.
///
/// The field that differs is the one named: the versions, else the PostScript
/// names when the versions are the same.
pub fn other_version_line(u: &UsedFont) -> String {
    let here = u.here.as_ref();
    let here_version = here.and_then(|h| h.version.as_ref());
    let (saved, installed) = if u.recorded.version.as_ref() == here_version {
        (
            u.recorded.postscript.as_ref(),
            here.and_then(|h| h.postscript.as_ref()),
        )
    } else {
        (u.recorded.version.as_ref(), here_version)
    };
    let shown = |v: Option<&String>| {
        v.cloned()
            .unwrap_or_else(|| "an unknown version".to_owned())
    };
    format!(
        "Saved with {}; this computer has {}",
        shown(saved),
        shown(installed)
    )
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The Missing fonts listing for one document.
///
/// The families are the engine's own grouping: one entry per family, however it
/// is spelt, with the number of text layers using it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissingFontsModel {
    /// The document listed: the dialog goes when that document closes.
    pub uid: Option<u64>,
    /// The families the document names that aren't installed.
    pub families: Vec<Missing>,
    /// Fonts installed in another version than the file was saved with.
    pub other_versions: Vec<UsedFont>,
    /// Asked for before the installed fonts were indexed: the list comes once
    /// they are.
    pub indexing: bool,
    /// The document revision the list was read at: an edit or an undo since
    /// lists it again.
    revision: u64,
    /// The font layout generation it was read at: a font loaded or a stand-in
    /// set since lists it again, as what its text draws in can change with the
    /// document unchanged.
    fonts: u64,
}

impl MissingFontsModel {
    /// A listing that waits for the installed fonts to be indexed.
    pub fn waiting(uid: u64) -> Self {
        Self {
            uid: Some(uid),
            indexing: true,
            ..Self::default()
        }
    }

    /// Follow the file in front: list it again when the document changed (an
    /// edit, an undo), when the fonts did (one loaded, a stand-in set) or when
    /// another file is in front; wait for the fonts to be indexed; close when no
    /// document is open.
    ///
    /// Returns whether the dialog still has a document to list.
    pub fn refresh(&mut self, session: &Session) -> bool {
        let Some(uid) = self.uid else { return false };
        let active = session.ds().ok().map(|ds| ds.uid);
        if let Some(front) = active.filter(|front| *front != uid) {
            // The dialog is for the file in front.
            if let Some(next) = list(session, front) {
                *self = next;
            }
            return true;
        }
        let Some(ds) = session.docs.iter().find(|d| d.uid == uid) else {
            self.uid = None;
            return false;
        };
        if self.indexing
            || self.revision != ds.revision
            || self.fonts != figcraft_text::layout_generation()
        {
            if let Some(next) = list(session, uid) {
                *self = next;
            }
        }
        true
    }
}

/// The listing for the open document `uid`, or `None` when it is not open.
///
/// While the installed fonts are not indexed every installed family would count
/// as missing, so the listing waits ([`MissingFontsModel::waiting`]) instead.
pub fn list(session: &Session, uid: u64) -> Option<MissingFontsModel> {
    let ds = session.docs.iter().find(|d| d.uid == uid)?;
    if !figcraft_text::installed_fonts_known() {
        return Some(MissingFontsModel::waiting(uid));
    }
    Some(MissingFontsModel {
        uid: Some(uid),
        families: fonts::missing(&ds.doc),
        other_versions: fonts::used(&ds.doc)
            .into_iter()
            .filter(|u| u.matches() == FontMatch::OtherVersion)
            .collect(),
        indexing: false,
        revision: ds.revision,
        fonts: figcraft_text::layout_generation(),
    })
}

/// The listing for the file in front, if one is open.
pub fn list_front(session: &Session) -> Option<MissingFontsModel> {
    let uid = session.ds().ok()?.uid;
    list(session, uid)
}

// ═══════════════════════════════════════════════════════════════════════════
// The decisions
// ═══════════════════════════════════════════════════════════════════════════

/// The answer to the consent prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consent {
    /// Turn downloading on, and download the family.
    Allow,
    /// Leave downloading off.
    NotNow,
}

/// What a Download click decides: start now, or ask the user first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadDecision {
    /// Downloading is on: start it.
    Start,
    /// Downloading is off: ask the user to allow it.
    Ask,
}

/// Decide a Download (or Try again) click for `family`.
///
/// Downloading starts at once while it is on; while it is off the dialog asks
/// the user first, and remembers which family it asked for.
pub fn decide_download(state: &mut MissingFontsState, family: &str) -> DownloadDecision {
    if fonts::downloads_allowed() {
        DownloadDecision::Start
    } else {
        state.consent = Some(family.to_owned());
        DownloadDecision::Ask
    }
}

/// The user answered the consent prompt for `family`: Allow turns downloading
/// on (the only place that does) and starts it, Not now leaves it off.
pub fn answer_consent(
    session: &mut Session,
    family: &str,
    consent: Consent,
) -> std::result::Result<Option<Value>, String> {
    match consent {
        Consent::NotNow => Ok(None),
        Consent::Allow => {
            fonts::allow_downloads()?;
            download_font(session, family).map(Some)
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// The `text.missingFonts` params (none).
pub fn missing_fonts_params() -> Value {
    json!({})
}

/// The `text.usedFonts` params (none).
pub fn used_fonts_params() -> Value {
    json!({})
}

/// The `font.replace` params: every text layer, styled range and text style set
/// in `from` takes `to`, in one undo step.
pub fn replace_params(from: &str, to: &str) -> Value {
    json!({"from": {"family": from}, "to": {"family": to}})
}

/// The `font.download` params: install the family from the font store.
pub fn download_params(family: &str) -> Value {
    json!({"family": family})
}

/// Replace missing family `from` with installed family `to` in the file in
/// front (`font.replace`, one undo step).
pub fn replace_font(
    session: &mut Session,
    from: &str,
    to: &str,
) -> std::result::Result<Value, String> {
    session
        .execute("font.replace", &replace_params(from, to))
        .map_err(|error| error.to_string())
}

/// Download missing family `family` from the font store (`font.download`, on a
/// thread of its own).
pub fn download_font(
    session: &mut Session,
    family: &str,
) -> std::result::Result<Value, String> {
    session
        .execute("font.download", &download_params(family))
        .map_err(|error| error.to_string())
}

/// The download of `family` this process has, if any: running, installed or
/// failed.
pub fn download_of(family: &str) -> Option<Download> {
    fonts::downloads()
        .into_iter()
        .find(|(f, _)| f.eq_ignore_ascii_case(family))
        .map(|(_, download)| download)
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog's state
// ═══════════════════════════════════════════════════════════════════════════

/// The dialog's own state: the listing, and the presentation around it.
///
/// Presentation only: never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissingFontsState {
    /// What is listed.
    pub model: MissingFontsModel,
    /// The family whose Download asks the user to turn downloading on.
    pub consent: Option<String>,
    /// The family whose Replace menu is open.
    pub replacing: Option<String>,
    /// The text typed in the Replace menu's search field.
    pub search: String,
    /// Families picked from Replace before, newest first: the menu lists them
    /// first. Not persisted across runs.
    pub recent: Vec<String>,
    /// The keyboard focus of the Replace menu's search field, made once.
    search_focus: Option<FocusHandle>,
}

impl MissingFontsState {
    /// The state a dialog starts in, closed.
    pub fn new() -> Self {
        Self::default()
    }

    /// Open the dialog on the file in front.
    pub fn open(&mut self, session: &Session) -> bool {
        let Some(model) = list_front(session) else {
            return false;
        };
        *self = Self {
            model,
            ..Self::default()
        };
        true
    }

    /// Close the dialog, and the menus it had open.
    pub fn close(&mut self) {
        self.model = MissingFontsModel::default();
        self.consent = None;
        self.replacing = None;
        self.search.clear();
    }

    /// Whether the dialog is open.
    pub fn is_open(&self) -> bool {
        self.model.uid.is_some()
    }

    /// Remember a family picked from Replace, newest first, at most eight.
    pub fn remember(&mut self, family: &str) {
        self.recent.retain(|f| !f.eq_ignore_ascii_case(family));
        self.recent.insert(0, family.to_owned());
        self.recent.truncate(8);
    }
}

/// The shared state a surface holds for the dialog.
pub type MissingFontsHandle = Rc<RefCell<MissingFontsState>>;

/// The keyboard focus of the Replace menu's search field, made once.
///
/// A focus handle belongs to the window it was made in, so a new one on every
/// frame would lose the focus the user had.
pub fn search_focus<T: MissingFontsHost>(
    state: &MissingFontsHandle,
    cx: &mut Context<T>,
) -> Option<FocusHandle> {
    let mut state = state.borrow_mut();
    if state.search_focus.is_none() {
        state.search_focus = Some(cx.focus_handle());
    }
    state.search_focus.clone()
}

/// What a surface hosting the Missing fonts dialog must be able to do.
///
/// The dialog draws and runs commands; the surface owns the engine session and
/// the window around it.
pub trait MissingFontsHost: Sized + 'static {
    /// Close the dialog.
    fn close_missing_fonts(&mut self, cx: &mut Context<Self>);
    /// Show a short message over the canvas.
    fn toast_missing_fonts(&mut self, message: &str, cx: &mut Context<Self>);
}
