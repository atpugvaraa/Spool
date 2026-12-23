//! Typography picker: choosing a font family, filter and style for the selection.
//!
//! Ported from figcraft's `ui-egui/src/panels/typography/picker.rs`, which is
//! the specification: the same search, the same filter dropdown, the same
//! recent-then-all list, the same headers, the same store section and the same
//! style menu.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`FontCatalog`] is the font world as the menu opens
//!    (every family, the variable, installed and in-file ones, and the font
//!    store matches for the query); [`FontPickerModel::rows`] turns it, a
//!    query and a [`FontFilter`] into the list's [`FontRows`]; [`step`] and
//!    [`enter`] are the keyboard walk over them; [`StyleMenu`] is a family's
//!    styles by weight.
//! 2. **The drawing.** [`font_picker`] draws the search field, the filter
//!    dropdown and the 26px rows; [`style_menu`] draws the style list.
//!
//! # The reference
//!
//! figcraft's picker is the specification, and its tests name the behaviour
//! this port keeps: the family menu regrows after a search matches nothing
//! (`font_menu_regrow_tests.rs`), the search field stays put while the list
//! shrinks and grows, and the filter dropdown keeps the menu open on the new
//! list. The filter's keyboard path is the one thing not ported: GPUI's search
//! field has no tab stop chain to hand the filter menu, so the filter menu is
//! opened by its trigger and stepped with Up, Down and Enter while it is open
//! (see [`font_picker`]).
//!
//! # The engine, not a second font database
//!
//! Every family name is the engine's: `figcraft_text::family_names`,
//! `variable_families`, `installed_families` and `family_style_weights`, and
//! `figcraft_engine::fonts` for the file's families, the store's matches and a
//! family's source. Nothing here indexes fonts itself.

#![allow(dead_code)] // The Typography panel mounts these in the next slice.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::Document;
use gpui::prelude::*;
use gpui::{div, img, px, rgb, AnyElement, Context, Div, FocusHandle, IntoElement, SharedString};

use super::widget_font_preview::{self, FontPreviewCache};

use crate::theme;

use super::widget_combo_menu::ComboMenu;

// ═══════════════════════════════════════════════════════════════════════════
// The measurements
// ═══════════════════════════════════════════════════════════════════════════

/// How tall one row of the font list is: a family row and a header alike.
pub const ROW: f32 = 26.0;

/// The font list's tallest; it scrolls past that.
pub const LIST_HEIGHT: f32 = 380.0;

/// The most the font menu is tall: the search field and the filter above the
/// list included. The list scrolls past that.
pub const MENU_HEIGHT: f32 = LIST_HEIGHT + 70.0;

/// How many family previews the list draws in their own font.
///
/// Every preview loads a face; four is enough to show the list's variety
/// without loading a face for every row of a long list.
pub const PREVIEW_BUDGET: usize = 4;

/// How many recently picked families the menu remembers.
pub const RECENT_LIMIT: usize = 8;

// ═══════════════════════════════════════════════════════════════════════════
// The filter
// ═══════════════════════════════════════════════════════════════════════════

/// Which families the font menu lists: its filter dropdown.
///
/// Kept while the menu is open, as figcraft keeps it while the app runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontFilter {
    /// The installed families, recent first, and those the font store has
    /// when searching.
    #[default]
    All,
    /// The families the file's text is set in, installed or not, as the menu
    /// opened.
    InFile,
    /// The families with a variable face.
    Variable,
    /// Those installed on this computer or loaded from a file, not only built
    /// into the app.
    Installed,
    /// The font store's families that aren't installed.
    ToDownload,
}

impl FontFilter {
    /// The filters the dropdown offers, in order.
    pub const OFFERED: &'static [FontFilter] = &[
        FontFilter::All,
        FontFilter::InFile,
        FontFilter::Variable,
        FontFilter::Installed,
        FontFilter::ToDownload,
    ];

    /// The filter's name in the dropdown, figcraft's words.
    pub fn label(self) -> &'static str {
        match self {
            FontFilter::All => "All fonts",
            FontFilter::InFile => "In this file",
            FontFilter::Variable => "Variable fonts",
            FontFilter::Installed => "Installed fonts",
            FontFilter::ToDownload => "Available to download",
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The catalog
// ═══════════════════════════════════════════════════════════════════════════

/// The font world the menu lists from, read once as the menu opens.
///
/// The file's families are fixed as the menu opens on purpose: hovering a
/// family previews it in the document, which would change the list under the
/// pointer (figcraft's `font_in_file` cache).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontCatalog {
    /// Every family the engine knows, by name.
    pub families: Vec<String>,
    /// Those with a variable face.
    pub variable: Vec<String>,
    /// Those installed on this computer or loaded from a file.
    pub installed: Vec<String>,
    /// The families the file's text is set in.
    pub in_file: Vec<String>,
    /// The font store's families that aren't installed, matching
    /// [`Self::store_query`].
    pub store: Vec<String>,
    /// The query [`Self::store`] answers (trimmed, lower-case), once worked
    /// out. `None` until the store was asked.
    store_query: Option<String>,
}

impl FontCatalog {
    /// The catalog as the menu opens: every family the engine knows, the
    /// variable and installed ones, and the file's. The store's matches are
    /// worked out later, for the query that searches it
    /// ([`Self::refresh_store`]).
    pub fn load(doc: Option<&Document>) -> Self {
        Self {
            families: figcraft_text::family_names(),
            variable: figcraft_text::variable_families(),
            installed: figcraft_text::installed_families(),
            in_file: doc
                .map(figcraft_engine::fonts::families)
                .unwrap_or_default(),
            store: Vec::new(),
            store_query: None,
        }
    }

    /// The catalog over `families` alone: no document, no store, no installed
    /// or variable list. What a test and a menu with nothing to search hold.
    pub fn from_families(families: Vec<String>) -> Self {
        Self {
            families,
            ..Self::default()
        }
    }

