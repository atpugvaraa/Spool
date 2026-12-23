//! Home recents: the projects opened lately, on the home screen.
//!
//! Ported from figcraft's `ui-egui/src/home/home_recents.rs`: the same rows,
//! order, labels, empty state, relative times and click behaviour, drawn with
//! GPUI instead of egui.
//!
//! # Where the data comes from
//!
//! Spool has no recent-projects store yet. The shell feeds the list as plain
//! data ([`RecentsModel`] of [`Shown`] rows); this module only sorts, filters
//! and draws it. When the store lands it fills the same type, and the panel
//! does not change.
//!
//! # The model
//!
//! 1:1 with the reference: [`Sort`] and [`SortKey`] order the files,
//! [`sorted`] applies it, [`filter`] is the home search, and [`ago`],
//! [`edited`] and [`date`] are the relative-time text. A file without the date
//! sorted by goes last either way round, and names compare without case.
//!
//! # Why the date conversion is here
//!
//! The reference formats dates with `chrono`, which the app does not depend
//! on, and this slice adds no dependency. [`date`] is therefore the standard
//! proleptic-Gregorian conversion from days since 1970, exact for every `u64`
//! seconds value, with the reference's "Mar 4, 2026" output and its tests.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::path::Path;
use std::rc::Rc;

use figcraft_doc::FileKind;
use gpui::{
    div, prelude::*, px, rgb, svg, AnyElement, ClickEvent, Context, FocusHandle, FontWeight,
    IntoElement, KeyDownEvent, SharedString,
};

use crate::theme;

/// Most recent files shown.
pub const SHOWN: usize = 12;

/// What the files are ordered by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortKey {
    /// A to Z, whatever the case.
    Name,
    /// When the file was made, where the platform keeps that.
    Created,
    /// When the file last changed.
    Modified,
}

impl SortKey {
    /// The sort menu, top to bottom.
    pub const ALL: [SortKey; 3] = [SortKey::Name, SortKey::Created, SortKey::Modified];

    /// The id the preferences and `ui.set` use.
    pub fn id(self) -> &'static str {
        match self {
            SortKey::Name => "name",
            SortKey::Created => "created",
            SortKey::Modified => "modified",
        }
    }

    pub fn parse(id: &str) -> Option<SortKey> {
        SortKey::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The sort menu's word for this key.
    pub fn label(self) -> &'static str {
        match self {
            SortKey::Name => "Alphabetical",
            SortKey::Created => "Date created",
            SortKey::Modified => "Last modified",
        }
    }
}

/// The order of the recent files: by what, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sort {
    pub key: SortKey,
    /// Newest first (Z to A by name).
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort::by(SortKey::Modified)
    }
}

impl Sort {
    /// `key` its usual way round: names A to Z, dates newest first.
    pub fn by(key: SortKey) -> Sort {
        Sort {
            key,
            descending: key != SortKey::Name,
        }
    }

    /// A header click on `key`: the other way round when it is the order
    /// already, else `key`'s usual way.
    pub fn clicked(self, key: SortKey) -> Sort {
        if self.key == key {
            Sort {
                key,
                descending: !self.descending,
            }
        } else {
            Sort::by(key)
        }
    }
}

/// How long ago `then` was at `now` (seconds since 1970): "just now", "5
/// minutes ago", "3 hours ago", "yesterday", "4 days ago", then the date.
///
/// A clock that went backwards reads as now, as the reference's saturating
/// subtraction does.
pub fn ago(now: u64, then: u64) -> String {
    let d = now.saturating_sub(then);
    match d {
        0..60 => "just now".into(),
        60..3600 => plural(d / 60, "minute"),
        3600..86_400 => plural(d / 3600, "hour"),
        86_400..172_800 => "yesterday".into(),
        172_800..604_800 => plural(d / 86_400, "day"),
        _ => date(then),
    }
}

