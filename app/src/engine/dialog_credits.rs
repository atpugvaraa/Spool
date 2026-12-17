//! The Credits dialog: the people and projects behind the editor.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/credits.rs`: the model (the
//! types, the ordering and the formatting) and the dialog that draws it (the
//! Contributors and Models tabs, the toolbar, the grab bag and the tables).
//!
//! # The tables
//!
//! figcraft generates them at build time: `ui-egui/build.rs` bakes
//! `contributors.json` and `people.toml` into static Rust tables. Spool has no
//! build script for this, so the same tables are written out below from the
//! vendored `vendor/figcraft/contributors/contributors.json`, and
//! [`tests::the_static_tables_match_contributors_json`] re-reads that JSON and
//! fails if they drift.
//!
//! # The words
//!
//! figcraft passes every label through its i18n. Spool's UI is English-only
//! for now (as in `dialog_find.rs`), so the reference's `tr(..)` strings are
//! plain literals here, with the text unchanged.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, SharedString, Stateful, TextRun, Window};

use crate::theme;

/// One person credited in the About window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contributor {
    pub login: &'static str,
    pub display_name: Option<&'static str>,
    pub real_name: Option<&'static str>,
    pub prs: u64,
    pub commits: u64,
    pub lines_added: u64,
    pub lines_deleted: u64,
    pub binary_added: u64,
    pub binary_deleted: u64,
    /// ISO 8601 UTC; empty for someone credited only through a merged PR.
    pub first_commit: &'static str,
    pub last_commit: &'static str,
}

/// One AI model credited in Co-Authored-By trailers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub company: &'static str,
    pub model: &'static str,
    pub version: &'static str,
    pub commits: u64,
    pub lines_added: u64,
    pub lines_deleted: u64,
}

/// The commits every contributor and model count adds up to.
pub static TOTAL_COMMITS: u64 = 82;

/// Everyone credited, from `contributors.json`.
pub static CONTRIBUTORS: &[Contributor] = &[
    Contributor {
        login: "echelon",
        display_name: None,
        real_name: None,
        prs: 0,
        commits: 25,
        lines_added: 52057,
        lines_deleted: 2673,
        binary_added: 20,
        binary_deleted: 0,
        first_commit: "2026-10-09T15:38:50Z",
        last_commit: "2026-10-09T18:17:22Z",
    },
    Contributor {
        login: "bflatastic",
        display_name: None,
        real_name: None,
        prs: 57,
        commits: 57,
        lines_added: 31774,
        lines_deleted: 3537,
        binary_added: 0,
        binary_deleted: 0,
        first_commit: "2026-10-09T19:05:58Z",
        last_commit: "2026-10-10T01:04:13Z",
    },
];

/// The models credited, from `contributors.json`.
pub static MODELS: &[Model] = &[Model {
    company: "Anthropic",
    model: "Claude Opus",
    version: "5.5",
    commits: 81,
    lines_added: 83824,
    lines_deleted: 6210,
}];

/// Which name to show. Display and real names fall back to the `@username`
/// when not given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NameMode {
    #[default]
    Username,
    DisplayName,
    RealName,
}

impl NameMode {
    /// Every mode, in the order the dialog offers them.
    pub const ALL: [NameMode; 3] = [
        NameMode::Username,
        NameMode::DisplayName,
        NameMode::RealName,
    ];

    /// The mode's word, as the name toggle shows it.
    pub fn label(self) -> &'static str {
        match self {
            NameMode::Username => "Username",
            NameMode::DisplayName => "Display name",
            NameMode::RealName => "Real name",
        }
    }
}

/// What the Contributors list is ordered by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    Name,
    Prs,
    Commits,
    LinesAdded,
    LinesDeleted,
    LinesDelta,
    BinaryAdded,
    BinaryDeleted,
    #[default]
    FirstCommit,
    LastCommit,
}

impl SortKey {
    /// Every key, in table-column order (the name column first).
    pub const ALL: [SortKey; 10] = [
        SortKey::Name,
        SortKey::Prs,
        SortKey::Commits,
        SortKey::LinesAdded,
        SortKey::LinesDeleted,
        SortKey::LinesDelta,
        SortKey::BinaryAdded,
        SortKey::BinaryDeleted,
        SortKey::FirstCommit,
        SortKey::LastCommit,
    ];

    /// Menu label and table header.
    pub fn label(self) -> (&'static str, &'static str) {
        match self {
            SortKey::Name => ("Name (A–Z)", "Name"),
            SortKey::Prs => ("Merged PRs", "PRs"),
            SortKey::Commits => ("Commits", "Commits"),
            SortKey::LinesAdded => ("Lines added", "+LOC"),
            SortKey::LinesDeleted => ("Lines deleted", "−LOC"),
            SortKey::LinesDelta => ("Line delta", "ΔLOC"),
            SortKey::BinaryAdded => ("Binary assets added", "+Bin"),
            SortKey::BinaryDeleted => ("Binary assets removed", "−Bin"),
            SortKey::FirstCommit => ("First commit", "First"),
            SortKey::LastCommit => ("Last commit", "Last"),
        }
    }

    /// Names and dates read naturally oldest/A first; counts read biggest
    /// first.
    pub fn default_ascending(self) -> bool {
        matches!(
            self,
            SortKey::Name | SortKey::FirstCommit | SortKey::LastCommit
        )
    }

    /// Counts line up on the right of their column; names and dates read from
    /// the left.
    pub fn numeric(self) -> bool {
        !self.default_ascending()
    }