    /// The catalog with the font store matches `store` for `query`.
    pub fn with_store(mut self, query: &str, store: Vec<String>) -> Self {
        self.store = store;
        self.store_query = Some(normalized(query));
        self
    }

    /// Work out the font store's matches for `query` again, unless they were
    /// worked out for it already.
    ///
    /// The store is only asked when a search can show its families: figcraft's
    /// `downloadable` cache, keyed by the query.
    pub fn refresh_store(&mut self, query: &str) {
        let query = normalized(query);
        if self.store_query.as_deref() == Some(query.as_str()) {
            return;
        }
        self.store = figcraft_engine::fonts::downloadable(&query);
        self.store_query = Some(query);
    }

    /// The font store's families matching `query`: none when [`Self::store`]
    /// was worked out for another query.
    pub fn store_matches(&self, query: &str) -> &[String] {
        let query = normalized(query);
        if self.store_query.as_deref() == Some(query.as_str()) {
            &self.store
        } else {
            &[]
        }
    }
}

/// A query as the list compares it: trimmed and lower-case.
fn normalized(query: &str) -> String {
    query.trim().to_lowercase()
}

// ═══════════════════════════════════════════════════════════════════════════
// The rows
// ═══════════════════════════════════════════════════════════════════════════

/// One family in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontFamilyRow {
    /// The family's name.
    pub family: String,
    /// The family the selection is set in (its row is checked).
    pub current: bool,
    /// Not installed: the font store has it. No preview, and its source is
    /// drawn at the right.
    pub in_store: bool,
}

impl FontFamilyRow {
    /// A family row of `family`, checked when it is `current`.
    pub fn new(family: &str, current: Option<&str>, in_store: bool) -> Self {
        Self {
            family: family.to_owned(),
            current: current.is_some_and(|c| c.eq_ignore_ascii_case(family)),
            in_store,
        }
    }
}

/// One row of the list: a header or a family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontRow {
    /// A heading between groups ("Recent", "All fonts").
    Header(&'static str),
    /// A family to pick.
    Family(FontFamilyRow),
}

/// The list's rows for one query and filter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontRows {
    /// The rows, headers included.
    pub rows: Vec<FontRow>,
    /// The rows from here on are font store families that aren't installed.
    pub store_from: usize,
}

impl FontRows {
    /// How many rows the list has.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the list has nothing to draw (the caller says "No fonts match").
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The family of row `i`, if it is a family row.
    pub fn family(&self, i: usize) -> Option<&str> {
        match self.rows.get(i) {
            Some(FontRow::Family(family)) => Some(family.family.as_str()),
            _ => None,
        }
    }

    /// The family row at `i`, if it is one.
    pub fn family_row(&self, i: usize) -> Option<&FontFamilyRow> {
        match self.rows.get(i) {
            Some(FontRow::Family(family)) => Some(family),
            _ => None,
        }
    }

    /// The row of the family the selection is set in, if it is listed.
    ///
    /// The last one, as figcraft finds it: a recent family is listed twice,
    /// and the walk starts from the list's own section.
    pub fn current_index(&self) -> Option<usize> {
        self.rows
            .iter()
            .rposition(|row| matches!(row, FontRow::Family(family) if family.current))
    }

    /// The family a highlight on row `i` stands for: none on a store family,
    /// which has nothing installed to preview.
    pub fn highlight(&self, i: Option<usize>) -> Option<&str> {
        i.filter(|i| *i < self.store_from)
            .and_then(|i| self.family(i))
    }

    /// Move the highlight `delta` rows from `from` (see [`step`]).
    pub fn step(&self, from: Option<usize>, delta: i64) -> Option<usize> {
        step(self, from, delta)
    }

    /// The family Enter picks with the highlight on `highlight` (see [`enter`]).
    pub fn enter(&self, highlight: Option<usize>) -> Option<&str> {
        enter(self, highlight)
    }
}

/// Move the highlight `delta` family rows from `from`, skipping headers.
///
/// figcraft's walk: a new search starts again, and the first step starts from
/// the family the selection is set in. At either end the highlight stays where
/// it was. `None` when there is no family to move to.
pub fn step(rows: &FontRows, from: Option<usize>, delta: i64) -> Option<usize> {
    if delta == 0 {
        return from;
    }
    let next = |i: usize| {
        if delta > 0 {
            i.checked_add(1)
        } else {
            i.checked_sub(1)
        }
    };
    // Where the walk starts: the highlight, else the current family.
    let mut at = from.or_else(|| rows.current_index());
    let mut highlight = from;
    for _ in 0..delta.unsigned_abs() {
        let mut candidate = match at {
            Some(i) => next(i),
            None if delta > 0 => Some(0),
            None => rows.len().checked_sub(1),
        };
        // Past the headers; at either end it stays where it was.
        while let Some(i) = candidate.filter(|i| *i < rows.len() && rows.family(*i).is_none()) {
            candidate = next(i);
        }
        if let Some(i) = candidate.filter(|i| rows.family(*i).is_some()) {
            at = Some(i);
            highlight = Some(i);
        }
    }
    highlight
}

/// The family Enter picks: the highlighted one, else the list's first family.
///
/// The highlighted family may be a store one: the caller downloads it.
pub fn enter(rows: &FontRows, highlight: Option<usize>) -> Option<&str> {
    highlight.and_then(|i| rows.family(i)).or_else(|| {
        rows.rows.iter().find_map(|row| match row {
            FontRow::Family(family) => Some(family.family.as_str()),
            FontRow::Header(_) => None,
        })
    })
}

/// Remember `family` at the front of the recent list, dropping an earlier
/// match however it is spelt and keeping at most [`RECENT_LIMIT`].
pub fn remember_family(recent: &mut Vec<String>, family: &str) {
    recent.retain(|f| !f.eq_ignore_ascii_case(family));
    recent.insert(0, family.to_owned());
    recent.truncate(RECENT_LIMIT);
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The font menu's data: what it lists from, what it remembers, and what the
/// selection is set in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontPickerModel {
    /// The font world the menu lists from.
    pub catalog: FontCatalog,
    /// The most recently picked families, most recent first.
    pub recent: Vec<String>,
    /// The family the selection is set in, checked in the list.
    pub current: Option<String>,
}