/// "1 minute ago", "2 minutes ago": the reference's `trn` plural, in English.
fn plural(n: u64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// "Edited …" for a file last changed at `then`.
pub fn edited(now: u64, then: u64) -> String {
    format!("Edited {}", ago(now, then))
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// `secs` since 1970 as a date in UTC: "Mar 4, 2026".
///
/// The day count of any `u64` seconds value fits in `i64`
/// (`u64::MAX / 86_400` ≈ 2.1e14), so the conversion is always exact.
pub fn date(secs: u64) -> String {
    let days = i64::try_from(secs / 86_400).unwrap_or(i64::MAX);
    let (year, month, day) = civil_from_days(days);
    let name = MONTHS
        .get(month.saturating_sub(1) as usize)
        .copied()
        .unwrap_or("");
    format!("{name} {day}, {year}")
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day).
///
/// Howard Hinnant's `civil_from_days`, exact for every `i64` day count.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// What a file on disk says about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub exists: bool,
    /// Seconds since 1970.
    pub modified: Option<u64>,
    /// Where the platform keeps it.
    pub created: Option<u64>,
}

/// A recent file as the screen shows it.
#[derive(Clone, Debug)]
pub struct Shown {
    pub path: String,
    /// The file name without its folder.
    pub name: String,
    /// `None` until the shell has looked at the file.
    pub stat: Option<Stat>,
    /// A design file or a board.
    pub kind: FileKind,
}

impl Shown {
    /// A row for `path`, named without its extension like a document's name
    /// (the full path is the tooltip).
    pub fn new(path: &str, stat: Option<Stat>) -> Shown {
        let p = Path::new(path);
        let name = p
            .file_stem()
            .or_else(|| p.file_name())
            .map_or_else(|| path.to_string(), |f| f.to_string_lossy().into_owned());
        Shown {
            path: path.to_string(),
            name,
            stat,
            kind: FileKind::Design,
        }
    }

    /// The date `key` sorts by, when the shell knows it.
    pub fn date(&self, key: SortKey) -> Option<u64> {
        let s = self.stat?;
        match key {
            SortKey::Modified => s.modified,
            SortKey::Created => s.created,
            SortKey::Name => None,
        }
    }

    /// The line under the name: "Edited 3 hours ago", "File not found",
    /// nothing yet.
    pub fn detail(&self, now: u64) -> String {
        match self.stat {
            Some(Stat { exists: false, .. }) => "File not found".into(),
            Some(Stat {
                modified: Some(m), ..
            }) => edited(now, m),
            _ => String::new(),
        }
    }
}

/// `files` in `sort` order. Files without the date sorted by come last either
/// way round, in the order they had; names compare without regard to case.
pub fn sorted(mut files: Vec<Shown>, sort: Sort) -> Vec<Shown> {
    match sort.key {
        SortKey::Name => files.sort_by(|a, b| {
            let o = a
                .name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.path.cmp(&b.path));
            if sort.descending {
                o.reverse()
            } else {
                o
            }
        }),
        key => files.sort_by(|a, b| match (a.date(key), b.date(key)) {
            (Some(x), Some(y)) => {
                if sort.descending {
                    y.cmp(&x)
                } else {
                    x.cmp(&y)
                }
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }),
    }
    files
}

/// The files a home search shows: those whose path contains `query` (lower
/// case, as the search box hands it over) and that are not open already.
///
/// Everything when the query is empty, and nothing at all when nothing
/// matches: the section draws no heading then, as the reference's does.
pub fn filter(files: Vec<Shown>, query: &str, open: &[String]) -> Vec<Shown> {
    if query.is_empty() {
        return files;
    }
    files
        .into_iter()
        .filter(|f| f.path.to_lowercase().contains(query) && !open.iter().any(|p| p == &f.path))
        .collect()
}

/// The recent files as the shell hands them over.
#[derive(Clone, Debug, Default)]
pub struct RecentsModel {
    /// Every recent file, newest first as the store keeps them.
    pub files: Vec<Shown>,
    pub sort: Sort,
    /// Lower case, from the home search box.
    pub query: String,
    /// Paths open already; a search leaves them out.
    pub open: Vec<String>,
}

impl RecentsModel {
    /// The files the section draws, in order: at most [`SHOWN`] (every one
    /// while searching), filtered by the query, then sorted.
    pub fn visible(&self) -> Vec<Shown> {
        let searching = !self.query.is_empty();
        let files: Vec<Shown> = self
            .files
            .iter()
            .take(if searching { usize::MAX } else { SHOWN })
            .cloned()
            .collect();
        sorted(filter(files, &self.query, &self.open), self.sort)
    }

    /// Whether a search matched nothing, in which case the section draws
    /// nothing at all.
    pub fn search_empty(&self) -> bool {
        !self.query.is_empty() && self.visible().is_empty()
    }
}

// ---------------------------------------------------------------------------
// The drawing
// ---------------------------------------------------------------------------

/// The width of a date column in the table.
pub const DATE_W: f32 = 180.0;

/// What kind of file a row's mark says it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileMark {
    /// A design file.
    Design,
    /// A board.
    Board,
    /// An SVG.
    Svg,
    /// A picture.
    Image,
    /// Anything else.
    Page,
}