    /// The table cell for `c` (the name column shows `c.name(..)` as a link
    /// instead).
    pub fn cell(self, c: &Contributor) -> String {
        match self {
            SortKey::Name => c.login.to_string(),
            SortKey::Prs => group(c.prs),
            SortKey::Commits => group(c.commits),
            SortKey::LinesAdded => group(c.lines_added),
            SortKey::LinesDeleted => group(c.lines_deleted),
            SortKey::LinesDelta => signed(c.lines_delta()),
            SortKey::BinaryAdded => group(c.binary_added),
            SortKey::BinaryDeleted => group(c.binary_deleted),
            SortKey::FirstCommit => day(c.first_commit).to_string(),
            SortKey::LastCommit => day(c.last_commit).to_string(),
        }
    }
}

impl Contributor {
    /// The name to show in `mode`, falling back to `@login`.
    pub fn name(&self, mode: NameMode) -> String {
        let chosen = match mode {
            NameMode::Username => None,
            NameMode::DisplayName => self.display_name,
            NameMode::RealName => self.real_name,
        };
        chosen.map_or_else(|| format!("@{}", self.login), str::to_string)
    }

    /// Added minus deleted lines, in a width that cannot overflow.
    pub fn lines_delta(&self) -> i128 {
        i128::from(self.lines_added) - i128::from(self.lines_deleted)
    }

    /// One line with everything we know, for tooltips.
    pub fn summary(&self) -> String {
        format!(
            "@{}: {} PRs, {} commits, +{} / −{} lines (Δ {}), +{} / −{} binary assets, {} – {}",
            self.login,
            group(self.prs),
            group(self.commits),
            group(self.lines_added),
            group(self.lines_deleted),
            signed(self.lines_delta()),
            group(self.binary_added),
            group(self.binary_deleted),
            day(self.first_commit),
            day(self.last_commit),
        )
    }
}

/// Alphabetical key: case-insensitive, ignoring the `@` of usernames.
fn name_key(name: &str) -> String {
    name.trim_start_matches('@').to_lowercase()
}

fn compare(a: &Contributor, b: &Contributor, mode: NameMode, key: SortKey) -> Ordering {
    match key {
        SortKey::Name => name_key(&a.name(mode)).cmp(&name_key(&b.name(mode))),
        SortKey::Prs => a.prs.cmp(&b.prs),
        SortKey::Commits => a.commits.cmp(&b.commits),
        SortKey::LinesAdded => a.lines_added.cmp(&b.lines_added),
        SortKey::LinesDeleted => a.lines_deleted.cmp(&b.lines_deleted),
        SortKey::LinesDelta => a.lines_delta().cmp(&b.lines_delta()),
        SortKey::BinaryAdded => a.binary_added.cmp(&b.binary_added),
        SortKey::BinaryDeleted => a.binary_deleted.cmp(&b.binary_deleted),
        // A PR-only contributor (no commit date) sorts after everyone with a
        // date.
        SortKey::FirstCommit => dated(a.first_commit).cmp(&dated(b.first_commit)),
        SortKey::LastCommit => dated(a.last_commit).cmp(&dated(b.last_commit)),
    }
}

fn dated(d: &str) -> (bool, &str) {
    (d.is_empty(), d)
}

/// Contributors in display order. Ties fall back to the name (A–Z) so the
/// order is stable.
pub fn sorted(
    list: &[Contributor],
    mode: NameMode,
    key: SortKey,
    ascending: bool,
) -> Vec<&Contributor> {
    let mut v: Vec<&Contributor> = list.iter().collect();
    v.sort_by(|a, b| {
        let o = compare(a, b, mode, key);
        let o = if ascending { o } else { o.reverse() };
        o.then_with(|| compare(a, b, mode, SortKey::Name))
            .then_with(|| a.login.cmp(b.login))
    });
    v
}

/// `n` with thousands separators.
pub fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `n` with a sign and thousands separators, using the typographic minus.
pub fn signed(n: i128) -> String {
    let g = group(u64::try_from(n.unsigned_abs()).unwrap_or(u64::MAX));
    if n < 0 {
        format!("−{g}")
    } else {
        format!("+{g}")
    }
}

/// The date part of an ISO 8601 timestamp, or an em dash when there is none.
pub fn day(iso: &str) -> &str {
    if iso.is_empty() {
        "—"
    } else {
        iso.get(..10).unwrap_or(iso)
    }
}

/// The Contributors view as the dialog keeps it: names, sort, direction and
/// list style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub names: NameMode,
    pub key: SortKey,
    pub ascending: bool,
    pub table: bool,
}

impl Default for View {
    fn default() -> Self {
        View {
            names: NameMode::Username,
            key: SortKey::FirstCommit,
            ascending: true,
            table: false,
        }
    }
}

/// Share of all commits, whole percent; a model with any commits never reads
/// "0%".
pub fn percent(commits: u64, total: u64) -> String {
    let p = 100.0 * commits as f64 / total.max(1) as f64;
    if commits > 0 && p < 0.5 {
        "<1%".into()
    } else {
        format!("{:.0}%", p.min(100.0))
    }
}

/// The Models table's column heads, left to right.
pub const MODEL_HEADS: [&str; 6] = [
    "Company",
    "Model",
    "Version",
    "Commits",
    "% of all commits",
    "Lines +/−",
];

/// The Models table's cells for `m`, column by column; counts are the last
/// three.
pub fn model_cells(m: &Model, total: u64) -> [String; 6] {
    [
        m.company.to_string(),
        m.model.to_string(),
        m.version.to_string(),
        group(m.commits),
        percent(m.commits, total),
        format!("+{} / −{}", group(m.lines_added), group(m.lines_deleted)),
    ]
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// The About window's credits tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CreditsTab {
    /// The people who wrote the editor.
    #[default]
    Contributors,
    /// The AI models that helped.
    Models,
}