impl FontPickerModel {
    /// The model over `catalog`, with `recent` and the current family.
    pub fn new(catalog: FontCatalog, current: Option<&str>, recent: Vec<String>) -> Self {
        Self {
            catalog,
            recent,
            current: current.map(str::to_owned),
        }
    }

    /// The model as the menu opens over `doc`.
    pub fn load(doc: Option<&Document>, current: Option<&str>, recent: Vec<String>) -> Self {
        Self::new(FontCatalog::load(doc), current, recent)
    }

    /// Work out the font store's matches for the query if this filter can
    /// show them.
    pub fn refresh_store(&mut self, query: &str, filter: FontFilter) {
        let searches_store = !query.trim().is_empty() && filter == FontFilter::All;
        if searches_store || filter == FontFilter::ToDownload {
            self.catalog.refresh_store(query);
        }
    }

    /// The list's rows for `query` under `filter`, figcraft's algorithm:
    ///
    /// - with no query and every font, the recent families first, then all;
    /// - the filter's families, narrowed by the query;
    /// - the font store's matching families that aren't installed, after the
    ///   installed ones (under their own header with no filter, since the
    ///   filter names them otherwise).
    pub fn rows(&self, query: &str, filter: FontFilter) -> FontRows {
        let query = normalized(query);
        let all = self.catalog.families.as_slice();
        let listed: Option<&[String]> = match filter {
            FontFilter::All => None,
            FontFilter::InFile => Some(&self.catalog.in_file),
            FontFilter::Variable => Some(&self.catalog.variable),
            FontFilter::Installed => Some(&self.catalog.installed),
            FontFilter::ToDownload => Some(&[]),
        };
        let matches: Vec<&String> = listed
            .unwrap_or(all)
            .iter()
            .filter(|family| query.is_empty() || family.to_lowercase().contains(&query))
            .collect();
        let in_store: &[String] = match filter {
            FontFilter::All if !query.is_empty() => self.catalog.store_matches(&query),
            FontFilter::ToDownload => self.catalog.store_matches(&query),
            _ => &[],
        };
        let current = self.current.as_deref();
        let mut rows: Vec<FontRow> = Vec::new();
        if query.is_empty() && filter == FontFilter::All {
            let recent: Vec<&String> = self
                .recent
                .iter()
                .filter(|family| all.iter().any(|a| a.eq_ignore_ascii_case(family)))
                .collect();
            if !recent.is_empty() {
                rows.push(FontRow::Header("Recent"));
                rows.extend(
                    recent
                        .into_iter()
                        .map(|family| FontRow::Family(FontFamilyRow::new(family, current, false))),
                );
                rows.push(FontRow::Header("All fonts"));
            }
        }
        if matches.is_empty() && in_store.is_empty() {
            return FontRows {
                rows,
                store_from: 0,
            };
        }
        rows.extend(
            matches
                .into_iter()
                .map(|family| FontRow::Family(FontFamilyRow::new(family, current, false))),
        );
        let store_from = rows.len();
        if !in_store.is_empty() {
            // The filter names them already.
            if filter == FontFilter::All {
                rows.push(FontRow::Header("Available to download"));
            }
            rows.extend(
                in_store
                    .iter()
                    .map(|family| FontRow::Family(FontFamilyRow::new(family, current, true))),
            );
        }
        FontRows { rows, store_from }
    }

    /// Remember `family` at the front of the recent list.
    pub fn remember(&mut self, family: &str) {
        remember_family(&mut self.recent, family);
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The style menu
// ═══════════════════════════════════════════════════════════════════════════

/// One style of a family: its name, the weight it is listed by, and whether
/// the selection is set in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleRow {
    /// The style's name ("Regular", "Semi Bold").
    pub style: String,
    /// The weight the face is listed by.
    pub weight: u16,
    /// The style the selection is set in.
    pub current: bool,
}

/// What the style menu has to list for a family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StyleMenu {
    /// No family is picked: a style belongs to one.
    NoFamily,
    /// The family isn't installed: there are no styles to list.
    NotInstalled {
        /// The family that isn't installed.
        family: String,
    },
    /// The family's styles, by weight.
    Styles {
        /// The family the styles belong to.
        family: String,
        /// Its styles.
        rows: Vec<StyleRow>,
    },
}

impl StyleMenu {
    /// The menu of `family`, with `current` checked: the engine's style list
    /// for it (`family_style_weights`).
    pub fn of(family: Option<&str>, current: Option<&str>) -> Self {
        let Some(family) = family else {
            return Self::NoFamily;
        };
        Self::from_weights(family, figcraft_text::family_style_weights(family), current)
    }

    /// The menu of `family` over styles and their weights, with `current`
    /// checked: what [`Self::of`] does once the engine answered.
    pub fn from_weights(family: &str, weights: Vec<(String, u16)>, current: Option<&str>) -> Self {
        if weights.is_empty() {
            return Self::NotInstalled {
                family: family.to_owned(),
            };
        }
        Self::Styles {
            family: family.to_owned(),
            rows: weights
                .into_iter()
                .map(|(style, weight)| StyleRow {
                    current: current.is_some_and(|c| c == style),
                    style,
                    weight,
                })
                .collect(),
        }
    }

    /// The family the menu is about, if one is picked.
    pub fn family(&self) -> Option<&str> {
        match self {
            Self::NoFamily => None,
            Self::NotInstalled { family } | Self::Styles { family, .. } => Some(family),
        }
    }

    /// The styles to list (none when there are none).
    pub fn rows(&self) -> &[StyleRow] {
        match self {
            Self::Styles { rows, .. } => rows,
            _ => &[],
        }
    }