impl FileMark {
    /// The mark for `file`: its extension first, then what the shell read of
    /// it (a `.figcraft` file is a design or a board).
    pub fn of(file: &Shown) -> FileMark {
        let ext = Path::new(&file.path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        match ext.as_str() {
            "figcraft" | "fig" | "sketch" | "spool" => match file.kind {
                FileKind::Board => FileMark::Board,
                FileKind::Design => FileMark::Design,
            },
            "svg" => FileMark::Svg,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => FileMark::Image,
            _ => FileMark::Page,
        }
    }

    /// The glyph's SVG body on a 16×16 grid, painted `#000`: GPUI keeps the
    /// alpha and tints it with the element's text colour.
    pub fn body(self) -> &'static str {
        match self {
            // A pen nib with a hole, as figcraft draws its design-file mark.
            FileMark::Design => {
                "<path fill-rule=\"evenodd\" d=\"M8 1.8 11.2 8.2 8 14.2 4.8 8.2Z \
                 M8 6.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8Z\" fill=\"#000\"/>"
            }
            // A note with its bottom corner folded up.
            FileMark::Board => {
                "<path d=\"M3 2.5h10v7l-4 4H3Z\" fill=\"none\" stroke=\"#000\" \
                 stroke-width=\"1.2\" stroke-linejoin=\"round\"/>\
                 <path d=\"M9 13.5v-4h4\" fill=\"none\" stroke=\"#000\" \
                 stroke-width=\"1.2\" stroke-linejoin=\"round\"/>\
                 <path d=\"M5 6h6M5 8.5h4\" stroke=\"#000\" stroke-width=\"1.2\" \
                 stroke-linecap=\"round\"/>"
            }
            FileMark::Svg => {
                "<path d=\"M3 12.5 6 4 10 12 13 3.5\" stroke=\"#000\" stroke-width=\"1.1\" \
                 fill=\"none\" stroke-linejoin=\"round\"/>\
                 <rect x=\"1.5\" y=\"11\" width=\"3\" height=\"3\" fill=\"#000\"/>\
                 <rect x=\"11.5\" y=\"2\" width=\"3\" height=\"3\" fill=\"#000\"/>"
            }
            FileMark::Image => {
                "<rect x=\"2.5\" y=\"3.5\" width=\"11\" height=\"9\" rx=\"1\" stroke=\"#000\" \
                 stroke-width=\"1.1\" fill=\"none\"/>\
                 <path d=\"M2.5 11.5 6 8 9 11 10.5 9.5 13.5 12.5\" stroke=\"#000\" \
                 stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/>\
                 <circle cx=\"10.5\" cy=\"6.5\" r=\"1.1\" fill=\"#000\"/>"
            }
            FileMark::Page => {
                "<path d=\"M3.5 2.5h6l3 3v8h-9Z\" fill=\"none\" stroke=\"#000\" \
                 stroke-width=\"1.1\" stroke-linejoin=\"round\"/>\
                 <path d=\"M9.5 2.5v3h3\" fill=\"none\" stroke=\"#000\" \
                 stroke-width=\"1.1\" stroke-linejoin=\"round\"/>"
            }
        }
    }