impl CreditsTab {
    /// Every tab, in the order the strip offers them.
    pub const ALL: [CreditsTab; 2] = [CreditsTab::Contributors, CreditsTab::Models];

    /// The tab's word.
    pub fn label(self) -> &'static str {
        match self {
            CreditsTab::Contributors => "Contributors",
            CreditsTab::Models => "Models",
        }
    }
}

/// The dialog's own state: whether it is open, which tab is in front, and how
/// the Contributors list is shown.
///
/// Presentation only: never in the document.
#[derive(Clone, Debug, PartialEq)]
pub struct CreditsState {
    /// Whether the dialog is open.
    pub open: bool,
    /// The tab in front.
    pub tab: CreditsTab,
    /// The Contributors view: names, sort, direction and list style.
    pub view: View,
    /// Whether the sort menu is open.
    pub sort_menu: bool,
}

impl Default for CreditsState {
    fn default() -> Self {
        Self {
            open: false,
            tab: CreditsTab::Contributors,
            view: View::default(),
            sort_menu: false,
        }
    }
}

impl CreditsState {
    /// The state a dialog starts in: closed, on the Contributors tab.
    pub fn new() -> Self {
        Self::default()
    }

    /// Open the dialog.
    pub fn show(&mut self) {
        self.open = true;
    }

    /// Close the dialog, and the menu it had open.
    pub fn hide(&mut self) {
        self.open = false;
        self.sort_menu = false;
    }

    /// Whether the dialog is open.
    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// The shared state a surface holds for the dialog.
pub type CreditsHandle = Rc<RefCell<CreditsState>>;

/// What a surface hosting the Credits dialog must be able to do.
pub trait CreditsHost: Sized + 'static {
    /// Close the dialog.
    fn close_credits(&mut self, cx: &mut Context<Self>);

    /// Open a link from the credits.
    ///
    /// The host owns it rather than the drawing: a platform with no browser
    /// can decline, and a test can see the URL. The default hands it to the
    /// platform.
    fn open_credits_link(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.open_url(url);
    }
}

/// The dialog's width: figcraft's `ABOUT_WIDTH`.
const DIALOG_W: f32 = 660.0;
/// The text size of the tabs, the tables and their headers.
const TEXT_PX: f32 = 11.0;
/// The height of the Contributors list, grab bag or table, header included.
const LIST_HEIGHT: f32 = 320.0;
/// The height of a table's header row.
const TABLE_HEADER_H: f32 = 24.0;
/// The height of a table's rows.
const TABLE_ROW_H: f32 = 22.0;
/// Room kept for the sort arrow in every header, so columns do not move when
/// the sort does.
const SORT_ARROW_W: f32 = 12.0;
/// Padding inside a cell, on each side.
const CELL_PAD: f32 = 6.0;
/// The narrowest the name column may be.
const NAME_MIN_W: f32 = 110.0;

/// The width of `text` at the table's text size.
///
/// The font is the window's own, so the measurement is of what will be drawn:
/// GPUI has no grid layout, so a table's columns are measured here.
fn text_width(window: &mut Window, text: &str) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: rgb(theme::tokens_now().text).into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(TEXT_PX),
        &[run],
        None,
    );
    f32::from(line.width())
}

/// A column's width: its widest cell, or its header plus the sort arrow's
/// room, so no column changes width when the sort or the rows change.
fn column_width<'a>(
    window: &mut Window,
    header: &str,
    cells: impl Iterator<Item = &'a str>,
) -> f32 {
    let widest = cells.map(|c| text_width(window, c)).fold(0.0, f32::max);
    let head = text_width(window, header) + SORT_ARROW_W;
    (widest.max(head) + 2.0 * CELL_PAD).ceil()
}

/// The width of each Contributors column; the name column (`None`) takes what
/// the others leave.
fn contributor_widths(window: &mut Window, list: &[&Contributor]) -> Vec<Option<f32>> {
    SortKey::ALL
        .iter()
        .map(|&k| {
            let cells: Vec<String> = list.iter().map(|c| k.cell(c)).collect();
            (k != SortKey::Name)
                .then(|| column_width(window, k.label().1, cells.iter().map(String::as_str)))
        })
        .collect()
}

/// The width of each Models column; the model name (`None`) takes the spare
/// width.
fn model_widths(window: &mut Window, rows: &[[String; 6]]) -> Vec<Option<f32>> {
    MODEL_HEADS
        .iter()
        .enumerate()
        .map(|(i, h)| {
            (i != 1).then(|| {
                column_width(
                    window,
                    h,
                    rows.iter().filter_map(|r| r.get(i)).map(String::as_str),
                )
            })
        })
        .collect()
}

/// A quiet label before a group of controls.
fn toolbar_label(text: &'static str) -> Div {
    div()
        .text_size(px(TEXT_PX))
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text)
}

/// A quiet note, for an empty table.
fn note(text: &'static str) -> Div {
    div()
        .text_size(px(TEXT_PX))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text)
}