    /// Why there is nothing to list, in figcraft's words; `None` when there is.
    pub fn note(&self) -> Option<&'static str> {
        match self {
            Self::NoFamily => Some("Pick one font family first"),
            Self::NotInstalled { .. } => Some("Font not installed"),
            Self::Styles { .. } => None,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The state
// ═══════════════════════════════════════════════════════════════════════════

/// The font menu's own state: what is open, what is typed, and where the
/// keyboard is.
///
/// The highlight is stored with the query it was made under, so a new search
/// starts again (figcraft keeps `(query, row)` in egui's data for the same
/// reason).
#[derive(Default)]
pub struct FontPickerState {
    /// The font menu is open.
    pub open: bool,
    /// What the search field holds.
    query: String,
    /// The filter the list is narrowed to.
    filter: FontFilter,
    /// The highlighted row, and the query it was highlighted under.
    highlight: Option<(String, usize)>,
    /// The filter dropdown's menu is open.
    pub filter_open: bool,
    /// The row of the filter menu's highlight.
    filter_highlight: Option<usize>,
    /// The recently picked families, most recent first.
    pub recent: Vec<String>,
    /// The search field's focus, made when the field is first drawn.
    pub focus: Option<FocusHandle>,
    /// The session's rendered previews, by what they show.
    previews: FontPreviewCache,
}

impl FontPickerState {
    /// The state a menu starts in: closed, on every font, with none recent.
    pub fn new() -> Self {
        Self::default()
    }

    /// Open the menu on a clean search.
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.highlight = None;
        self.filter_open = false;
        self.filter_highlight = None;
    }

    /// Close the menu, and its filter dropdown with it.
    pub fn close(&mut self) {
        self.open = false;
        self.filter_open = false;
    }

    /// What the search field holds.
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The filter the list is narrowed to.
    pub fn filter(&self) -> FontFilter {
        self.filter
    }

    /// Narrow the list to `filter`: another list, so the highlight starts
    /// again.
    pub fn set_filter(&mut self, filter: FontFilter) {
        self.filter = filter;
        self.highlight = None;
    }

    /// Set the search text. Another query is another list, so the highlight
    /// starts again.
    pub fn set_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if query != self.query {
            self.query = query;
            self.highlight = None;
        }
    }

    /// Type `text` at the end of the search.
    pub fn push_str(&mut self, text: &str) {
        let query = format!("{}{text}", self.query);
        self.set_query(query);
    }

    /// Delete the search's last character.
    pub fn backspace(&mut self) {
        let mut query = self.query.clone();
        query.pop();
        self.set_query(query);
    }

    /// The highlighted row, if it was highlighted under the query now typed.
    pub fn highlight(&self) -> Option<usize> {
        self.highlight
            .as_ref()
            .filter(|(query, _)| *query == self.query)
            .map(|(_, i)| *i)
    }

    /// Highlight row `i` under the query now typed.
    pub fn set_highlight(&mut self, i: Option<usize>) {
        self.highlight = i.map(|i| (self.query.clone(), i));
    }

    /// Move the highlight `delta` family rows down the list.
    pub fn step(&mut self, rows: &FontRows, delta: i64) {
        let next = rows.step(self.highlight(), delta);
        self.set_highlight(next);
    }

    /// The row of the filter menu's highlight.
    pub fn filter_highlight(&self) -> Option<usize> {
        self.filter_highlight
    }

    /// Open or close the filter dropdown, highlighting the filter in use.
    pub fn toggle_filter(&mut self) {
        self.filter_open = !self.filter_open;
        self.filter_highlight = self
            .filter_open
            .then(|| FontFilter::OFFERED.iter().position(|f| *f == self.filter))
            .flatten();
    }

    /// Move the filter menu's highlight `delta` rows.
    pub fn step_filter(&mut self, delta: i64) {
        let len = FontFilter::OFFERED.len();
        let at = self
            .filter_highlight
            .or_else(|| FontFilter::OFFERED.iter().position(|f| *f == self.filter))
            .unwrap_or(0);
        let next = (at as i64 + delta).clamp(0, len as i64 - 1) as usize;
        self.filter_highlight = Some(next);
    }

    /// Pick the filter menu's highlighted filter, and close the menu.
    pub fn pick_filter(&mut self) {
        if let Some(filter) = self
            .filter_highlight
            .and_then(|i| FontFilter::OFFERED.get(i))
        {
            self.set_filter(*filter);
        }
        self.filter_open = false;
    }

    /// Remember `family` at the front of the recent list.
    pub fn remember(&mut self, family: &str) {
        remember_family(&mut self.recent, family);
    }

    /// The search field's focus, made once: a focus handle belongs to the
    /// window it was made in.
    pub fn focus_handle<T: 'static>(&mut self, cx: &mut Context<T>) -> FocusHandle {
        self.focus.get_or_insert_with(|| cx.focus_handle()).clone()
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The host
// ═══════════════════════════════════════════════════════════════════════════

/// The surface the picker acts on: it sets the family or style the user picks
/// and previews the family under the pointer.
pub trait FontPickerHost: Sized + 'static {
    /// The user picked `family`: set it, and close the menu.
    fn pick_family(&mut self, family: &str, cx: &mut Context<Self>);

    /// The family under the pointer, or `None` when it left: preview it, or
    /// put the original back.
    fn preview_family(&mut self, _family: Option<&str>, _cx: &mut Context<Self>) {}