    /// The glyph as a standalone SVG document on a 16×16 viewBox.
    pub fn glyph_svg(self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" width=\"16\" height=\"16\">{}</svg>",
            self.body()
        )
    }
}

/// A row's file-type mark: a 16-point rounded square with the glyph on it.
fn file_mark(mark: FileMark) -> impl IntoElement {
    let (bg, fg, glyph) = match mark {
        FileMark::Design | FileMark::Board => {
            (theme::tokens_now().accent, theme::tokens_now().bg, 10.0)
        }
        _ => (
            theme::tokens_now().hover,
            theme::tokens_now().text_secondary,
            12.0,
        ),
    };
    div()
        .w(px(16.0))
        .h(px(16.0))
        .flex_shrink_0()
        .rounded_sm()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(bg))
        .child(
            svg()
                .data(mark.glyph_svg().as_bytes())
                .w(px(glyph))
                .h(px(glyph))
                .text_color(rgb(fg)),
        )
}

/// The recent files' view state: the selected row and the keyboard focus.
#[derive(Default)]
pub struct RecentsState {
    /// The path of the selected row (a click, the arrow keys).
    pub selected: Option<String>,
    /// The keyboard focus the list takes; made once, when first drawn.
    focus: Option<FocusHandle>,
}

impl RecentsState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// The selected path, if there is one.
    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }
}

/// The keyboard focus the list takes, made once and kept: a focus handle
/// belongs to the window it was made in.
fn focus_of<T: RecentsHost>(state: &Rc<RefCell<RecentsState>>, cx: &mut Context<T>) -> FocusHandle {
    if let Some(focus) = state.borrow().focus.clone() {
        return focus;
    }
    let focus = cx.focus_handle();
    state.borrow_mut().focus = Some(focus.clone());
    focus
}

/// What a surface that hosts the Recent files section must be able to do.
///
/// The section draws and asks; the surface owns the engine and the
/// preferences. It never touches the document itself.
pub trait RecentsHost: Sized + 'static {
    /// Open the recent file at `path`.
    fn open_recent(&mut self, path: &str, cx: &mut Context<Self>);
    /// The order the list should use from now on (a header click).
    fn set_recents_sort(&mut self, sort: Sort, cx: &mut Context<Self>);
}

/// The Recent files section: its heading and the sortable table of files.
///
/// Nothing at all when a search matched nothing ([`RecentsModel::search_empty`]),
/// as the reference draws no section then.
pub fn section<T: RecentsHost>(
    model: &RecentsModel,
    state: &Rc<RefCell<RecentsState>>,
    now: u64,
    cx: &mut Context<T>,
) -> AnyElement {
    if model.search_empty() {
        return div().into_any_element();
    }
    let files = model.visible();
    // The selection is a row the list still shows: a file gone from it is
    // gone from the selection too.
    {
        let mut state = state.borrow_mut();
        if state
            .selected
            .as_ref()
            .is_some_and(|s| !files.iter().any(|f| &f.path == s))
        {
            state.selected = None;
        }
    }
    let focus = focus_of(state, cx);
    let column = div()
        .flex()
        .flex_col()
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("Recent files"),
        );
    if files.is_empty() {
        return column
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("No recent files"),
            )
            .into_any_element();
    }
    column
        .child(list(&files, model, state, &focus, now, cx))
        .into_any_element()
}

