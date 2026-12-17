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

use figcraft_engine::fonts::{self, Download, FontMatch, Missing, UsedFont};
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, FocusHandle, SharedString, Stateful};
use serde_json::{json, Value};

use crate::theme;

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
pub fn download_font(session: &mut Session, family: &str) -> std::result::Result<Value, String> {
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
    /// The installed family picked in the open Replace menu, before Replace.
    pub picked: Option<String>,
    /// Families dismissed with Ignore: not listed again until the dialog
    /// reopens.
    pub ignored: Vec<String>,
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
        self.picked = None;
        self.ignored.clear();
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

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// The installed families the Replace menu offers for `search`.
///
/// figcraft's rule: the menu offers installed fonts only, and families picked
/// before come first. A family that is missing in this document is never
/// offered, however the two spell it.
pub fn replacement_candidates(
    installed: &[String],
    missing: &[Missing],
    recent: &[String],
    search: &str,
) -> Vec<String> {
    let search = search.trim().to_lowercase();
    let usable = |family: &str| {
        family.to_lowercase().contains(&search)
            && !missing
                .iter()
                .any(|m| m.family.eq_ignore_ascii_case(family))
    };
    let mut out: Vec<String> = Vec::new();
    for family in recent {
        if let Some(name) = installed.iter().find(|i| i.eq_ignore_ascii_case(family)) {
            if usable(name) && !out.iter().any(|o| o.eq_ignore_ascii_case(name)) {
                out.push(name.clone());
            }
        }
    }
    for family in installed {
        if usable(family) && !out.iter().any(|o| o.eq_ignore_ascii_case(family)) {
            out.push(family.clone());
        }
    }
    out
}

/// One line of small text.
fn line(text: impl Into<String>, color: u32) -> Div {
    div().text_xs().text_color(rgb(color)).child(text.into())
}

/// One small text button: quiet until hovered.
fn button<T: MissingFontsHost>(
    id: SharedString,
    label: &str,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let debug = id.clone();
    div()
        .id(id)
        .debug_selector(move || debug.to_string())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .bg(rgb(theme::tokens_now().field))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label.to_owned())
        .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)))
}

/// The Replace menu's search field: what is typed, or its hint, and the keys
/// it takes.
fn search_field<T: MissingFontsHost>(
    focus: Option<&FocusHandle>,
    text: &str,
    on_key: impl Fn(&mut T, &str, Option<&str>, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let empty = text.is_empty();
    let mut field = div()
        .id("missing-fonts-search")
        .debug_selector(|| "missing-fonts-search".to_owned())
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .child(if empty {
            "Search installed fonts".to_owned()
        } else {
            text.to_owned()
        });
    if let Some(focus) = focus {
        field = field.track_focus(focus);
        field = field.on_key_down(cx.listener(
            move |host, event: &gpui::KeyDownEvent, _window, cx| {
                let key = event.keystroke.key.as_str();
                let typed =
                    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                        None
                    } else {
                        // The character the key produced, when the platform says
                        // which one it was; a one-character key name is itself.
                        event.keystroke.key_char.clone().or_else(|| {
                            if key.chars().count() == 1 {
                                Some(key.to_owned())
                            } else {
                                None
                            }
                        })
                    };
                on_key(host, key, typed.as_deref(), cx);
            },
        ));
    }
    field
}

/// List the document again after a command changed it.
fn refresh_model(state: &MissingFontsHandle, session: &Rc<RefCell<Session>>) {
    let mut state = state.borrow_mut();
    let session = session.borrow();
    let _ = state.model.refresh(&session);
}

/// A Download (or Try again) click: start the download, or ask to turn
/// downloading on first.
fn run_download<T: MissingFontsHost>(
    host: &mut T,
    state: &MissingFontsHandle,
    session: &Rc<RefCell<Session>>,
    family: &str,
    cx: &mut Context<T>,
) {
    let decision = {
        let mut state = state.borrow_mut();
        decide_download(&mut state, family)
    };
    if decision == DownloadDecision::Ask {
        cx.notify();
        return;
    }
    match download_font(&mut session.borrow_mut(), family) {
        Ok(_) => host.toast_missing_fonts(&format!("Downloading {family}…"), cx),
        Err(error) => host.toast_missing_fonts(&error, cx),
    }
    refresh_model(state, session);
    cx.notify();
}