    /// The user picked `style` of `family` from the style menu.
    fn pick_style(&mut self, _family: &str, _style: &str, _cx: &mut Context<Self>) {}
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// The searchable family menu: type to narrow it, click a family, or step
/// through it with Up and Down and press Enter. Hovering a family previews it
/// on the canvas (leaving restores the original). Searching also lists the
/// font store's families that aren't installed, with where they download
/// from. The filter dropdown above the list narrows it to the families the
/// file uses, the variable, installed or downloadable ones.
///
/// The search field and the filter stay in place; only the list scrolls.
/// Headers are as tall as family rows, so every row is [`ROW`].
///
/// Nothing is drawn while the menu is closed ([`FontPickerState::open`]).
/// The filter's menu is opened by its trigger; while it is open Up, Down and
/// Enter move through it instead of the list (figcraft's Tab chain is not
/// ported: the search field has no tab stop chain in GPUI).
pub fn font_picker<T: FontPickerHost>(
    model: &mut FontPickerModel,
    state: &Rc<RefCell<FontPickerState>>,
    width: f32,
    scale: f32,
    cx: &mut Context<T>,
) -> AnyElement {
    let (open, query, filter, highlight, filter_open, filter_highlight) = {
        let state = state.borrow();
        (
            state.open,
            state.query.clone(),
            state.filter,
            state.highlight(),
            state.filter_open,
            state.filter_highlight(),
        )
    };
    if !open {
        return div().into_any_element();
    }
    model.refresh_store(&query, filter);
    let rows = Rc::new(model.rows(&query, filter));
    let focus = state.borrow_mut().focus_handle(cx);

    // The header stays put while the list scrolls (the combo menu does that).
    let mut header = swiftui_rs::prelude::VStack::new().spacing(4.0).stretch();

    // The search field.
    let empty = query.is_empty();
    let search = div()
        .id("font-picker-search")
        .debug_selector(|| "font-picker-search".to_owned())
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .text_xs()
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .child(if empty {
            "Search fonts".to_owned()
        } else {
            query.clone()
        })
        .track_focus(&focus)
        .on_key_down(cx.listener({
            let state = Rc::clone(state);
            let rows = Rc::clone(&rows);
            let focus = focus.clone();
            move |host, event: &gpui::KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                let typed =
                    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                        None
                    } else {
                        // The character the key produced, when the platform says
                        // which one it was.
                        event.keystroke.key_char.clone().or_else(|| {
                            if key.chars().count() == 1 {
                                Some(key.to_owned())
                            } else {
                                None
                            }
                        })
                    };
                let mut state = state.borrow_mut();
                if state.filter_open {
                    // The filter's menu has the keys while it is open.
                    match key {
                        "up" => state.step_filter(-1),
                        "down" => state.step_filter(1),
                        "enter" => {
                            state.pick_filter();
                            drop(state);
                            // Back to the search field: Up, Down and Enter go
                            // on through the font list from there.
                            focus.focus(window, cx);
                            cx.notify();
                            return;
                        }
                        "escape" => state.filter_open = false,
                        _ => {}
                    }
                    cx.notify();
                    return;
                }
                match key {
                    "up" => state.step(&rows, -1),
                    "down" => state.step(&rows, 1),
                    "enter" => {
                        if let Some(family) = enter(&rows, state.highlight()).map(str::to_owned) {
                            state.remember(&family);
                            state.close();
                            drop(state);
                            host.pick_family(&family, cx);
                        }
                    }
                    "escape" => state.close(),
                    "backspace" => state.backspace(),
                    _ => {
                        if let Some(text) = typed.filter(|t| t.chars().count() == 1) {
                            state.push_str(&text);
                        }
                    }
                }
                cx.notify();
            }
        }));
    header = header.child(search);

    // The filter dropdown.
    let mut filters = swiftui_rs::prelude::VStack::new().spacing(4.0).stretch();
    filters = filters.child(
        div()
            .id("font-picker-filter")
            .debug_selector(|| "font-picker-filter".to_owned())
            .flex()
            .items_center()
            .justify_between()
            .h(px(24.0))
            .px(px(8.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().panel))
            .border_1()
            .border_color(rgb(if filter_open {
                theme::tokens_now().accent
            } else {
                theme::tokens_now().border
            }))
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child(filter.label())
            .child("▾")
            .on_click(cx.listener({
                let state = Rc::clone(state);
                move |_host, _event: &gpui::ClickEvent, _window, cx| {
                    state.borrow_mut().toggle_filter();
                    cx.notify();
                }
            })),
    );
    if filter_open {
        let mut list = div()
            .id("font-picker-filters")
            .debug_selector(|| "font-picker-filters".to_owned())
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .bg(rgb(theme::tokens_now().panel));
        for (i, option) in FontFilter::OFFERED.iter().enumerate() {
            let current = *option == filter;
            let highlighted = filter_highlight == Some(i);
            list = list.child(
                div()
                    .id(SharedString::from(format!("font-picker-filter-{i}")))
                    .debug_selector(move || format!("font-picker-filter-{i}"))
                    .flex()
                    .items_center()
                    .gap_1()
                    .h(px(ROW))
                    .px(px(8.0))
                    .text_xs()
                    .text_color(rgb(if current {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .when(highlighted, |row| {
                        row.bg(rgb(theme::tokens_now().selected_row))
                    })
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child(if current { "✓" } else { "" })
                    .child(option.label())
                    .on_click(cx.listener({
                        let state = Rc::clone(state);
                        let focus = focus.clone();
                        let option = *option;
                        move |_host, _event: &gpui::ClickEvent, window, cx| {
                            {
                                let mut state = state.borrow_mut();
                                state.set_filter(option);
                                state.filter_open = false;
                            }
                            focus.focus(window, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        filters = filters.child(list);
    }
    header = header.child(filters);

    // The list.
    let mut list = div()
        .id("font-picker-list")
        .debug_selector(|| "font-picker-list".to_owned())
        .flex()
        .flex_col();
    if rows.is_empty() {
        list = list.child(
            div()
                .debug_selector(|| "font-picker-empty".to_owned())
                .flex()
                .items_center()
                .h(px(ROW))
                .px(px(8.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("No fonts match"),
        );
    } else {
        let mut budget = PREVIEW_BUDGET;
        for (i, row) in rows.rows.iter().enumerate() {
            match row {
                FontRow::Header(label) => list = list.child(header_row(label)),
                FontRow::Family(family) => {
                    list = list.child(family_row(
                        i,
                        family,
                        highlight == Some(i),
                        scale,
                        &mut budget,
                        state,
                        cx,
                    ))
                }
            }
        }
    }
    ComboMenu::new(width)
        .height(MENU_HEIGHT)
        .header(header)
        .element(list)
        .into_any_element()
}

/// A heading between groups of families.
fn header_row(label: &'static str) -> Div {
    div()
        .debug_selector(move || format!("font-picker-header-{label}"))
        .flex()
        .items_center()
        .h(px(ROW))
        .px(px(8.0))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(label)
}

/// One family in the list: the check on the current one, its preview in its
/// own font while the budget lasts, and a store family's download source at
/// the right.
fn family_row<T: FontPickerHost>(
    i: usize,
    family: &FontFamilyRow,
    highlighted: bool,
    scale: f32,
    budget: &mut usize,
    state: &Rc<RefCell<FontPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let name = family.family.clone();
    let in_store = family.in_store;
    // Not installed: no preview, and where it downloads from.
    let source = if in_store {
        figcraft_engine::fonts::source(&name).unwrap_or_default()
    } else {
        String::new()
    };
    let preview = if in_store {
        None
    } else {
        widget_font_preview::family(
            &state.borrow().previews,
            &name,
            13.0,
            scale,
            theme::tokens_now().text,
            budget,
        )
    };
    let color = if highlighted {
        theme::tokens_now().accent
    } else {
        theme::tokens_now().text
    };
    let text = match preview {
        // The family's name in its own face, as the engine drew it: GPUI's
        // own font family is not the preview, only the picture is.
        Some(image) => div()
            .flex_1()
            .min_w(px(0.0))
            .child(img(image).max_h(px(ROW - 4.0)).max_w(px(160.0))),
        None => div()
            .flex_1()
            .min_w(px(0.0))
            .truncate()
            .text_xs()
            .text_color(rgb(color))
            .child(name.clone()),
    };
    let mut row = div()
        .id(SharedString::from(format!("font-picker-row-{i}")))
        .debug_selector({
            let name = name.clone();
            move || format!("font-picker-family-{name}")
        })
        .flex()
        .items_center()
        .gap_1()
        .h(px(ROW))
        .px(px(8.0))
        .rounded_sm()
        .when(highlighted, |row| {
            row.bg(rgb(theme::tokens_now().selected_row))
        })
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(
            div()
                .w(px(10.0))
                .flex_none()
                .text_xs()
                .text_color(rgb(color))
                .child(if family.current { "✓" } else { "" }),
        )
        .child(text)
        .child(
            div()
                .flex_none()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(source),
        )
        .on_click(cx.listener({
            let state = Rc::clone(state);
            let name = name.clone();
            move |host, _event: &gpui::ClickEvent, _window, cx| {
                {
                    let mut state = state.borrow_mut();
                    state.remember(&name);
                    state.close();
                }
                host.pick_family(&name, cx);
                cx.notify();
            }
        }));
    if !in_store {
        row = row.on_hover(cx.listener({
            let name = name.clone();
            move |host, hovered: &bool, _window, cx| {
                host.preview_family((*hovered).then_some(name.as_str()), cx);
            }
        }));
    }
    row.into_any_element()
}

/// The styles of a family, by weight, with the one the selection is set in
/// checked. A family that is not picked or not installed says why it has no
/// list instead (figcraft's words).
pub fn style_menu<T: FontPickerHost>(menu: &StyleMenu, cx: &mut Context<T>) -> AnyElement {
    let mut column = div()
        .id("font-style-menu")
        .debug_selector(|| "font-style-menu".to_owned())
        .flex()
        .flex_col()
        .gap_1()
        .p(px(7.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    if let Some(note) = menu.note() {
        return column
            .child(
                div()
                    .debug_selector(|| "font-style-note".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(note),
            )
            .into_any_element();
    }
    let family = menu.family().unwrap_or_default().to_owned();
    for row in menu.rows() {
        let style = row.style.clone();
        let current = row.current;
        column = column.child(
            div()
                .id(SharedString::from(format!("font-style-{}", row.style)))
                .debug_selector({
                    let style = row.style.clone();
                    move || format!("font-style-{style}")
                })
                .flex()
                .items_center()
                .gap_1()
                .h(px(ROW))
                .px(px(6.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(if current {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().text_secondary
                }))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child(if current { "✓" } else { "" })
                .child(row.style.clone())
                .on_click(cx.listener({
                    let family = family.clone();
                    let style = style.clone();
                    move |host, _event: &gpui::ClickEvent, _window, cx| {
                        host.pick_style(&family, &style, cx);
                        cx.notify();
                    }
                })),
        );
    }
    column.into_any_element()
}

// ═══════════════════════════════════════════════════════════════════════════
// The tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, Entity, Render, TestAppContext, VisualTestContext, Window};

    // ─── the model ───────────────────────────────────────────────────────

    /// The family names of the rows, in order, headers left out.
    fn listed(rows: &FontRows) -> Vec<&str> {
        rows.rows
            .iter()
            .filter_map(|row| match row {
                FontRow::Family(family) => Some(family.family.as_str()),
                FontRow::Header(_) => None,
            })
            .collect()
    }

    /// The headers of the rows, in order.
    fn headers(rows: &FontRows) -> Vec<&'static str> {
        rows.rows
            .iter()
            .filter_map(|row| match row {
                FontRow::Header(label) => Some(*label),
                FontRow::Family(_) => None,
            })
            .collect()
    }

    /// A catalog over the three families the model tests list from.
    fn catalog() -> FontCatalog {
        FontCatalog::from_families(vec![
            "Alpha".to_owned(),
            "Beta".to_owned(),
            "Gamma".to_owned(),
        ])
    }

    #[test]
    fn each_filter_lists_only_its_own_families_and_the_query_narrows_them() {
        let mut catalog = catalog();
        catalog.in_file = vec!["Beta".to_owned()];
        catalog.variable = vec!["Alpha".to_owned()];
        catalog.installed = vec!["Gamma".to_owned()];
        let model = FontPickerModel::new(catalog, None, Vec::new());

        assert_eq!(
            listed(&model.rows("", FontFilter::All)),
            ["Alpha", "Beta", "Gamma"]
        );
        assert_eq!(listed(&model.rows("", FontFilter::InFile)), ["Beta"]);
        assert_eq!(listed(&model.rows("", FontFilter::Variable)), ["Alpha"]);
        assert_eq!(listed(&model.rows("", FontFilter::Installed)), ["Gamma"]);
        assert!(listed(&model.rows("", FontFilter::ToDownload)).is_empty());

        // The query is trimmed and case-insensitive, and narrows every filter.
        assert_eq!(listed(&model.rows("  BE  ", FontFilter::All)), ["Beta"]);
        assert_eq!(listed(&model.rows("et", FontFilter::InFile)), ["Beta"]);
        assert!(listed(&model.rows("delta", FontFilter::Variable)).is_empty());
    }

    #[test]
    fn the_recent_header_lists_the_recent_families_before_all_of_them() {
        let model =
            FontPickerModel::new(catalog(), None, vec!["Beta".to_owned(), "Ghost".to_owned()]);
        let rows = model.rows("", FontFilter::All);
        assert_eq!(headers(&rows), ["Recent", "All fonts"]);
        // Beta is listed under Recent and again among all the families; Ghost
        // is not in the catalog, so it is not listed at all.
        assert_eq!(listed(&rows), ["Beta", "Alpha", "Beta", "Gamma"]);

        // A query has no recent section, and neither has a catalog with none
        // of the recent families in it.
        assert!(headers(&model.rows("a", FontFilter::All)).is_empty());
        let model = FontPickerModel::new(
            FontCatalog::from_families(vec!["Alpha".to_owned()]),
            None,
            vec!["Ghost".to_owned()],
        );
        assert!(headers(&model.rows("", FontFilter::All)).is_empty());
    }

    #[test]
    fn the_store_section_follows_the_installed_families_and_says_where_it_starts() {
        let catalog = FontCatalog::from_families(vec!["Alpha".to_owned()])
            .with_store("al", vec!["Delta".to_owned()]);
        let model = FontPickerModel::new(catalog, None, Vec::new());

        let rows = model.rows("al", FontFilter::All);
        assert_eq!(headers(&rows), ["Available to download"]);
        assert_eq!(listed(&rows), ["Alpha", "Delta"]);
        assert_eq!(rows.store_from, 1);
        assert!(!rows.family_row(0).unwrap().in_store);
        assert!(rows.family_row(2).unwrap().in_store);
        // Only an installed family has something to preview.
        assert_eq!(rows.highlight(Some(0)), Some("Alpha"));
        assert_eq!(rows.highlight(Some(1)), None); // the header
        assert_eq!(rows.highlight(Some(2)), None); // a store family

        // The filter names the store already, so it has no header of its own.
        let rows = model.rows("al", FontFilter::ToDownload);
        assert!(headers(&rows).is_empty());
        assert_eq!(listed(&rows), ["Delta"]);
        assert_eq!(rows.store_from, 0);

        // The store is only listed for a search, not for the empty query.
        let rows = model.rows("", FontFilter::All);
        assert_eq!(listed(&rows), ["Alpha"]);

        // The store's matches belong to the query they were worked out for,
        // and the same query is not asked again.
        let mut catalog =
            FontCatalog::from_families(Vec::new()).with_store("cached", vec!["Kept".to_owned()]);
        catalog.refresh_store(" Cached ");
        assert_eq!(
            catalog.store_matches("cached").to_vec(),
            ["Kept".to_owned()]
        );
        assert!(catalog.store_matches("other").is_empty());
    }

    #[test]
    fn stepping_skips_headers_and_enter_falls_back_to_the_first_family() {
        let model = FontPickerModel::new(catalog(), Some("Beta"), vec!["Beta".to_owned()]);
        let rows = model.rows("", FontFilter::All);
        // 0 "Recent", 1 Beta, 2 "All fonts", 3 Alpha, 4 Beta, 5 Gamma.
        assert_eq!(rows.len(), 6);
        assert_eq!(rows.current_index(), Some(4));

        // The first step starts from the current family, and the walk skips
        // the headers on the way.
        assert_eq!(rows.step(None, 1), Some(5));
        assert_eq!(rows.step(None, -1), Some(3));
        assert_eq!(rows.step(Some(1), 1), Some(3));
        assert_eq!(rows.step(Some(3), -1), Some(1));
        // At either end the highlight stays where it was.
        assert_eq!(rows.step(Some(1), -1), Some(1));
        assert_eq!(rows.step(Some(5), 1), Some(5));
        // No step asked for, no step taken.
        assert_eq!(rows.step(Some(3), 0), Some(3));

        // Enter picks the highlighted family, else the first family.
        assert_eq!(rows.enter(Some(3)), Some("Alpha"));
        assert_eq!(rows.enter(None), Some("Beta"));
        // A highlight on a header is not a family: Enter falls back to the first.
        assert_eq!(rows.enter(Some(0)), Some("Beta"));

        // A store family can be entered: the caller downloads it.
        let model = FontPickerModel::new(
            FontCatalog::from_families(vec!["Alpha".to_owned()])
                .with_store("del", vec!["Delta".to_owned()]),
            None,
            Vec::new(),
        );
        let rows = model.rows("del", FontFilter::All);
        assert_eq!(rows.enter(Some(2)), Some("Delta"));

        // Nothing to step to or enter on an empty list.
        let empty = FontRows::default();
        assert_eq!(empty.step(None, 1), None);
        assert_eq!(empty.enter(None), None);
    }

    #[test]
    fn the_recent_list_is_capped_and_deduped_case_insensitively() {
        let mut recent = Vec::new();
        for family in ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"] {
            remember_family(&mut recent, family);
        }
        assert_eq!(recent.len(), RECENT_LIMIT);
        assert_eq!(recent.first().map(String::as_str), Some("j"));
        assert_eq!(recent.last().map(String::as_str), Some("c"));

        // A family already remembered moves to the front under the new
        // spelling, rather than being listed twice.
        let mut recent = vec!["Inter".to_owned(), "Mono".to_owned()];
        remember_family(&mut recent, "mono");
        assert_eq!(recent, ["mono", "Inter"]);
        remember_family(&mut recent, "Mono");
        assert_eq!(recent, ["Mono", "Inter"]);

        // The state remembers through the same rule.
        let mut state = FontPickerState::new();
        state.remember("Inter");
        state.remember("inter");
        assert_eq!(state.recent, ["inter"]);
    }

    #[test]
    fn the_style_menu_states_what_it_has_to_list() {
        let none = StyleMenu::of(None, None);
        assert_eq!(none, StyleMenu::NoFamily);
        assert_eq!(none.family(), None);
        assert!(none.rows().is_empty());
        assert_eq!(none.note(), Some("Pick one font family first"));

        let missing = StyleMenu::from_weights("Ghost", Vec::new(), None);
        assert_eq!(
            missing,
            StyleMenu::NotInstalled {
                family: "Ghost".to_owned()
            }
        );
        assert_eq!(missing.family(), Some("Ghost"));
        assert_eq!(missing.note(), Some("Font not installed"));

        let styles = StyleMenu::from_weights(
            "Inter",
            vec![("Regular".to_owned(), 400), ("Bold".to_owned(), 700)],
            Some("Bold"),
        );
        assert_eq!(styles.family(), Some("Inter"));
        assert_eq!(styles.note(), None);
        assert_eq!(
            styles.rows().to_vec(),
            [
                StyleRow {
                    style: "Regular".to_owned(),
                    weight: 400,
                    current: false,
                },
                StyleRow {
                    style: "Bold".to_owned(),
                    weight: 700,
                    current: true,
                },
            ]
        );
    }

    #[test]
    fn a_new_query_starts_the_highlight_again_and_the_filter_menu_steps_itself() {
        let mut state = FontPickerState::new();
        state.open();
        state.set_query("alp");
        state.set_highlight(Some(2));
        assert_eq!(state.highlight(), Some(2));
        state.push_str("ha");
        assert_eq!(state.query(), "alpha");
        assert_eq!(state.highlight(), None);
        state.backspace();
        assert_eq!(state.query(), "alph");

        state.toggle_filter();
        assert!(state.filter_open);
        assert_eq!(state.filter_highlight(), Some(0));
        state.step_filter(1);
        assert_eq!(state.filter_highlight(), Some(1));
        state.pick_filter();
        assert_eq!(state.filter(), FontFilter::InFile);
        assert!(!state.filter_open);
    }

    // ─── the window ──────────────────────────────────────────────────────

    /// The picker's host in a window: it holds the model and the state, and
    /// records the family the user picks.
    struct Picker {
        model: FontPickerModel,
        state: Rc<RefCell<FontPickerState>>,
        picked: Rc<RefCell<Vec<String>>>,
    }

    impl FontPickerHost for Picker {
        fn pick_family(&mut self, family: &str, _cx: &mut Context<Self>) {
            self.picked.borrow_mut().push(family.to_owned());
        }
    }

    impl Render for Picker {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            font_picker(
                &mut self.model,
                &self.state,
                300.0,
                window.scale_factor(),
                cx,
            )
        }
    }

    /// Draw the picker in the window.
    fn draw(window: &mut VisualTestContext, picker: &Entity<Picker>) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(400.0), px(600.0)),
            |_, _| picker.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_list_regrows_after_a_search_matches_nothing_and_the_search_field_stays_put(
        cx: &mut TestAppContext,
    ) {
        let state = Rc::new(RefCell::new(FontPickerState::new()));
        state.borrow_mut().open();
        let (picker, window) = crate::engine::ui::test_window(cx, {
            let state = Rc::clone(&state);
            move |_, _cx| Picker {
                model: FontPickerModel::new(
                    FontCatalog::from_families(vec!["Alpha".to_owned(), "Beta".to_owned()])
                        .with_store("q", Vec::new()),
                    None,
                    Vec::new(),
                ),
                state,
                picked: Rc::new(RefCell::new(Vec::new())),
            }
        });
        draw(window, &picker);

        let search = window
            .debug_bounds("font-picker-search")
            .expect("the search field is drawn");
        assert!(window.debug_bounds("font-picker-family-Alpha").is_some());
        assert!(window.debug_bounds("font-picker-family-Beta").is_some());

        let focus = state
            .borrow()
            .focus
            .clone()
            .expect("the search field made its focus handle");
        window.update(|window, cx| focus.focus(window, cx));

        // A query that matches nothing empties the list...
        window.simulate_keystrokes("q");
        window.run_until_parked();
        draw(window, &picker);
        assert!(window.debug_bounds("font-picker-family-Alpha").is_none());
        assert!(window.debug_bounds("font-picker-family-Beta").is_none());
        assert!(window.debug_bounds("font-picker-empty").is_some());
        assert_eq!(
            window.debug_bounds("font-picker-search"),
            Some(search),
            "the search field does not move when the list shrinks"
        );

        // ...and clearing it brings every family back, with the field still
        // where it was.
        window.simulate_keystrokes("backspace");
        window.run_until_parked();
        draw(window, &picker);
        assert!(window.debug_bounds("font-picker-family-Alpha").is_some());
        assert!(window.debug_bounds("font-picker-family-Beta").is_some());
        assert_eq!(
            window.debug_bounds("font-picker-search"),
            Some(search),
            "the search field does not move when the list grows again"
        );
    }
}