/// The table: Name, Last modified and Created (where the platform keeps it)
/// headers that sort, and a row per file. The list takes the keyboard: Up and
/// Down move the selection, Enter opens it.
fn list<T: RecentsHost>(
    files: &[Shown],
    model: &RecentsModel,
    state: &Rc<RefCell<RecentsState>>,
    focus: &FocusHandle,
    now: u64,
    cx: &mut Context<T>,
) -> AnyElement {
    let sort = model.sort;
    let with_created = files
        .iter()
        .any(|f| f.stat.is_some_and(|s| s.created.is_some()));
    let key_paths: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let key_state = Rc::clone(state);
    let mut table = div()
        .id("home-recents-list")
        .flex()
        .flex_col()
        .w_full()
        .track_focus(focus)
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            on_list_key(host, event, &key_paths, &key_state, cx);
        }))
        .child(header(sort, with_created, cx));
    for file in files {
        table = table.child(row(file, state, focus, now, with_created, cx));
    }
    table.into_any_element()
}

/// One keystroke in the list: Up and Down move the selection (wrapping never,
/// stopping at the ends), Enter opens it.
fn on_list_key<T: RecentsHost>(
    host: &mut T,
    event: &KeyDownEvent,
    paths: &[String],
    state: &Rc<RefCell<RecentsState>>,
    cx: &mut Context<T>,
) {
    let keystroke = &event.keystroke;
    if keystroke.modifiers.platform || keystroke.modifiers.control || keystroke.modifiers.alt {
        return;
    }
    let mut state = state.borrow_mut();
    match keystroke.key.as_str() {
        "up" | "down" => {
            if paths.is_empty() {
                return;
            }
            let at = state
                .selected
                .as_ref()
                .and_then(|s| paths.iter().position(|p| p == s));
            let next = match (keystroke.key.as_str(), at) {
                ("down", Some(i)) => (i + 1).min(paths.len() - 1),
                ("down", None) => 0,
                ("up", Some(i)) => i.saturating_sub(1),
                ("up", None) => paths.len() - 1,
                _ => return,
            };
            state.selected = Some(paths[next].clone());
        }
        "enter" => {
            let Some(path) = state.selected.clone() else {
                return;
            };
            drop(state);
            host.open_recent(&path, cx);
            cx.stop_propagation();
            return;
        }
        _ => return,
    }
    drop(state);
    cx.stop_propagation();
    cx.notify();
}

/// The table's header: one cell per column, each sorting by its column (the
/// current column the other way round).
fn header<T: RecentsHost>(sort: Sort, with_created: bool, cx: &mut Context<T>) -> impl IntoElement {
    let mut columns: Vec<(SortKey, &'static str)> = vec![
        (SortKey::Name, "Name"),
        (SortKey::Modified, "Last modified"),
    ];
    if with_created {
        columns.push((SortKey::Created, "Created"));
    }
    let mut row = div()
        .flex()
        .items_center()
        .h(px(32.0))
        .w_full()
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border));
    for (i, (key, label)) in columns.iter().enumerate() {
        let key = *key;
        let on = sort.key == key;
        let mut cell = div()
            .id(SharedString::from(format!(
                "home-recents-header-{}",
                key.id()
            )))
            .h_full()
            .flex()
            .items_center()
            .px(px(12.0))
            .cursor_pointer()
            .text_size(px(11.0))
            .text_color(rgb(if on {
                theme::tokens_now().text
            } else {
                theme::tokens_now().text_secondary
            }))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(i == 0, |d| d.flex_1())
            .when(i > 0, |d| d.w(px(DATE_W)))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.set_recents_sort(sort.clicked(key), cx);
            }))
            .child(*label);
        if on {
            cell = cell.child(
                div()
                    .ml(px(4.0))
                    .text_size(px(9.0))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(if sort.descending { "▾" } else { "▴" }),
            );
        }
        row = row.child(cell);
    }
    row
}

