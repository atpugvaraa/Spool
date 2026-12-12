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

use figcraft_doc::Document;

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