/// One small text button: quiet until hovered, lit when it is the choice.
fn choice<T: CreditsHost>(
    id: SharedString,
    label: String,
    active: bool,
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
        .text_size(px(TEXT_PX))
        .text_color(rgb(if active {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .bg(rgb(if active {
            theme::tokens_now().hover
        } else {
            theme::tokens_now().field
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label)
        .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)))
}

/// One tab of the strip: the current one highlighted.
fn tab_button<T: CreditsHost>(
    tab: CreditsTab,
    active: bool,
    state: &CreditsHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let shared = Rc::clone(state);
    let id = format!("credits-tab-{}", tab.label());
    let debug = id.clone();
    let mut button = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_size(px(12.0))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if active {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(tab.label().to_owned())
        .on_click(cx.listener(move |_host, _, _, cx| {
            let mut state = shared.borrow_mut();
            state.tab = tab;
            state.sort_menu = false;
            cx.notify();
        }));
    if active {
        button = button.bg(rgb(theme::tokens_now().hover));
    }
    button
}

/// The dialog's close button.
fn close_button<T: CreditsHost>(cx: &mut Context<T>) -> Stateful<Div> {
    div()
        .id("credits-close")
        .debug_selector(|| "credits-close".to_owned())
        .text_size(px(12.0))
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .cursor_pointer()
        .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
        .child("×")
        .on_click(cx.listener(|host, _, _, cx| host.close_credits(cx)))
}

/// The card's header: the dialog's name and its close button.
fn header<T: CreditsHost>(cx: &mut Context<T>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child("About Spool"),
        )
        .child(close_button(cx))
}

/// The Credits dialog: the people and the AI models behind the editor.
///
/// figcraft draws these as the Contributors and Models tabs of its About
/// window. Nothing is drawn when the dialog is closed, so a surface can mount
/// it unconditionally in its overlay pass.
///
/// `window` is the drawing surface: GPUI has no grid layout, so the tables
/// measure their columns with its text system.
pub fn credits_dialog<T: CreditsHost>(
    state: &CreditsHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    if !state.borrow().is_open() {
        return div().into_any_element();
    }
    let tab = state.borrow().tab;
    let mut card = div()
        .id("credits-dialog")
        .debug_selector(|| "credits-dialog".to_owned())
        .absolute()
        .left(px(160.0))
        .top(px(80.0))
        .w(px(DIALOG_W))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    card = card.child(header(cx));
    let mut strip = div().flex().items_center().gap(px(2.0));
    for each in CreditsTab::ALL {
        strip = strip.child(tab_button(each, each == tab, state, cx));
    }
    card = card.child(strip);
    card = card.child(match tab {
        CreditsTab::Contributors => contributors_body(state, window, cx),
        CreditsTab::Models => models_body(window),
    });
    card.into_any_element()
}

/// The Contributors tab: the toolbar, the counted line, and the list.
fn contributors_body<T: CreditsHost>(
    state: &CreditsHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let (view, sort_menu) = {
        let state = state.borrow();
        (state.view, state.sort_menu)
    };
    let list = sorted(CONTRIBUTORS, view.names, view.key, view.ascending);

    let mut body = div().flex().flex_col().gap_2();
    body = body.child(toolbar(state, view, sort_menu, cx));
    if sort_menu {
        body = body.child(sort_menu_box(state, view, cx));
    }
    body = body.child(
        div()
            .debug_selector(|| "credits-counts".to_owned())
            .text_size(px(TEXT_PX))
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(format!(
                "Contributors: {} · Commits: {}",
                group(list.len() as u64),
                group(TOTAL_COMMITS)
            )),
    );
    body = body.child(div().h(px(1.0)).w_full().bg(rgb(theme::BORDER_SOFT)));
    body = body.child(if list.is_empty() {
        note("No contributor data was built into this copy.").into_any_element()
    } else if view.table {
        contributors_table(&list, view, state, window, cx)
    } else {
        grab_bag(&list, view.names, cx).into_any_element()
    });
    body.into_any_element()
}

/// The Contributors toolbar: names, sort, direction, and list style.
fn toolbar<T: CreditsHost>(
    state: &CreditsHandle,
    view: View,
    sort_menu: bool,
    cx: &mut Context<T>,
) -> Div {
    let mut bar = div().flex().flex_wrap().items_center().gap_1();
    bar = bar.child(toolbar_label("Show"));
    for mode in NameMode::ALL {
        let shared = Rc::clone(state);
        bar = bar.child(choice(
            SharedString::from(format!("credits-names-{}", mode.label())),
            mode.label().to_owned(),
            view.names == mode,
            move |_host, cx| {
                shared.borrow_mut().view.names = mode;
                cx.notify();
            },
            cx,
        ));
    }
    bar = bar.child(div().w(px(8.0)));
    bar = bar.child(toolbar_label("Sort"));
    {
        let shared = Rc::clone(state);
        let (long, _) = view.key.label();
        bar = bar.child(choice(
            "credits-sort".into(),
            format!("{long} {}", if sort_menu { "▾" } else { "▸" }),
            sort_menu,
            move |_host, cx| {
                let mut state = shared.borrow_mut();
                state.sort_menu = !state.sort_menu;
                cx.notify();
            },
            cx,
        ));
    }
    {
        let shared = Rc::clone(state);
        bar = bar.child(choice(
            "credits-reverse".into(),
            if view.ascending { "↑" } else { "↓" }.to_owned(),
            false,
            move |_host, cx| {
                let mut state = shared.borrow_mut();
                state.view.ascending = !state.view.ascending;
                cx.notify();
            },
            cx,
        ));
    }
    bar = bar.child(div().w(px(8.0)));
    for (table, label) in [(false, "Grab bag"), (true, "Table")] {
        let shared = Rc::clone(state);
        bar = bar.child(choice(
            SharedString::from(format!("credits-view-{label}")),
            label.to_owned(),
            view.table == table,
            move |_host, cx| {
                shared.borrow_mut().view.table = table;
                cx.notify();
            },
            cx,
        ));
    }
    bar
}

/// The sort menu: every key, the current one checked.
fn sort_menu_box<T: CreditsHost>(
    state: &CreditsHandle,
    view: View,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let mut menu = div()
        .id("credits-sort-menu")
        .debug_selector(|| "credits-sort-menu".to_owned())
        .flex()
        .flex_col()
        .gap(px(1.0))
        .p(px(4.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    for key in SortKey::ALL {
        let shared = Rc::clone(state);
        let (long, short) = key.label();
        let id = format!("credits-sort-{short}");
        let debug = id.clone();
        menu = menu.child(
            div()
                .id(SharedString::from(id))
                .debug_selector(move || debug.clone())
                .px(px(6.0))
                .py(px(3.0))
                .rounded_sm()
                .text_size(px(TEXT_PX))
                .text_color(rgb(if key == view.key {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_secondary
                }))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(if key == view.key {
                    format!("✓ {long}")
                } else {
                    long.to_owned()
                })
                .on_click(cx.listener(move |_host, _, _, cx| {
                    let mut state = shared.borrow_mut();
                    state.view.key = key;
                    state.view.ascending = key.default_ascending();
                    state.sort_menu = false;
                    cx.notify();
                })),
        );
    }
    menu
}

/// One contributor's name, linked to their GitHub profile.
fn contributor_link<T: CreditsHost>(
    c: &Contributor,
    names: NameMode,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let url = format!("https://github.com/{}", c.login);
    let id = format!("credits-link-{}", c.login);
    let debug = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .text_size(px(TEXT_PX))
        .text_color(rgb(theme::tokens_now().accent))
        .cursor_pointer()
        .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
        .child(c.name(names))
        .on_click(cx.listener(move |host, _, _, cx| host.open_credits_link(&url, cx)))
}

/// The grab bag: every contributor as a link, wrapped.
fn grab_bag<T: CreditsHost>(
    list: &[&Contributor],
    names: NameMode,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let mut bag = div()
        .id("credits-bag")
        .debug_selector(|| "credits-bag".to_owned())
        .h(px(LIST_HEIGHT))
        .overflow_y_scroll()
        .flex()
        .flex_wrap()
        .items_start()
        .gap_2();
    for c in list {
        bag = bag.child(contributor_link(c, names, cx));
    }
    bag
}

/// One table cell: a fixed width, or the flexible name column; counts line up
/// on the right.
fn table_cell(width: Option<f32>, numeric: bool, text: String) -> Div {
    let mut cell = div()
        .flex()
        .items_center()
        .h_full()
        .px(px(CELL_PAD))
        .text_size(px(TEXT_PX))
        .text_color(rgb(theme::tokens_now().text_secondary));
    if let Some(width) = width {
        cell = cell.w(px(width)).flex_shrink_0();
    } else {
        cell = cell.flex_1().min_w(px(NAME_MIN_W));
    }
    if numeric {
        cell = cell.justify_end();
    }
    cell.child(div().truncate().child(text))
}

/// One sortable header: its label, and the sort arrow when it is the sort.
fn header_cell<T: CreditsHost>(
    key: SortKey,
    width: Option<f32>,
    view: View,
    state: &CreditsHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let sort = (key == view.key).then_some(view.ascending);
    let shared = Rc::clone(state);
    let (_, short) = key.label();
    let id = format!("credits-head-{short}");
    let debug = id.clone();
    let mut cell = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .h_full()
        .px(px(CELL_PAD))
        .text_size(px(TEXT_PX))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(if sort.is_some() {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .cursor_pointer()
        .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
        .child(short.to_owned())
        .on_click(cx.listener(move |_host, _, _, cx| {
            let mut state = shared.borrow_mut();
            if state.view.key == key {
                state.view.ascending = !state.view.ascending;
            } else {
                state.view.key = key;
                state.view.ascending = key.default_ascending();
            }
            cx.notify();
        }));
    if let Some(width) = width {
        cell = cell.w(px(width)).flex_shrink_0();
    } else {
        cell = cell.flex_1().min_w(px(NAME_MIN_W));
    }
    if key.numeric() {
        cell = cell.justify_end();
    }
    if let Some(ascending) = sort {
        cell = cell.child(
            div()
                .text_color(rgb(theme::tokens_now().accent))
                .child(if ascending { "▲" } else { "▼" }),
        );
    }
    cell
}

/// One Models header: a label, right-aligned over the counts.
fn model_header_cell(head: &str, width: Option<f32>, numeric: bool) -> Div {
    let mut cell = div()
        .flex()
        .items_center()
        .h_full()
        .px(px(CELL_PAD))
        .text_size(px(TEXT_PX))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(head.to_owned());
    if let Some(width) = width {
        cell = cell.w(px(width)).flex_shrink_0();
    } else {
        cell = cell.flex_1().min_w(px(NAME_MIN_W));
    }
    if numeric {
        cell = cell.justify_end();
    }
    cell
}

/// The Contributors table: measured columns, a header that sorts, striped
/// rows.
fn contributors_table<T: CreditsHost>(
    list: &[&Contributor],
    view: View,
    state: &CreditsHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let widths = contributor_widths(window, list);
    let width_of = |key: SortKey| {
        SortKey::ALL
            .iter()
            .position(|k| *k == key)
            .and_then(|i| widths[i])
    };
    let min_width: f32 = widths.iter().flatten().sum::<f32>() + NAME_MIN_W;

    let mut header = div()
        .flex()
        .items_center()
        .h(px(TABLE_HEADER_H))
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border));
    for key in SortKey::ALL {
        header = header.child(header_cell(key, width_of(key), view, state, cx));
    }

    let mut rows = div()
        .id("credits-table-rows")
        .debug_selector(|| "credits-table-rows".to_owned())
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll();
    for (k, c) in list.iter().enumerate() {
        let id = format!("credits-row-{}", c.login);
        let debug = id.clone();
        let mut row = div()
            .id(SharedString::from(id))
            .debug_selector(move || debug.clone())
            .flex()
            .items_center()
            .h(px(TABLE_ROW_H))
            .bg(rgb(if k % 2 == 1 {
                theme::tokens_now().panel
            } else {
                theme::tokens_now().bg
            }));
        row = row.child(
            div()
                .flex_1()
                .min_w(px(NAME_MIN_W))
                .px(px(CELL_PAD))
                .child(contributor_link(c, view.names, cx)),
        );
        for key in SortKey::ALL.into_iter().skip(1) {
            row = row.child(table_cell(width_of(key), key.numeric(), key.cell(c)));
        }
        rows = rows.child(row);
    }

    div()
        .id("credits-table")
        .debug_selector(|| "credits-table".to_owned())
        .h(px(LIST_HEIGHT))
        .overflow_x_scroll()
        .child(
            div()
                .min_w(px(min_width))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(rows),
        )
        .into_any_element()
}

/// The Models tab: the AI models credited in Co-Authored-By trailers.
fn models_body(window: &mut Window) -> AnyElement {
    // Counted against every commit, or the busiest model's if the total
    // somehow trails it.
    let total = TOTAL_COMMITS.max(MODELS.iter().map(|m| m.commits).max().unwrap_or(0));
    let rows: Vec<[String; 6]> = MODELS.iter().map(|m| model_cells(m, total)).collect();
    let mut body = div().flex().flex_col().gap_2();
    if rows.is_empty() {
        body = body.child(note("No model credits were built into this copy."));
        return body.into_any_element();
    }
    let widths = model_widths(window, &rows);
    let min_width: f32 = widths.iter().flatten().sum::<f32>() + NAME_MIN_W;
    let height = (TABLE_HEADER_H + rows.len() as f32 * TABLE_ROW_H).min(LIST_HEIGHT);

    let mut header = div()
        .flex()
        .items_center()
        .h(px(TABLE_HEADER_H))
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border));
    for (i, head) in MODEL_HEADS.iter().enumerate() {
        header = header.child(model_header_cell(head, widths[i], i >= 3));
    }
    let mut table_rows = div()
        .id("credits-model-rows")
        .debug_selector(|| "credits-model-rows".to_owned())
        .flex()
        .flex_col()
        .flex_1()
        .overflow_y_scroll();
    for (k, cells) in rows.iter().enumerate() {
        let mut row = div()
            .flex()
            .items_center()
            .h(px(TABLE_ROW_H))
            .bg(rgb(if k % 2 == 1 {
                theme::tokens_now().panel
            } else {
                theme::tokens_now().bg
            }));
        for (i, text) in cells.iter().enumerate() {
            row = row.child(table_cell(widths[i], i >= 3, text.clone()));
        }
        table_rows = table_rows.child(row);
    }
    body = body.child(
        div()
            .id("credits-models")
            .debug_selector(|| "credits-models".to_owned())
            .h(px(height))
            .overflow_x_scroll()
            .child(
                div()
                    .min_w(px(min_width))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(header)
                    .child(table_rows),
            ),
    );
    body.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    use gpui::{point, size, Entity, Render, VisualTestContext};

    fn c(
        login: &'static str,
        display: Option<&'static str>,
        real: Option<&'static str>,
        added: u64,
        deleted: u64,
        first: &'static str,
    ) -> Contributor {
        Contributor {
            login,
            display_name: display,
            real_name: real,
            prs: 0,
            commits: 1,
            lines_added: added,
            lines_deleted: deleted,
            binary_added: 0,
            binary_deleted: 0,
            first_commit: first,
            last_commit: first,
        }
    }

    fn people() -> [Contributor; 4] {
        [
            c("zed", None, None, 5, 50, "2026-01-02T00:00:00Z"),
            c("Bob", Some("Ann"), None, 10, 0, "2026-01-01T00:00:00Z"),
            c("alice", None, None, 7, 1, ""),
            c("carol", None, Some("Dana"), 1, 0, "2026-01-03T00:00:00Z"),
        ]
    }

    fn logins(v: &[&Contributor]) -> Vec<&'static str> {
        v.iter().map(|c| c.login).collect()
    }

    #[test]
    fn names_fall_back_to_the_username() {
        let p = c("bob", Some("Bobby"), None, 0, 0, "");
        assert_eq!(p.name(NameMode::Username), "@bob");
        assert_eq!(p.name(NameMode::DisplayName), "Bobby");
        assert_eq!(p.name(NameMode::RealName), "@bob");
    }

    #[test]
    fn alphabetical_ignores_at_and_case() {
        let all = people();
        let v = sorted(&all, NameMode::Username, SortKey::Name, true);
        assert_eq!(logins(&v), ["alice", "Bob", "carol", "zed"]);
        let v = sorted(&all, NameMode::DisplayName, SortKey::Name, true);
        // "Ann" sorts with the @usernames.
        assert_eq!(logins(&v), ["alice", "Bob", "carol", "zed"]);
        let v = sorted(&all, NameMode::RealName, SortKey::Name, false);
        // "Dana" falls between bob and zed.
        assert_eq!(logins(&v), ["zed", "carol", "Bob", "alice"]);
    }

    #[test]
    fn delta_and_dates() {
        let all = people();
        let v = sorted(&all, NameMode::Username, SortKey::LinesDelta, false);
        assert_eq!(logins(&v), ["Bob", "alice", "carol", "zed"]);
        let v = sorted(&all, NameMode::Username, SortKey::FirstCommit, true);
        // A contributor with no date sorts last.
        assert_eq!(logins(&v), ["Bob", "zed", "carol", "alice"]);
    }

    #[test]
    fn formatting() {
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(group(12), "12");
        assert_eq!(signed(-1000), "−1,000");
        assert_eq!(day("2026-10-07T18:45:23Z"), "2026-10-07");
        assert_eq!(day(""), "—");
    }

    #[test]
    fn a_model_with_commits_never_reads_zero_percent() {
        assert_eq!(percent(228, 482), "47%");
        assert_eq!(percent(2, 482), "<1%");
        assert_eq!(percent(0, 482), "0%");
        // A total that trails the model's own count.
        assert_eq!(percent(5, 0), "100%");
        assert_eq!(percent(3, 1), "100%");
    }

    #[test]
    fn sort_keys_have_a_natural_direction() {
        assert_eq!(SortKey::ALL.len(), 10);
        assert_eq!(NameMode::ALL.len(), 3);
        for key in SortKey::ALL {
            assert_eq!(key.numeric(), !key.default_ascending(), "{key:?}");
        }
        assert!(SortKey::Name.default_ascending());
        assert!(!SortKey::Commits.default_ascending());
        assert_eq!(
            View::default(),
            View {
                names: NameMode::Username,
                key: SortKey::FirstCommit,
                ascending: true,
                table: false,
            }
        );
    }

    #[test]
    fn model_cells_line_up_with_the_heads() {
        let m = Model {
            company: "Anthropic",
            model: "Claude Opus",
            version: "5.5",
            commits: 81,
            lines_added: 83824,
            lines_deleted: 6210,
        };
        assert_eq!(MODEL_HEADS.len(), 6);
        assert_eq!(
            model_cells(&m, TOTAL_COMMITS),
            [
                "Anthropic",
                "Claude Opus",
                "5.5",
                "81",
                "99%",
                "+83,824 / −6,210"
            ]
            .map(str::to_string)
        );
    }

    #[test]
    fn the_built_in_tables_are_consistent() {
        for c in CONTRIBUTORS {
            assert!(!c.login.is_empty());
            assert!(c.first_commit <= c.last_commit || c.last_commit.is_empty());
        }
        // Model counts never exceed the commits they're a share of (when the
        // total is known).
        for m in MODELS {
            assert!(TOTAL_COMMITS == 0 || m.commits <= TOTAL_COMMITS, "{m:?}");
        }
    }

    /// The static tables are a snapshot of what `ui-egui/build.rs` would
    /// generate from the vendored JSON; this keeps them honest.
    #[test]
    fn the_static_tables_match_contributors_json() {
        let json: Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../vendor/figcraft/contributors/contributors.json"
        )))
        .expect("the vendored contributors.json parses");

        assert_eq!(json["commits"].as_u64(), Some(TOTAL_COMMITS), "commits");

        let people = json["contributors"]
            .as_array()
            .expect("contributors is a list");
        assert_eq!(CONTRIBUTORS.len(), people.len(), "contributor count");
        for (row, p) in CONTRIBUTORS.iter().zip(people) {
            let login = p["login"].as_str().expect("a login");
            assert_eq!(row.login, login);
            // build.rs reads names only from a verified people.toml entry,
            // and neither of these has one.
            assert_eq!(p["people_entry"].as_bool(), Some(false), "{login}");
            assert_eq!(row.display_name, None, "{login}");
            assert_eq!(row.real_name, None, "{login}");
            assert_eq!(Some(row.prs), p["prs"].as_u64(), "{login}");
            assert_eq!(Some(row.commits), p["commits"].as_u64(), "{login}");
            assert_eq!(Some(row.lines_added), p["lines_added"].as_u64(), "{login}");
            assert_eq!(
                Some(row.lines_deleted),
                p["lines_deleted"].as_u64(),
                "{login}"
            );
            assert_eq!(
                Some(row.binary_added),
                p["binary_added"].as_u64(),
                "{login}"
            );
            assert_eq!(
                Some(row.binary_deleted),
                p["binary_deleted"].as_u64(),
                "{login}"
            );
            assert_eq!(
                Some(row.first_commit),
                p["first_commit"].as_str(),
                "{login}"
            );
            assert_eq!(Some(row.last_commit), p["last_commit"].as_str(), "{login}");
        }

        let models = json["models"].as_array().expect("models is a list");
        assert_eq!(MODELS.len(), models.len(), "model count");
        for (row, m) in MODELS.iter().zip(models) {
            let name = m["model"].as_str().expect("a model name");
            assert_eq!(row.company, m["company"].as_str().expect("a company"));
            assert_eq!(row.model, name);
            assert_eq!(row.version, m["version"].as_str().expect("a version"));
            assert_eq!(Some(row.commits), m["commits"].as_u64(), "{name}");
            assert_eq!(Some(row.lines_added), m["lines_added"].as_u64(), "{name}");
            assert_eq!(
                Some(row.lines_deleted),
                m["lines_deleted"].as_u64(),
                "{name}"
            );
        }
    }

    // ── The dialog, in a real window ────────────────────────────────────────

    /// A surface for the dialog to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: CreditsHandle,
        closed: Rc<RefCell<bool>>,
        links: Rc<RefCell<Vec<String>>>,
    }

    impl CreditsHost for Host {
        fn close_credits(&mut self, cx: &mut Context<Self>) {
            self.state.borrow_mut().hide();
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn open_credits_link(&mut self, url: &str, cx: &mut Context<Self>) {
            self.links.borrow_mut().push(url.to_owned());
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            credits_dialog(&self.state, window, cx)
        }
    }

    /// Open a window with the dialog in it, on the Contributors tab.
    fn open(cx: &mut gpui::TestAppContext) -> (Entity<Host>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(CreditsState::new()));
        state.borrow_mut().show();
        let closed = Rc::new(RefCell::new(false));
        let links = Rc::new(RefCell::new(Vec::new()));
        cx.add_window_view(|_, _| Host {
            state,
            closed,
            links,
        })
    }

    /// Draw the dialog in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(900.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the dialog draws.
    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dialog draws {selector}"))
    }

    /// Click an element the dialog draws, then draw what the click changed.
    fn click(root: &Entity<Host>, window: &mut VisualTestContext, selector: &'static str) {
        let at = bounds(window, selector).center();
        window.simulate_click(at, gpui::Modifiers::none());
        window.run_until_parked();
        draw(root, window);
    }

    /// Read something from the host through the window's app context.
    fn host<R>(
        window: &mut VisualTestContext,
        root: &Entity<Host>,
        f: impl FnOnce(&Host) -> R,
    ) -> R {
        window.update(|_, cx| f(root.read(cx)))
    }

    /// The Contributors view, as the dialog's state holds it.
    fn view(window: &mut VisualTestContext, root: &Entity<Host>) -> (SortKey, bool, bool) {
        host(window, root, |host| {
            let state = host.state.borrow();
            (state.view.key, state.view.ascending, state.view.table)
        })
    }

    #[gpui::test]
    fn the_dialog_draws_its_sections(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);

        assert!(bounds(window, "credits-dialog").size.height > px(0.0));
        assert!(bounds(window, "credits-close").size.height > px(0.0));
        assert!(bounds(window, "credits-tab-Contributors").size.height > px(0.0));
        assert!(bounds(window, "credits-tab-Models").size.height > px(0.0));
        assert!(bounds(window, "credits-names-Username").size.height > px(0.0));
        assert!(bounds(window, "credits-sort").size.height > px(0.0));
        assert!(bounds(window, "credits-reverse").size.height > px(0.0));
        assert!(bounds(window, "credits-view-Grab bag").size.height > px(0.0));
        assert!(bounds(window, "credits-view-Table").size.height > px(0.0));
        assert!(bounds(window, "credits-counts").size.height > px(0.0));
        assert!(bounds(window, "credits-bag").size.height > px(0.0));
        assert!(bounds(window, "credits-link-echelon").size.height > px(0.0));

        // The Models tab: its table, and no grab bag.
        click(&root, window, "credits-tab-Models");
        assert!(bounds(window, "credits-models").size.height > px(0.0));
        assert!(window.debug_bounds("credits-bag").is_none());
    }

    #[gpui::test]
    fn clicking_a_header_sorts_by_it(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        click(&root, window, "credits-view-Table");
        assert_eq!(
            view(window, &root),
            (SortKey::FirstCommit, true, true),
            "the default view"
        );

        click(&root, window, "credits-head-Commits");
        assert_eq!(
            view(window, &root),
            (SortKey::Commits, false, true),
            "a count sorts biggest first"
        );

        click(&root, window, "credits-head-Commits");
        assert_eq!(
            view(window, &root),
            (SortKey::Commits, true, true),
            "clicking again reverses"
        );

        click(&root, window, "credits-head-First");
        assert_eq!(
            view(window, &root),
            (SortKey::FirstCommit, true, true),
            "a date sorts oldest first"
        );
    }

    #[gpui::test]
    fn the_name_mode_toggles(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        click(&root, window, "credits-names-Display name");
        let names = host(window, &root, |host| host.state.borrow().view.names);
        assert_eq!(names, NameMode::DisplayName);
        // Nobody has a recorded display name, so the link still reads @login.
        assert!(bounds(window, "credits-link-echelon").size.height > px(0.0));
    }

    #[gpui::test]
    fn the_grab_bag_and_table_switch(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        assert!(bounds(window, "credits-bag").size.height > px(0.0));

        click(&root, window, "credits-view-Table");
        assert!(view(window, &root).2, "Table is the view");
        assert!(bounds(window, "credits-table").size.height > px(0.0));
        assert!(window.debug_bounds("credits-bag").is_none());

        click(&root, window, "credits-view-Grab bag");
        assert!(!view(window, &root).2, "Grab bag is the view");
        assert!(bounds(window, "credits-bag").size.height > px(0.0));
        assert!(window.debug_bounds("credits-table").is_none());
    }

    #[gpui::test]
    fn the_sort_menu_sets_the_key_and_its_natural_direction(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        click(&root, window, "credits-sort");
        assert!(bounds(window, "credits-sort-menu").size.height > px(0.0));

        click(&root, window, "credits-sort-Commits");
        let (key, ascending, menu) = host(window, &root, |host| {
            let state = host.state.borrow();
            (state.view.key, state.view.ascending, state.sort_menu)
        });
        assert_eq!(
            (key, ascending, menu),
            (SortKey::Commits, false, false),
            "the key takes its natural direction, and the menu closes"
        );
        assert!(window.debug_bounds("credits-sort-menu").is_none());
    }

    #[gpui::test]
    fn the_close_button_asks_the_host_to_close(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        click(&root, window, "credits-close");
        assert!(host(window, &root, |host| *host.closed.borrow()));
        assert!(!host(window, &root, |host| host.state.borrow().is_open()));
    }

    #[gpui::test]
    fn a_link_opens_its_url(cx: &mut gpui::TestAppContext) {
        let (root, window) = open(cx);
        draw(&root, window);
        click(&root, window, "credits-link-echelon");
        assert_eq!(
            host(window, &root, |host| host.links.borrow().clone()),
            vec!["https://github.com/echelon".to_owned()]
        );
    }
}