/// One file's row: its mark, its name, and a date per date column.
fn row<T: RecentsHost>(
    file: &Shown,
    state: &Rc<RefCell<RecentsState>>,
    focus: &FocusHandle,
    now: u64,
    with_created: bool,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let selected = state.borrow().selected.as_deref() == Some(file.path.as_str());
    let path = file.path.clone();
    let click_path = path.clone();
    let click_state = Rc::clone(state);
    let click_focus = focus.clone();
    let aux_path = path;
    let aux_state = Rc::clone(state);
    let aux_focus = focus.clone();
    let mut out = div()
        .id(SharedString::from(format!("home-recent-{}", file.path)))
        .flex()
        .items_center()
        .h(px(44.0))
        .w_full()
        .cursor_pointer()
        .when(selected, |d| d.bg(rgb(theme::tokens_now().selected_row)))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, event: &ClickEvent, window, cx| {
            click_state.borrow_mut().selected = Some(click_path.clone());
            click_focus.focus(window, cx);
            if event.click_count() >= 2 {
                host.open_recent(&click_path, cx);
            }
            cx.notify();
        }))
        .on_aux_click(cx.listener(move |_host, _event, window, cx| {
            aux_state.borrow_mut().selected = Some(aux_path.clone());
            aux_focus.focus(window, cx);
            cx.notify();
        }))
        .child(
            div()
                .w(px(40.0))
                .flex_shrink_0()
                .flex()
                .justify_center()
                .child(file_mark(FileMark::of(file))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(file.name.clone()),
        )
        .child(date_view(file, SortKey::Modified, now));
    if with_created {
        out = out.child(date_view(file, SortKey::Created, now));
    }
    out
}

/// A file's Last modified or Created cell in the table.
pub fn date_cell(file: &Shown, key: SortKey, now: u64) -> String {
    match file.stat {
        Some(Stat { exists: false, .. }) if key == SortKey::Modified => "File not found".into(),
        Some(s) => match key {
            SortKey::Modified => s.modified,
            _ => s.created,
        }
        .map(|then| ago(now, then))
        .unwrap_or_default(),
        None => String::new(),
    }
}