/// The answer to the consent prompt: Allow turns downloading on and starts it,
/// Not now leaves it off.
fn answer<T: MissingFontsHost>(
    host: &mut T,
    state: &MissingFontsHandle,
    session: &Rc<RefCell<Session>>,
    family: &str,
    consent: Consent,
    cx: &mut Context<T>,
) {
    state.borrow_mut().consent = None;
    match answer_consent(&mut session.borrow_mut(), family, consent) {
        Ok(_) if consent == Consent::Allow => {
            refresh_model(state, session);
            host.toast_missing_fonts(&format!("Downloading {family}…"), cx);
        }
        Ok(_) => {}
        Err(error) => host.toast_missing_fonts(&error, cx),
    }
    cx.notify();
}

/// Replace `from` with `to`, close the menu, and list the document again.
fn run_replace<T: MissingFontsHost>(
    host: &mut T,
    state: &MissingFontsHandle,
    session: &Rc<RefCell<Session>>,
    from: &str,
    to: &str,
    cx: &mut Context<T>,
) {
    match replace_font(&mut session.borrow_mut(), from, to) {
        Ok(_) => {
            {
                let mut state = state.borrow_mut();
                state.remember(to);
                state.replacing = None;
                state.picked = None;
                state.search.clear();
            }
            refresh_model(state, session);
            host.toast_missing_fonts(&format!("Replaced {from} with {to}"), cx);
        }
        Err(error) => host.toast_missing_fonts(&error, cx),
    }
    cx.notify();
}

/// Dismiss `family` for this dialog session: close its menu and stop listing
/// it.
fn ignore_family(state: &MissingFontsHandle, family: &str) {
    let mut state = state.borrow_mut();
    state.replacing = None;
    state.picked = None;
    state.search.clear();
    if !state.ignored.iter().any(|f| f.eq_ignore_ascii_case(family)) {
        state.ignored.push(family.to_owned());
    }
}