/// A date cell, drawn at the column's width.
fn date_view(file: &Shown, key: SortKey, now: u64) -> impl IntoElement {
    div()
        .w(px(DATE_W))
        .flex_shrink_0()
        .px(px(12.0))
        .truncate()
        .text_size(px(11.5))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(date_cell(file, key, now))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A row for `/p/<name>.spool`, modified at `modified`.
    fn file(name: &str, modified: Option<u64>) -> Shown {
        Shown::new(
            &format!("/p/{name}.spool"),
            Some(Stat {
                exists: true,
                modified,
                created: None,
            }),
        )
    }

    fn names(files: &[Shown]) -> Vec<&str> {
        files.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn the_relative_time_has_boundaries_and_singulars() {
        let now = 1_000_000_000;
        assert_eq!(ago(now, now), "just now");
        assert_eq!(ago(now, now - 59), "just now", "59 seconds is still now");
        assert_eq!(ago(now, now - 60), "1 minute ago", "singular at one");
        assert_eq!(ago(now, now - 120), "2 minutes ago", "plural after");
        assert_eq!(ago(now, now - 3600), "1 hour ago");
        assert_eq!(ago(now, now - 86_400), "yesterday");
        assert_eq!(ago(now, now - 172_800), "2 days ago");
        assert_eq!(
            ago(now, now - 604_800),
            date(now - 604_800),
            "a week in, the date replaces the distance"
        );
        assert_eq!(
            ago(now, now + 500),
            "just now",
            "a clock that went backwards"
        );
        assert_eq!(edited(now, now), "Edited just now");
    }

    #[test]
    fn dates_are_utc_and_exact_to_the_end_of_u64() {
        assert_eq!(date(0), "Jan 1, 1970");
        assert_eq!(date(86_400), "Jan 2, 1970");
        assert_eq!(date(951_782_400), "Feb 29, 2000", "a leap day");
        assert_eq!(
            date(u64::MAX),
            "Nov 9, 584554051223",
            "the largest day count still converts exactly"
        );
    }

    #[test]
    fn dates_sort_newest_first_and_names_a_to_z() {
        let files = vec![file("b", Some(1)), file("c", Some(3)), file("a", Some(2))];
        assert_eq!(
            names(&sorted(files.clone(), Sort::by(SortKey::Modified))),
            ["c", "a", "b"],
            "newest first by default"
        );
        assert_eq!(
            names(&sorted(files.clone(), Sort::by(SortKey::Name))),
            ["a", "b", "c"]
        );
        let mut flipped = Sort::by(SortKey::Name);
        flipped.descending = true;
        assert_eq!(names(&sorted(files, flipped)), ["c", "b", "a"]);
        // A file whose date is unknown goes last either way round.
        let mixed = vec![file("z", None), file("y", Some(1))];
        for descending in [false, true] {
            let sort = Sort {
                key: SortKey::Modified,
                descending,
            };
            assert_eq!(names(&sorted(mixed.clone(), sort)), ["y", "z"]);
        }
    }

    #[test]
    fn a_header_click_flips_only_its_own_column() {
        let default = Sort::default();
        assert_eq!(default, Sort::by(SortKey::Modified));
        assert!(default.descending, "dates start newest first");
        let flipped = default.clicked(SortKey::Modified);
        assert_eq!(flipped.key, SortKey::Modified);
        assert!(!flipped.descending, "the same column flips");
        let switched = flipped.clicked(SortKey::Name);
        assert_eq!(
            switched,
            Sort::by(SortKey::Name),
            "another column starts usual"
        );
        assert!(!switched.descending, "names start A to Z");
        assert_eq!(SortKey::parse("created"), Some(SortKey::Created));
        assert_eq!(SortKey::parse("nope"), None);
    }

    #[test]
    fn filtering_matches_the_path_and_leaves_out_open_files() {
        let files = vec![
            Shown::new("/a/one.spool", None),
            Shown::new("/b/two.spool", None),
        ];
        let one = filter(files.clone(), "one", &[]);
        assert_eq!(names(&one), ["one"]);
        assert_eq!(
            filter(files.clone(), "", &["/b/two.spool".to_owned()]).len(),
            2,
            "an empty query shows everything, open or not"
        );
        assert!(
            filter(files, "two", &["/b/two.spool".to_owned()]).is_empty(),
            "an open file is left out of a search"
        );
    }

    #[test]
    fn the_model_shows_at_most_twelve_until_searching() {
        let files = (0..20)
            .map(|i| Shown::new(&format!("/p/project{i}.spool"), None))
            .collect();
        let model = RecentsModel {
            files,
            ..RecentsModel::default()
        };
        assert_eq!(model.visible().len(), SHOWN);
        assert!(!model.search_empty(), "no query is not an empty search");
        let searching = RecentsModel {
            query: "project".to_owned(),
            ..model.clone()
        };
        assert_eq!(searching.visible().len(), 20, "a search looks at them all");
        let nothing = RecentsModel {
            query: "zzz".to_owned(),
            ..model
        };
        assert!(nothing.search_empty(), "nothing matched");
        assert!(nothing.visible().is_empty());
    }

    #[test]
    fn a_row_knows_its_detail_and_its_name() {
        let now = 1_000_000;
        assert_eq!(
            Shown::new("/p/thing.spool", None).name,
            "thing",
            "named without its extension"
        );
        let missing = Shown::new(
            "/p/gone.spool",
            Some(Stat {
                exists: false,
                modified: Some(now - 60),
                created: None,
            }),
        );
        assert_eq!(missing.detail(now), "File not found");
        let edited = file("edited", Some(now - 60));
        assert_eq!(edited.detail(now), "Edited 1 minute ago");
        assert_eq!(file("unknown", None).detail(now), "", "nothing known yet");
    }
}