/// The Missing fonts dialog: each family the document names that is not
/// installed, with the text layers using it, what its text draws in meanwhile,
/// where it downloads from, a Download or Try again button, and a Replace menu
/// of installed families; then the fonts installed in another version than the
/// file recorded.
///
/// figcraft's Missing fonts window: a family lists the layers that use it,
/// Replace takes it off the list in one undo step, the Replace menu offers
/// installed fonts only, and a family the font store has asks before any
/// download.
pub fn missing_fonts_dialog<T: MissingFontsHost>(
    state: &MissingFontsHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // Follow the document in front: another file, an edit, an undo or a font
    // loaded lists it again; no document at all closes the dialog.
    let alive = {
        let mut state = state.borrow_mut();
        let session = session.borrow();
        state.model.refresh(&session)
    };
    if !alive {
        state.borrow_mut().close();
        return div().into_any_element();
    }
    let focus = search_focus(state, cx);
    let (families, other_versions, indexing, consent, replacing, search, picked, recent, ignored) = {
        let state = state.borrow();
        (
            state.model.families.clone(),
            state.model.other_versions.clone(),
            state.model.indexing,
            state.consent.clone(),
            state.replacing.clone(),
            state.search.clone(),
            state.picked.clone(),
            state.recent.clone(),
            state.ignored.clone(),
        )
    };
    let visible: Vec<Missing> = families
        .iter()
        .filter(|m| !ignored.iter().any(|f| f.eq_ignore_ascii_case(&m.family)))
        .cloned()
        .collect();

    let mut card = div()
        .id("missing-fonts-dialog")
        .debug_selector(|| "missing-fonts-dialog".to_owned())
        .absolute()
        .left(px(260.0))
        .top(px(120.0))
        .w(px(320.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Missing fonts"),
            )
            .child(
                div()
                    .id("missing-fonts-close")
                    .debug_selector(|| "missing-fonts-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                    .child("×")
                    .on_click(cx.listener(|host, _, _, cx| host.close_missing_fonts(cx))),
            ),
    );
    if indexing {
        card = card.child(line(
            "Looking for installed fonts…",
            theme::tokens_now().text_secondary,
        ));
    }
    if let Some(family) = consent {
        let allow = family.clone();
        let not_now = family.clone();
        let allow_state = Rc::clone(state);
        let allow_session = Rc::clone(session);
        let not_now_state = Rc::clone(state);
        let not_now_session = Rc::clone(session);
        card = card.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .p(px(6.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().field))
                .child(line(
                    format!("Download {family}?"),
                    theme::tokens_now().text,
                ))
                .child(line(
                    "Downloading fonts is off. Allow Spool to download fonts from the font store?",
                    theme::tokens_now().text_secondary,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(button(
                            "missing-fonts-allow".into(),
                            "Allow",
                            move |host: &mut T, cx: &mut Context<T>| {
                                answer(
                                    host,
                                    &allow_state,
                                    &allow_session,
                                    &allow,
                                    Consent::Allow,
                                    cx,
                                )
                            },
                            cx,
                        ))
                        .child(button(
                            "missing-fonts-not-now".into(),
                            "Not now",
                            move |host: &mut T, cx: &mut Context<T>| {
                                answer(
                                    host,
                                    &not_now_state,
                                    &not_now_session,
                                    &not_now,
                                    Consent::NotNow,
                                    cx,
                                )
                            },
                            cx,
                        )),
                ),
        );
    }
    for (k, missing) in visible.iter().enumerate() {
        let family = missing.family.clone();
        let is_replacing = replacing
            .as_deref()
            .is_some_and(|f| f.eq_ignore_ascii_case(&family));
        let mut row = div()
            .id(SharedString::from(format!("missing-fonts-family-{k}")))
            .debug_selector(move || format!("missing-fonts-family-{k}"))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(6.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().field))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(line(family.clone(), theme::tokens_now().text))
                    .child(line(
                        layers_label(missing.layers),
                        theme::tokens_now().text_tertiary,
                    )),
            );
        if !missing.shown_in.is_empty() {
            row = row.child(line(
                shown_in_label(&missing.shown_in),
                theme::tokens_now().text_secondary,
            ));
        }
        if let Some(source) = &missing.source {
            row = row.child(line(
                format!("Available from {source}"),
                theme::tokens_now().text_tertiary,
            ));
        }
        match download_of(&family) {
            Some(Download::Running { done, total }) => {
                row = row.child(line(
                    download_progress(done, total),
                    theme::tokens_now().text_secondary,
                ));
            }
            Some(Download::Installed) => {
                row = row.child(line("Installed", theme::tokens_now().text_secondary));
            }
            Some(Download::Failed(why)) => {
                row = row.child(line(
                    format!("Download failed: {why}"),
                    theme::tokens_now().text,
                ));
                let state = Rc::clone(state);
                let session = Rc::clone(session);
                let family = family.clone();
                row = row.child(button(
                    SharedString::from(format!("missing-fonts-retry-{k}")),
                    "Try again",
                    move |host: &mut T, cx: &mut Context<T>| {
                        run_download(host, &state, &session, &family, cx)
                    },
                    cx,
                ));
            }
            None => {
                if missing.source.is_some() {
                    let state = Rc::clone(state);
                    let session = Rc::clone(session);
                    let family = family.clone();
                    row = row.child(button(
                        SharedString::from(format!("missing-fonts-download-{k}")),
                        "Download",
                        move |host: &mut T, cx: &mut Context<T>| {
                            run_download(host, &state, &session, &family, cx)
                        },
                        cx,
                    ));
                }
            }
        }
        let toggle_state = Rc::clone(state);
        let toggle_family = family.clone();
        row = row.child(button(
            SharedString::from(format!("missing-fonts-replace-{k}")),
            if is_replacing { "Close" } else { "Replace…" },
            move |_host: &mut T, cx: &mut Context<T>| {
                let mut state = toggle_state.borrow_mut();
                if state
                    .replacing
                    .as_deref()
                    .is_some_and(|f| f.eq_ignore_ascii_case(&toggle_family))
                {
                    state.replacing = None;
                } else {
                    state.replacing = Some(toggle_family.clone());
                    state.search.clear();
                    state.picked = None;
                }
                cx.notify();
            },
            cx,
        ));
        if is_replacing {
            let installed = figcraft_text::family_names();
            let candidates = replacement_candidates(&installed, &visible, &recent, &search);
            let search_key = {
                let state = Rc::clone(state);
                let session = Rc::clone(session);
                move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| match key {
                    "escape" => {
                        let mut state = state.borrow_mut();
                        state.replacing = None;
                        state.picked = None;
                        state.search.clear();
                        cx.notify();
                    }
                    "enter" => {
                        let (from, to) = {
                            let state = state.borrow();
                            (state.replacing.clone(), state.picked.clone())
                        };
                        if let (Some(from), Some(to)) = (from, to) {
                            run_replace(host, &state, &session, &from, &to, cx);
                        }
                    }
                    "backspace" => {
                        state.borrow_mut().search.pop();
                        cx.notify();
                    }
                    _ => {
                        if let Some(typed) = typed.filter(|t| t.chars().count() == 1) {
                            state.borrow_mut().search.push_str(typed);
                            cx.notify();
                        }
                    }
                }
            };
            row = row.child(search_field(focus.as_ref(), &search, search_key, cx));
            let mut menu = div()
                .id(SharedString::from(format!("missing-fonts-menu-{k}")))
                .debug_selector(move || format!("missing-fonts-menu-{k}"))
                .flex()
                .flex_col()
                .gap(px(1.0))
                .max_h(px(140.0))
                .overflow_y_scroll()
                .p(px(4.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT));
            for (j, candidate) in candidates.iter().enumerate() {
                let chosen = picked
                    .as_deref()
                    .is_some_and(|p| p.eq_ignore_ascii_case(candidate));
                let pick_state = Rc::clone(state);
                let pick_family = candidate.clone();
                let label = if chosen {
                    format!("✓ {candidate}")
                } else {
                    candidate.clone()
                };
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!(
                            "missing-fonts-candidate-{k}-{j}"
                        )))
                        .debug_selector(move || format!("missing-fonts-candidate-{k}-{j}"))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .text_xs()
                        .text_color(rgb(if chosen {
                            theme::tokens_now().text
                        } else {
                            theme::tokens_now().text_secondary
                        }))
                        .when(chosen, |row| row.bg(rgb(theme::tokens_now().selected_row)))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .child(label)
                        .on_click(cx.listener(move |_host, _, _, cx| {
                            pick_state.borrow_mut().picked = Some(pick_family.clone());
                            cx.notify();
                        })),
                );
            }
            row = row.child(menu);
            let mut footer = div().flex().items_center().gap_1();
            if let Some(to) = picked.clone() {
                let apply_state = Rc::clone(state);
                let apply_session = Rc::clone(session);
                let from = family.clone();
                footer = footer.child(button(
                    SharedString::from(format!("missing-fonts-apply-{k}")),
                    "Replace",
                    move |host: &mut T, cx: &mut Context<T>| {
                        run_replace(host, &apply_state, &apply_session, &from, &to, cx)
                    },
                    cx,
                ));
            }
            let ignore_state = Rc::clone(state);
            let ignore_name = family.clone();
            footer = footer.child(button(
                SharedString::from(format!("missing-fonts-ignore-{k}")),
                "Ignore",
                move |_host: &mut T, cx: &mut Context<T>| {
                    ignore_family(&ignore_state, &ignore_name);
                    cx.notify();
                },
                cx,
            ));
            row = row.child(footer);
        }
        card = card.child(row);
    }
    if !other_versions.is_empty() {
        card = card.child(line(
            "Installed, but another version than the file recorded",
            theme::tokens_now().text_secondary,
        ));
        for (k, used) in other_versions.iter().enumerate() {
            card = card.child(
                div()
                    .id(SharedString::from(format!("missing-fonts-other-{k}")))
                    .debug_selector(move || format!("missing-fonts-other-{k}"))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .p(px(4.0))
                    .rounded_sm()
                    .bg(rgb(theme::tokens_now().field))
                    .child(line(
                        format!("{} {}", used.recorded.family, used.recorded.style),
                        theme::tokens_now().text,
                    ))
                    .child(line(
                        other_version_line(used),
                        theme::tokens_now().text_secondary,
                    )),
            );
        }
    }
    if visible.is_empty() && other_versions.is_empty() && !indexing {
        card = card.child(
            div()
                .id("missing-fonts-empty")
                .debug_selector(|| "missing-fonts-empty".to_owned())
                .py(px(8.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("No missing fonts."),
        );
    }
    card = card.child(button(
        "missing-fonts-done".into(),
        "Done",
        |host: &mut T, cx: &mut Context<T>| host.close_missing_fonts(cx),
        cx,
    ));
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::{FontRecord, NodeId};
    use figcraft_text::FaceIdentity;
    use gpui::{point, size, Entity, Render, VisualTestContext};

    // ── The words ────────────────────────────────────────────────────────────

    #[test]
    fn a_family_counts_its_text_layers() {
        assert_eq!(layers_label(0), "only in a text style or variable");
        assert_eq!(layers_label(1), "1 text layer");
        assert_eq!(layers_label(4), "4 text layers");
    }

    #[test]
    fn a_download_is_a_percentage_of_its_files() {
        assert_eq!(download_progress(0, 0), "Downloading… 0%");
        assert_eq!(download_progress(1, 2), "Downloading… 50%");
        assert_eq!(download_progress(2, 2), "Downloading… 100%");
    }

    #[test]
    fn another_version_names_the_field_that_differs() {
        let used = |recorded: (Option<&str>, Option<&str>),
                    here: Option<(Option<&str>, Option<&str>)>| {
            UsedFont {
                recorded: FontRecord {
                    family: "Inter".to_owned(),
                    style: "Regular".to_owned(),
                    postscript: recorded.0.map(str::to_owned),
                    version: recorded.1.map(str::to_owned),
                    source: None,
                },
                here: here.map(|(postscript, version)| FaceIdentity {
                    postscript: postscript.map(str::to_owned),
                    version: version.map(str::to_owned),
                }),
            }
        };
        assert_eq!(
            other_version_line(&used(
                (Some("Inter-Regular"), Some("Version 3.0")),
                Some((Some("Inter-Regular"), Some("Version 4.0"))),
            )),
            "Saved with Version 3.0; this computer has Version 4.0"
        );
        assert_eq!(
            other_version_line(&used(
                (Some("Inter-Regular"), Some("Version 3.0")),
                Some((Some("Inter-Regular-v2"), Some("Version 3.0"))),
            )),
            "Saved with Inter-Regular; this computer has Inter-Regular-v2",
            "the versions match, so the face names are the difference"
        );
        assert_eq!(
            other_version_line(&used((Some("Inter-Regular"), Some("Version 3.0")), None,)),
            "Saved with Version 3.0; this computer has an unknown version"
        );
    }

    // ── The Replace menu ────────────────────────────────────────────────────

    fn missing(family: &str) -> Missing {
        Missing {
            family: family.to_owned(),
            layers: 1,
            source: None,
            shown_in: Vec::new(),
        }
    }

    #[test]
    fn the_replace_menu_offers_installed_fonts_only() {
        let installed = vec!["Arial".to_owned(), "Inter".to_owned(), "Roboto".to_owned()];
        let missing = vec![missing("Roboto")];
        let recent = vec!["Inter".to_owned(), "Gone".to_owned()];
        assert_eq!(
            replacement_candidates(&installed, &missing, &recent, ""),
            vec!["Inter".to_owned(), "Arial".to_owned()],
            "recent first, the missing family and an uninstalled recent left out"
        );
        assert_eq!(
            replacement_candidates(&installed, &missing, &recent, "AR"),
            vec!["Arial".to_owned()],
            "the search filters by name, ignoring case"
        );
        assert_eq!(
            replacement_candidates(&installed, &missing, &recent, "rob"),
            Vec::<String>::new(),
            "a family missing in this document is never offered"
        );
    }

    // ── The commands ────────────────────────────────────────────────────────

    #[test]
    fn the_commands_carry_the_family() {
        assert_eq!(missing_fonts_params(), json!({}));
        assert_eq!(used_fonts_params(), json!({}));
        assert_eq!(
            replace_params("Ghost Sans", "Inter"),
            json!({"from": {"family": "Ghost Sans"}, "to": {"family": "Inter"}})
        );
        assert_eq!(
            download_params("Ghost Sans"),
            json!({"family": "Ghost Sans"})
        );
    }

    #[test]
    fn replacing_a_family_is_one_undo_step() {
        let mut session = Session::new();
        let id = NodeId(
            session
                .execute(
                    "text.create",
                    &json!({ "text": "hi", "props": { "fontFamily": "Ghost Sans" } }),
                )
                .expect("a text layer")["id"]
                .as_u64()
                .expect("an id"),
        );
        let family = |session: &Session| {
            session
                .doc()
                .expect("the document")
                .node(id)
                .expect("the layer")
                .kind
                .text()
                .expect("a text layer")
                .style
                .font_family
                .clone()
        };
        assert_eq!(family(&session), "Ghost Sans");
        // The test process indexes no fonts, so this machine usually has none
        // to replace with: the engine then refuses, and the document keeps its
        // family. With one installed, the replace is a single undo step.
        match figcraft_text::family_names().into_iter().next() {
            Some(to) => {
                replace_font(&mut session, "Ghost Sans", &to).expect("the replace");
                assert_eq!(family(&session), to);
                session.undo().expect("an undo step");
                assert_eq!(family(&session), "Ghost Sans", "one undo step restores it");
            }
            None => {
                let error = replace_font(&mut session, "Ghost Sans", "Inter")
                    .expect_err("an uninstalled family is refused");
                assert!(error.contains("isn't installed"), "{error}");
                assert_eq!(family(&session), "Ghost Sans", "the document keeps it");
            }
        }
    }

    // ── The dialog, in a real window ────────────────────────────────────────

    /// A surface for the dialog to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: MissingFontsHandle,
        session: Rc<RefCell<Session>>,
        closed: Rc<RefCell<bool>>,
        toasts: Rc<RefCell<Vec<String>>>,
    }

    impl MissingFontsHost for Host {
        fn close_missing_fonts(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn toast_missing_fonts(&mut self, message: &str, cx: &mut Context<Self>) {
            self.toasts.borrow_mut().push(message.to_owned());
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            missing_fonts_dialog(&self.state, &self.session, cx)
        }
    }

    /// The listing for the open document, needing no refresh.
    fn model_of(session: &Session, families: Vec<Missing>) -> MissingFontsModel {
        let ds = session.ds().expect("a document");
        MissingFontsModel {
            uid: Some(ds.uid),
            families,
            other_versions: Vec::new(),
            indexing: false,
            revision: ds.revision,
            fonts: figcraft_text::layout_generation(),
        }
    }

    /// Open a window with the dialog in it.
    fn open(
        cx: &mut gpui::TestAppContext,
        session: Session,
        model: MissingFontsModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(MissingFontsState {
            model,
            ..MissingFontsState::new()
        }));
        let session = Rc::new(RefCell::new(session));
        let closed = Rc::new(RefCell::new(false));
        let toasts = Rc::new(RefCell::new(Vec::new()));
        cx.add_window_view(|_, _| Host {
            state,
            session,
            closed,
            toasts,
        })
    }

    /// Draw the dialog in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(700.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Whether the dialog drew an element.
    fn drawn(window: &mut VisualTestContext, selector: &'static str) -> bool {
        window.debug_bounds(selector).is_some()
    }

    #[gpui::test]
    fn the_dialog_lists_each_missing_family(cx: &mut gpui::TestAppContext) {
        let session = Session::new();
        let model = model_of(
            &session,
            vec![Missing {
                family: "Ghost Sans".to_owned(),
                layers: 2,
                source: Some("Google Fonts".to_owned()),
                shown_in: vec!["Inter".to_owned()],
            }],
        );
        let (root, window) = open(cx, session, model);
        draw(&root, window);
        assert!(
            drawn(window, "missing-fonts-family-0"),
            "the family is listed"
        );
        assert!(
            drawn(window, "missing-fonts-replace-0"),
            "with a Replace menu"
        );
        assert!(
            drawn(window, "missing-fonts-download-0"),
            "and a Download: the font store has it"
        );
        assert!(
            !drawn(window, "missing-fonts-empty"),
            "the empty state waits while a family is missing"
        );
    }

    #[gpui::test]
    fn the_dialog_says_when_no_font_is_missing(cx: &mut gpui::TestAppContext) {
        let session = Session::new();
        let model = model_of(&session, Vec::new());
        let (root, window) = open(cx, session, model);
        draw(&root, window);
        assert!(
            drawn(window, "missing-fonts-empty"),
            "nothing missing is said"
        );
        assert!(
            !drawn(window, "missing-fonts-family-0"),
            "and no family is drawn"
        );
    }
}
