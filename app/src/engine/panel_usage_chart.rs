//! The usage chart panel: Show usage's answer, ported from figcraft's egui
//! frontend.
//!
//! # What this module owns
//!
//! Two things, kept apart on purpose:
//!
//! 1. **The model.** [`UsageModel::read`] turns the engine's Show usage answer
//!    into the rows the panel shows: each row's name, its insertions in the
//!    period, its share of the list's insertions, its order, its counts line
//!    and its weeks. [`series`] lays a row's weeks over the period's, and
//!    [`week_label`] names one week.
//! 2. **The panel.** [`section`] draws that model: the header lines, the list
//!    choice, the rows and their weekly charts.
//!
//! # The counts are the engine's
//!
//! Nothing here counts anything in a document. The answer is the engine's
//! `library.usage` reply (`vendor/figcraft/crates/engine/src/cmd/library.rs`),
//! and its fields are read as the engine spells them: `periodWeeks` for the
//! period's Mondays, `weeks` for a row's week by week counts, `insertions` and
//! `detachments` for the period's totals. A field the engine does not send is a
//! state the panel shows ("this server doesn't count..."), not a zero it
//! invents.
//!
//! # The reference
//!
//! figcraft's `ui-egui/src/panels/usage_chart.rs` is the chart's specification,
//! and `ui-egui/src/panels/assets_panel.rs` §Show usage is the list's. The
//! bars, their labels, the key, the ordering, the empty state and the colours
//! are ported 1:1; the layout is GPUI's.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{div, prelude::*, px, relative, rgb, AnyElement, Context, Div, SharedString};
use serde_json::Value;

use crate::theme;

/// Left and right inset, as the panel's rows have.
pub const PAD: f32 = 16.0;
/// The chart's height: its top line and the columns.
pub const HEIGHT: f32 = 52.0;
/// The empty state's height.
pub const EMPTY_HEIGHT: f32 = 20.0;
/// A usage row's height: its name and its counts line.
pub const ROW_HEIGHT: f32 = 34.0;
/// Rows listed before "Show all".
pub const USAGE_ROWS: usize = 8;

/// The periods Show usage counts insertions and detachments over: days, the
/// choice's label and the summary's.
pub const USAGE_PERIODS: [(u64, &str, &str); 3] = [
    (30, "30 days", "Past 30 days"),
    (90, "90 days", "Past 90 days"),
    (365, "1 year", "Past year"),
];

// ═══════════════════════════════════════════════════════════════════════════
// The chart's model
// ═══════════════════════════════════════════════════════════════════════════

/// One week of a chart: its Monday (seconds since 1970 UTC) and its counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Week {
    /// The week's Monday, in seconds since 1970 UTC.
    pub start: u64,
    /// How many insertions the week counted.
    pub inserted: u64,
    /// How many detachments the week counted.
    pub detached: u64,
}

/// `row`'s weeks (its `weeks`) laid over the period's (`period`, the answer's
/// `periodWeeks`), a week without counts at 0. An answer without the period's
/// weeks charts the row's own.
pub fn series(period: &Value, row: &Value) -> Vec<Week> {
    let counted: Vec<Week> = row["weeks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| {
            Some(Week {
                start: w["week"].as_u64()?,
                inserted: w["insertions"].as_u64().unwrap_or(0),
                detached: w["detachments"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    let Some(period) = period.as_array().filter(|p| !p.is_empty()) else {
        return counted;
    };
    let at = |start: u64| {
        counted
            .iter()
            .filter(|w| w.start == start)
            .fold((0, 0), |a, w| (a.0 + w.inserted, a.1 + w.detached))
    };
    period
        .iter()
        .filter_map(Value::as_u64)
        .map(|start| {
            let (inserted, detached) = at(start);
            Week {
                start,
                inserted,
                detached,
            }
        })
        .collect()
}

/// The label of the week `w`: its first day and its counts.
pub fn week_label(w: &Week) -> String {
    let day = day_of(w.start)
        .map(|(year, month, day)| format!("{year:04}-{month:02}-{day:02}"))
        .unwrap_or_default();
    format!(
        "Week of {day}: {} inserted · {} detached",
        w.inserted, w.detached
    )
}

/// The date of `seconds` since 1970 UTC, as `(year, month, day)`.
///
/// The engine's answer carries seconds, and the label needs a calendar date.
/// The conversion is the proleptic Gregorian civil date from the day count
/// (Howard Hinnant's algorithm), kept here rather than taking a date crate:
/// the panel is a UI slice and adds no dependency. A timestamp no `i64` can
/// hold has no date, and the label leaves it out.
fn day_of(seconds: u64) -> Option<(i64, u32, u32)> {
    let days = i64::try_from(seconds / 86_400).ok()?;
    // Days from 1970-01-01 to 0000-03-01, the era's epoch.
    let z = days.checked_add(719_468)?;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let day = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let month = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if month <= 2 { year + 1 } else { year };
    Some((year, month as u32, day as u32))
}

// ═══════════════════════════════════════════════════════════════════════════
// The list
// ═══════════════════════════════════════════════════════════════════════════

/// Which list of the answer is shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsageKind {
    /// The components.
    #[default]
    Components,
    /// The styles.
    Styles,
    /// The variables.
    Variables,
    /// The variable modes.
    Modes,
}

impl UsageKind {
    /// Every list, in the order the choice offers them.
    pub const ALL: [UsageKind; 4] = [
        UsageKind::Components,
        UsageKind::Styles,
        UsageKind::Variables,
        UsageKind::Modes,
    ];

    /// The answer's key for this list.
    pub fn key(self) -> &'static str {
        match self {
            UsageKind::Components => "components",
            UsageKind::Styles => "styles",
            UsageKind::Variables => "variables",
            UsageKind::Modes => "modes",
        }
    }

    /// The list's name, as the choice shows it.
    pub fn label(self) -> &'static str {
        match self {
            UsageKind::Components => "Components",
            UsageKind::Styles => "Styles",
            UsageKind::Variables => "Variables",
            UsageKind::Modes => "Variable modes",
        }
    }

    /// Whether the server counts this list's weekly actions.
    ///
    /// The engine's own flags: components are counted under `actionsKnown`,
    /// styles, variables and modes under `assetActionsKnown`.
    pub fn actions_known(self, answer: &Value) -> bool {
        let key = match self {
            UsageKind::Components => "actionsKnown",
            UsageKind::Styles | UsageKind::Variables | UsageKind::Modes => "assetActionsKnown",
        };
        answer[key].as_bool() == Some(true)
    }
}

/// One usage row: a component, style, variable or mode of the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageRow {
    /// The row's name, as the engine reports it.
    ///
    /// A mode is named with its collection, as two collections often share
    /// mode names; an asset the library no longer publishes says so.
    pub name: String,
    /// The row's insertions in the period.
    pub count: u64,
    /// [`Self::count`] as a share of the list's insertions, from 0 to 1.
    ///
    /// Zero for a list with no insertions at all.
    pub share: f32,
    /// The row's position in the engine's list.
    ///
    /// The engine orders the list, so this is the order the panel draws.
    pub order: usize,
    /// The counts line under the name: instances, files, detachments and
    /// insertions, as the answer has them.
    pub detail: String,
    /// The row's weeks, laid over the period's.
    ///
    /// Empty when the server keeps no weekly counts for this kind, and for a
    /// variable mode, which is set and never detached.
    pub weeks: Vec<Week>,
}

/// Show usage's answer, as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct UsageModel {
    /// Which list this model is.
    pub kind: UsageKind,
    /// The period the counts are over, in days.
    pub days: u64,
    /// How many files use the library.
    pub files: usize,
    /// How many instances are placed.
    pub instances: u64,
    /// How many instances are detached.
    pub detached: u64,
    /// Whether the server counts detached instances.
    pub detaches_known: bool,
    /// Whether the server counts this list's weekly actions.
    pub actions_known: bool,
    /// Whether the server counts styles and variables at all.
    pub assets_known: bool,
    /// The list's insertions and detachments in the period, `None` from a
    /// server that does not count them for this kind.
    pub totals: Option<(u64, u64)>,
    /// Every row's insertions added up: the denominator of [`UsageRow::share`].
    pub total_count: u64,
    /// The rows, in the engine's order.
    pub rows: Vec<UsageRow>,
}

impl UsageModel {
    /// The answer `answer`, showing the list `kind`.
    pub fn read(answer: &Value, kind: UsageKind) -> Self {
        let days = answer["days"].as_u64().unwrap_or(USAGE_PERIODS[0].0);
        let files = answer["files"].as_array().map_or(0, Vec::len);
        let instances = answer["instances"].as_u64().unwrap_or(0);
        let list = answer[kind.key()]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let total_count: u64 = list
            .iter()
            .filter_map(|row| row["insertions"].as_u64())
            .sum();
        let period = &answer["periodWeeks"];
        let actions_known = kind.actions_known(answer);
        let rows = list
            .iter()
            .enumerate()
            .map(|(order, row)| UsageRow {
                name: row_name(kind, row),
                count: row["insertions"].as_u64().unwrap_or(0),
                share: share_of(row["insertions"].as_u64().unwrap_or(0), total_count),
                order,
                detail: row_detail(kind, row, actions_known, detaches_known(answer)),
                weeks: if actions_known && kind != UsageKind::Modes {
                    series(period, row)
                } else {
                    Vec::new()
                },
            })
            .collect();
        Self {
            kind,
            days,
            files,
            instances,
            detached: answer["detached"].as_u64().unwrap_or(0),
            detaches_known: detaches_known(answer),
            actions_known,
            assets_known: answer["assetsKnown"].as_bool() == Some(true),
            totals: period_totals(answer, kind),
            total_count,
            rows,
        }
    }

    /// The rows the panel lists: the first [`USAGE_ROWS`], or every row when
    /// `all` is set.
    pub fn rows_to_show(&self, all: bool) -> &[UsageRow] {
        if all {
            &self.rows
        } else {
            &self.rows[..self.rows.len().min(USAGE_ROWS)]
        }
    }

    /// Whether the list is longer than the first [`USAGE_ROWS`] rows.
    pub fn is_long(&self) -> bool {
        self.rows.len() > USAGE_ROWS
    }

    /// The period's label: "30 days", "90 days", "1 year".
    pub fn period_label(&self) -> &'static str {
        USAGE_PERIODS
            .iter()
            .find(|p| p.0 == self.days)
            .map_or(USAGE_PERIODS[0].1, |p| p.1)
    }

    /// The summary's period label: "Past 30 days", "Past 90 days", "Past year".
    pub fn period_summary(&self) -> &'static str {
        USAGE_PERIODS
            .iter()
            .find(|p| p.0 == self.days)
            .map_or(USAGE_PERIODS[0].2, |p| p.2)
    }
}

/// Whether the answer's server counts detached instances.
fn detaches_known(answer: &Value) -> bool {
    answer["detachesKnown"].as_bool().unwrap_or(false)
}

/// What the `kind` list of an answer adds up to in its period: insertions and
/// detachments, `None` from a server that does not count them for that kind.
pub fn period_totals(answer: &Value, kind: UsageKind) -> Option<(u64, u64)> {
    kind.actions_known(answer).then(|| {
        let rows = answer[kind.key()].as_array().map_or(&[][..], Vec::as_slice);
        let sum = |key: &str| rows.iter().filter_map(|r| r[key].as_u64()).sum();
        (sum("insertions"), sum("detachments"))
    })
}

/// `count` as a share of `total`, from 0 to 1.
fn share_of(count: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        count as f32 / total as f32
    }
}

/// The row's name, as the answer has it.
fn row_name(kind: UsageKind, row: &Value) -> String {
    match (row["name"].as_str(), row["collection"].as_str()) {
        (Some(name), Some(collection)) if kind == UsageKind::Modes => {
            format!("{collection} · {name}")
        }
        (Some(name), _) => name.to_owned(),
        (None, _) => "(no longer published)".to_owned(),
    }
}

/// The counts line under a row's name.
fn row_detail(kind: UsageKind, row: &Value, actions: bool, detaches_known: bool) -> String {
    let insertions = row["insertions"].as_u64().unwrap_or(0);
    let detachments = row["detachments"].as_u64().unwrap_or(0);
    if kind == UsageKind::Components {
        let instances = row["instances"].as_u64().unwrap_or(0);
        let files = row["files"].as_u64().unwrap_or(0);
        let detached = row["detached"].as_u64().unwrap_or(0);
        // A component only detached (no instances left anywhere) says just
        // that.
        let counts = if instances == 0 && detaches_known && detached > 0 {
            detached_n(detached)
        } else {
            with_detached(
                detaches_known,
                format!("{} in {}", instances_n(instances), files_n(files)),
                detached,
            )
        };
        return with_inserted(counts, if actions { insertions } else { 0 });
    }
    let layers = row["layers"].as_u64().unwrap_or(0);
    let files = row["files"].as_u64().unwrap_or(0);
    let counts = format!("{} in {}", layers_n(layers), files_n(files));
    with_detached(true, with_inserted(counts, insertions), detachments)
}

/// `n` files, in English.
fn files_n(n: u64) -> String {
    count_n(n, "file", "files")
}

/// `n` instances, in English.
fn instances_n(n: u64) -> String {
    count_n(n, "instance", "instances")
}

/// `n` layers, in English.
fn layers_n(n: u64) -> String {
    count_n(n, "layer", "layers")
}

/// `n` insertions, in English.
fn inserted_n(n: u64) -> String {
    count_n(n, "inserted", "inserted")
}

/// `n` detachments, in English.
fn detached_n(n: u64) -> String {
    count_n(n, "detached", "detached")
}

/// `n` with its noun.
fn count_n(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// `used`, with the detached instances beside it (a server from before them
/// keeps none: `known`).
fn with_detached(known: bool, used: String, n: u64) -> String {
    if known && n > 0 {
        format!("{used} · {}", detached_n(n))
    } else {
        used
    }
}

/// `used`, with the insertions counted in the period after it.
fn with_inserted(used: String, n: u64) -> String {
    if n > 0 {
        format!("{used} · {}", inserted_n(n))
    } else {
        used
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// The detached bars' colour.
///
/// The canvas palette's danger, which is the reference's `t.danger`: a
/// detachment is a bar hanging below the line, and red says which half it is
/// on before the label does.
const DETACHED: u32 = 0xe5534b;

/// Which menu of the section is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsageMenu {
    /// The choice of list.
    Kind,
}

/// The panel's own state. Presentation only: never in the document.
///
/// The state is a cell the surface that hosts the panel owns, so the kind
/// chosen, the open menu and the hovered week stay put across repaints while
/// the panel itself stays a function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UsagePanelState {
    /// Which list the host should read the answer for.
    ///
    /// The section draws the model it is given; a click here asks the host to
    /// build the next one for this list.
    pub kind: UsageKind,
    /// Whether every row is listed, rather than the first [`USAGE_ROWS`].
    pub all: bool,
    /// Which menu is open, if any.
    pub open: Option<UsageMenu>,
    /// The week under the pointer: `(row, week)`.
    ///
    /// One week at a time, because one label is drawn: the chart's top line
    /// has room for one week's date and counts.
    pub hovered: Option<(usize, usize)>,
}

impl UsagePanelState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that the pointer is on (or has left) one week of one row.
    ///
    /// Leaving a week only clears the label when that week is the one shown:
    /// moving from one week to the next may deliver the new week's entry
    /// before the old week's exit, and the exit must not erase the new one.
    pub fn set_hovered(&mut self, row: usize, week: usize, hovered: bool) {
        if hovered {
            self.hovered = Some((row, week));
        } else if self.hovered == Some((row, week)) {
            self.hovered = None;
        }
    }
}

/// The usage section, as an element.
///
/// Everything it needs is passed in: the model to show and the panel's own
/// state. It returns an element, so the Inspector can put it in a section of
/// its own and a test can put it in a window on its own.
pub fn section<T: 'static>(
    model: &UsageModel,
    state: &Rc<RefCell<UsagePanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .px(px(PAD))
        .py(px(12.0))
        .child(summary(model))
        .child(kind_row(model, state, cx))
        .child(totals_line(model));
    if model.assets_known && model.rows.is_empty() {
        column = column.child(
            hint("Nothing counted yet")
                .id("usage-nothing")
                .debug_selector(|| "usage-nothing".to_owned()),
        );
    }
    let all = state.borrow().all;
    for row in model.rows_to_show(all) {
        column = column.child(row_block(row, state, cx));
    }
    if model.is_long() {
        column = column.child(show_all(all, state, cx));
    }
    column.into_any_element()
}

/// The header line: what uses the library, and whether detachments are counted.
fn summary(model: &UsageModel) -> Div {
    let used = format!(
        "Used in {} · {}",
        files_n(model.files as u64),
        instances_n(model.instances)
    );
    let mut column = column().gap_1().child(hint(&with_detached(
        model.detaches_known,
        used,
        model.detached,
    )));
    if !model.detaches_known {
        column = column.child(hint("This server doesn't count detached instances"));
    }
    column
}

/// The period's totals: insertions and detachments over the period, or that
/// the server does not count them.
fn totals_line(model: &UsageModel) -> Div {
    match model.totals {
        Some((inserted, detached)) => {
            // A variable mode is set, never detached: its period counts
            // insertions alone.
            let counts = if model.kind == UsageKind::Modes {
                inserted_n(inserted)
            } else {
                format!("{} · {}", inserted_n(inserted), detached_n(detached))
            };
            hint(&format!("{}: {counts}", model.period_summary()))
        }
        None => hint("This server doesn't count insertions"),
    }
}

/// The choice of list, and the menu it opens.
fn kind_row<T: 'static>(
    model: &UsageModel,
    state: &Rc<RefCell<UsagePanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut body = column().gap_1();
    if !model.assets_known {
        body = body.child(hint("This server doesn't count styles and variables"));
    }
    let shared = Rc::clone(state);
    let button = div()
        .id("usage-kind")
        .debug_selector(|| "usage-kind".to_owned())
        .flex()
        .items_center()
        .justify_between()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(model.kind.label())
        .child("▾")
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = shared.borrow_mut();
            state.open = if state.open == Some(UsageMenu::Kind) {
                None
            } else {
                Some(UsageMenu::Kind)
            };
            cx.notify();
        }));
    body = body.child(button);
    let open = state.borrow().open == Some(UsageMenu::Kind);
    if open {
        let mut list = column()
            .gap_1()
            .p(px(6.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for kind in UsageKind::ALL {
            let shared = Rc::clone(state);
            let key = kind.key();
            let selected = kind == model.kind;
            list = list.child(
                div()
                    .id(SharedString::from(format!("usage-kind-choice-{key}")))
                    .debug_selector(move || format!("usage-kind-choice-{key}"))
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(if selected {
                        theme::tokens_now().text
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child(kind.label())
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        let mut state = shared.borrow_mut();
                        state.kind = kind;
                        state.open = None;
                        state.hovered = None;
                        cx.notify();
                    })),
            );
        }
        body = body.child(list);
    }
    body
}

/// One usage row: its name, its counts line and, when the server counts them,
/// its weeks' chart.
fn row_block<T: 'static>(
    row: &UsageRow,
    state: &Rc<RefCell<UsagePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let order = row.order;
    let mut block = column()
        .gap_1()
        .id(SharedString::from(format!("usage-row-{order}")))
        .debug_selector(move || format!("usage-row-{order}"))
        .child(
            div()
                .h(px(ROW_HEIGHT / 2.0))
                .flex()
                .items_center()
                .truncate()
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(SharedString::from(row.name.clone())),
        )
        .child(
            div()
                .h(px(ROW_HEIGHT / 2.0))
                .flex()
                .items_center()
                .truncate()
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(SharedString::from(row.detail.clone())),
        );
    if !row.weeks.is_empty() {
        block = block.child(chart(row, state, cx));
    }
    block
}

/// One row's weekly chart: the key and the hovered week's label on top, then
/// one column a week with insertions rising above the middle line and
/// detachments hanging below it.
///
/// A history with nothing in it says so instead of drawing an empty chart.
fn chart<T: 'static>(
    row: &UsageRow,
    state: &Rc<RefCell<UsagePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let order = row.order;
    if row
        .weeks
        .iter()
        .all(|week| week.inserted == 0 && week.detached == 0)
    {
        return div()
            .h(px(EMPTY_HEIGHT))
            .flex()
            .items_center()
            .id(SharedString::from(format!("usage-chart-empty-{order}")))
            .debug_selector(move || format!("usage-chart-empty-{order}"))
            .text_size(px(10.0))
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child("No insertions or detachments in this period");
    }
    let plot_height = HEIGHT - 16.0 - 4.0;
    let half = plot_height / 2.0 - 1.0;
    let most = row
        .weeks
        .iter()
        .map(|week| week.inserted.max(week.detached))
        .max()
        .unwrap_or(1)
        .max(1) as f32;
    // A week with any count shows at least a sliver, so a 1 beside a 100
    // isn't lost.
    let tall = |n: u64| {
        if n == 0 {
            0.0
        } else {
            (half * n as f32 / most).max(1.5)
        }
    };

    let mut plot = div()
        .relative()
        .h(px(plot_height))
        .flex()
        .items_stretch()
        .child(
            // The middle line: insertions rise from it, detachments hang
            // from it.
            div()
                .absolute()
                .top(px(plot_height / 2.0))
                .left(px(0.0))
                .right(px(0.0))
                .h(px(1.0))
                .bg(rgb(theme::tokens_now().border)),
        );
    for (week, counts) in row.weeks.iter().enumerate() {
        let shared = Rc::clone(state);
        let (up, down) = (tall(counts.inserted), tall(counts.detached));
        let mut column = div()
            .flex_1()
            .relative()
            .flex()
            .flex_col()
            .id(SharedString::from(format!("usage-week-{order}-{week}")))
            .debug_selector(move || format!("usage-week-{order}-{week}"))
            .on_hover(cx.listener(move |_host, hovered: &bool, _window, cx| {
                shared.borrow_mut().set_hovered(order, week, *hovered);
                cx.notify();
            }));
        let mut above = div().flex_1().flex().items_end().justify_center();
        if up > 0.0 {
            above = above.child(bar(order, week, "inserted", up, theme::tokens_now().accent));
        }
        let mut below = div().flex_1().flex().items_start().justify_center();
        if down > 0.0 {
            below = below.child(bar(order, week, "detached", down, DETACHED));
        }
        column = column.child(above).child(below);
        plot = plot.child(column);
    }

    let hovered = state.borrow().hovered.filter(|(shown, _)| *shown == order);
    let mut top = div()
        .h(px(16.0))
        .flex()
        .items_center()
        .gap_2()
        .child(key_item(
            "Inserted",
            "usage-key-inserted",
            theme::tokens_now().accent,
            true,
        ))
        .child(key_item("Detached", "usage-key-detached", DETACHED, false));
    if let Some((_, week)) = hovered {
        if let Some(counts) = row.weeks.get(week) {
            top = top.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(10.0))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .id(SharedString::from(format!(
                        "usage-week-label-{order}-{week}"
                    )))
                    .debug_selector(move || format!("usage-week-label-{order}-{week}"))
                    .child(week_label(counts)),
            );
        }
    }

    div()
        .flex()
        .flex_col()
        .h(px(HEIGHT))
        .id(SharedString::from(format!("usage-chart-{order}")))
        .debug_selector(move || format!("usage-chart-{order}"))
        .child(top)
        .child(plot)
}

/// One bar of one week: `kind` is "inserted" or "detached", and its selector
/// names both, so a test can measure the bar it means.
fn bar(order: usize, week: usize, kind: &'static str, height: f32, color: u32) -> impl IntoElement {
    div()
        .w(relative(0.6))
        .min_w(px(1.0))
        .max_w(px(8.0))
        .h(px(height))
        .rounded(px(1.0))
        .bg(rgb(color))
        .id(SharedString::from(format!(
            "usage-bar-{order}-{week}-{kind}"
        )))
        .debug_selector(move || format!("usage-bar-{order}-{week}-{kind}"))
}

/// One entry of the key: a short line with a swatch above it (insertions) or
/// below it (detachments), as the bars are.
fn key_item(
    label: &'static str,
    selector: &'static str,
    color: u32,
    above: bool,
) -> impl IntoElement {
    let line = div()
        .absolute()
        .left(px(0.0))
        .right(px(0.0))
        .h(px(1.0))
        .bg(rgb(theme::tokens_now().border));
    let swatch = div()
        .absolute()
        .left(px(2.0))
        .w(px(4.0))
        .h(px(4.0))
        .bg(rgb(color));
    let (line, swatch) = if above {
        (line.bottom(px(0.0)), swatch.bottom(px(1.0)))
    } else {
        (line.top(px(0.0)), swatch.top(px(1.0)))
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .id(selector)
        .debug_selector(move || selector.to_owned())
        .child(
            div()
                .relative()
                .w(px(8.0))
                .h(px(8.0))
                .child(line)
                .child(swatch),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label),
        )
}

/// The button that lists every row, or cuts the list back to its first.
fn show_all<T: 'static>(
    all: bool,
    state: &Rc<RefCell<UsagePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let shared = Rc::clone(state);
    div()
        .id("usage-all")
        .debug_selector(|| "usage-all".to_owned())
        .flex()
        .items_center()
        .justify_center()
        .px(px(10.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(if all { "Show fewer" } else { "Show all" })
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = shared.borrow_mut();
            state.all = !state.all;
            cx.notify();
        }))
}

/// A line of text under a control.
fn hint(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(SharedString::from(text.to_owned()))
}

/// A plain vertical stack.
fn column() -> Div {
    div().flex().flex_col()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size, Entity, IntoElement, Render, TestAppContext, VisualTestContext};
    use serde_json::json;

    // ── The model ───────────────────────────────────────────────────────────

    /// The Mondays of `n` weeks, starting at `first`, a week apart.
    fn mondays(first: u64, n: usize) -> Vec<u64> {
        (0..n as u64).map(|i| first + i * 7 * 86_400).collect()
    }

    /// An answer whose component list has `n` rows, all alike.
    fn many_components(n: usize) -> Value {
        let rows: Vec<Value> = (0..n)
            .map(|i| {
                json!({
                    "name": format!("Component {i}"),
                    "insertions": 1,
                    "instances": 1,
                    "files": 1
                })
            })
            .collect();
        json!({ "days": 30, "components": rows })
    }

    #[test]
    fn series_lays_a_rows_weeks_over_the_periods() {
        let period = json!([100, 200, 300]);
        let row = json!({
            "weeks": [
                { "week": 300, "insertions": 4 },
                { "week": 100, "insertions": 2, "detachments": 1 },
                { "week": 200 },
            ]
        });
        assert_eq!(
            series(&period, &row),
            vec![
                Week {
                    start: 100,
                    inserted: 2,
                    detached: 1,
                },
                Week {
                    start: 200,
                    inserted: 0,
                    detached: 0,
                },
                Week {
                    start: 300,
                    inserted: 4,
                    detached: 0,
                },
            ],
            "one week per period week, in the period's order, a week without counts at 0"
        );
    }

    #[test]
    fn series_sums_a_weeks_entries_and_drops_weeks_the_period_does_not_have() {
        let row = json!({
            "weeks": [
                { "week": 100, "insertions": 1, "detachments": 1 },
                { "week": 400, "insertions": 9 },
                { "week": 100, "insertions": 2 },
            ]
        });
        assert_eq!(
            series(&json!([100]), &row),
            vec![Week {
                start: 100,
                inserted: 3,
                detached: 1,
            }],
            "the period decides the weeks, and a week's entries add up"
        );
    }

    #[test]
    fn series_without_a_period_charts_the_rows_own_weeks() {
        let row = json!({
            "weeks": [{ "week": 400, "insertions": 9, "detachments": 2 }]
        });
        let expected = vec![Week {
            start: 400,
            inserted: 9,
            detached: 2,
        }];
        assert_eq!(
            series(&json!({}), &row),
            expected,
            "an answer without the period's weeks charts the row's own"
        );
        assert_eq!(
            series(&json!([]), &row),
            expected,
            "and an empty period is no period at all"
        );
    }

    #[test]
    fn series_drops_a_week_without_a_week_number() {
        let row = json!({
            "weeks": [{ "insertions": 3 }, { "week": 100, "insertions": 1 }]
        });
        assert_eq!(
            series(&json!([100]), &row),
            vec![Week {
                start: 100,
                inserted: 1,
                detached: 0,
            }],
            "a week entry with no Monday cannot be placed"
        );
    }

    #[test]
    fn week_label_names_the_week_and_its_counts() {
        assert_eq!(
            week_label(&Week {
                start: 1_699_833_600,
                inserted: 3,
                detached: 2,
            }),
            "Week of 2023-11-13: 3 inserted · 2 detached",
            "the Monday's date and both counts"
        );
        assert_eq!(
            week_label(&Week {
                start: 0,
                inserted: 1,
                detached: 0,
            }),
            "Week of 1970-01-01: 1 inserted · 0 detached",
            "the epoch is the epoch"
        );
    }

    #[test]
    fn a_component_row_reads_its_name_count_share_order_and_detail() {
        let answer = json!({
            "days": 30,
            "actionsKnown": true,
            "detachesKnown": true,
            "periodWeeks": [100, 200],
            "components": [
                {
                    "name": "Button",
                    "insertions": 6,
                    "detachments": 1,
                    "instances": 4,
                    "files": 2,
                    "detached": 1,
                    "weeks": [{ "week": 100, "insertions": 6, "detachments": 1 }]
                },
                {
                    "name": "Card",
                    "insertions": 2,
                    "instances": 0,
                    "files": 0,
                    "detached": 2,
                    "weeks": []
                }
            ]
        });
        let model = UsageModel::read(&answer, UsageKind::Components);
        assert_eq!(model.rows.len(), 2);
        let button = &model.rows[0];
        assert_eq!(button.name, "Button");
        assert_eq!(button.count, 6, "the insertions in the period");
        assert_eq!(button.share, 0.75, "6 of the list's 8 insertions");
        assert_eq!(button.order, 0, "the engine's order is the panel's order");
        assert_eq!(
            button.detail, "4 instances in 2 files · 1 detached · 6 inserted",
            "instances, files, detachments and insertions, as the answer has them"
        );
        let card = &model.rows[1];
        assert_eq!(card.name, "Card");
        assert_eq!(card.share, 0.25);
        assert_eq!(card.order, 1);
        assert_eq!(
            card.detail, "2 detached · 2 inserted",
            "a component with nothing placed says only what was detached"
        );
    }

    #[test]
    fn a_style_row_reads_its_layers_and_an_unnamed_row_says_it_is_gone() {
        let answer = json!({
            "days": 90,
            "assetActionsKnown": true,
            "assetsKnown": true,
            "periodWeeks": [100],
            "styles": [
                {
                    "name": "Primary",
                    "layers": 3,
                    "files": 2,
                    "insertions": 2,
                    "detachments": 1,
                    "weeks": [{ "week": 100, "insertions": 2, "detachments": 1 }]
                },
                { "layers": 1, "files": 1, "insertions": 0, "detachments": 0 }
            ]
        });
        let model = UsageModel::read(&answer, UsageKind::Styles);
        assert_eq!(
            model.rows[0].detail, "3 layers in 2 files · 2 inserted · 1 detached",
            "a style counts layers, not instances"
        );
        assert_eq!(
            model.rows[1].name, "(no longer published)",
            "a row with no name is an asset the library dropped"
        );
        assert_eq!(
            model.rows[1].detail, "1 layer in 1 file",
            "and a singular layer is one layer"
        );
        assert_eq!(model.period_label(), "90 days");
        assert_eq!(model.period_summary(), "Past 90 days");
    }

    #[test]
    fn a_mode_row_is_named_with_its_collection_and_is_never_charted() {
        let answer = json!({
            "days": 30,
            "assetActionsKnown": true,
            "assetsKnown": true,
            "periodWeeks": [100, 200],
            "modes": [{
                "name": "Dark",
                "collection": "Theme",
                "insertions": 3,
                "detachments": 0,
                "weeks": [{ "week": 100, "insertions": 3 }]
            }]
        });
        let model = UsageModel::read(&answer, UsageKind::Modes);
        assert_eq!(
            model.rows[0].name, "Theme · Dark",
            "a mode is named with its collection, because two collections often share mode names"
        );
        assert_eq!(model.rows[0].count, 3);
        assert!(
            model.rows[0].weeks.is_empty(),
            "a mode is set, never detached: it is never charted, even with weeks in the answer"
        );
        assert_eq!(
            model.totals,
            Some((3, 0)),
            "the period's insertions are still counted for the mode"
        );
    }

    #[test]
    fn a_server_that_does_not_count_actions_charts_no_weeks() {
        let answer = json!({
            "days": 30,
            "periodWeeks": [100],
            "components": [{
                "name": "Button",
                "insertions": 2,
                "instances": 1,
                "files": 1,
                "weeks": [{ "week": 100, "insertions": 2 }]
            }]
        });
        let model = UsageModel::read(&answer, UsageKind::Components);
        assert!(!model.actions_known);
        assert!(
            model.rows[0].weeks.is_empty(),
            "a server that keeps no weekly counts has no chart"
        );
        assert_eq!(model.totals, None, "and no period totals");
        assert_eq!(
            model.rows[0].detail, "1 instance in 1 file",
            "and the panel claims no insertions it was not told about"
        );
    }

    #[test]
    fn eight_rows_are_listed_and_show_all_lists_the_rest() {
        let model = UsageModel::read(&many_components(10), UsageKind::Components);
        assert!(model.is_long(), "ten rows are more than the cap");
        assert_eq!(
            model.rows_to_show(false).len(),
            USAGE_ROWS,
            "the panel lists eight rows"
        );
        assert_eq!(
            model.rows_to_show(false).last().map(|row| row.order),
            Some(7),
            "the eighth row is the last one listed"
        );
        assert_eq!(
            model.rows_to_show(true).len(),
            10,
            "Show all lists every row"
        );
        assert_eq!(
            model.rows_to_show(true).last().map(|row| row.order),
            Some(9)
        );
    }

    #[test]
    fn exactly_eight_rows_are_not_long() {
        let model = UsageModel::read(&many_components(8), UsageKind::Components);
        assert!(
            !model.is_long(),
            "eight rows fit, so there is nothing more to show"
        );
        assert_eq!(model.rows_to_show(false).len(), 8);
    }

    // ── The panel, in a window ──────────────────────────────────────────────

    /// A host for the section in a window: it draws the model and owns the
    /// panel's state.
    struct Host {
        model: UsageModel,
        state: Rc<RefCell<UsagePanelState>>,
    }

    impl Host {
        fn new(model: UsageModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(UsagePanelState::new())),
            }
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
            section(&model, &state, cx)
        }
    }

    /// Open a window with the section in it, over the given model.
    fn open_section(
        cx: &mut TestAppContext,
        model: UsageModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        crate::engine::ui::test_window(cx, |_, _| Host::new(model))
    }

    /// Draw the section in a window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(320.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the section draws.
    fn bounds_of(window: &mut VisualTestContext, selector: &str) -> gpui::Bounds<gpui::Pixels> {
        let selector: &'static str = Box::leak(selector.to_owned().into_boxed_str());
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the section draws {selector}"))
    }

    /// That two lengths are the same length, up to layout's rounding.
    fn assert_same(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < 0.01,
            "{what}: {actual} is not {expected}"
        );
    }

    #[gpui::test]
    fn the_chart_draws_its_bars_in_week_order_at_their_heights_and_labels_the_hovered_week(
        cx: &mut TestAppContext,
    ) {
        let period = mondays(1_699_833_600, 3);
        let answer = json!({
            "days": 30,
            "actionsKnown": true,
            "detachesKnown": true,
            "periodWeeks": period,
            "components": [{
                "name": "Button",
                "insertions": 7,
                "instances": 1,
                "files": 1,
                "weeks": [
                    { "week": period[0], "insertions": 1 },
                    { "week": period[1], "insertions": 4, "detachments": 2 },
                    { "week": period[2], "insertions": 2 }
                ]
            }]
        });
        let model = UsageModel::read(&answer, UsageKind::Components);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        // The weeks are drawn left to right in the period's order.
        let first = bounds_of(window, "usage-week-0-0");
        let second = bounds_of(window, "usage-week-0-1");
        let third = bounds_of(window, "usage-week-0-2");
        assert!(
            first.origin.x < second.origin.x && second.origin.x < third.origin.x,
            "the weeks are laid out in the period's order"
        );

        // A taller count draws a taller bar: 4 insertions > 2 > 1.
        let one = bounds_of(window, "usage-bar-0-0-inserted");
        let four = bounds_of(window, "usage-bar-0-1-inserted");
        let two = bounds_of(window, "usage-bar-0-2-inserted");
        let height = |bounds: gpui::Bounds<gpui::Pixels>| f32::from(bounds.size.height);
        assert!(
            height(four) > height(two) && height(two) > height(one),
            "a week's bar is as tall as its count"
        );
        assert!(
            height(one) >= 1.5,
            "a week with any count shows at least a sliver: {}",
            height(one)
        );

        // Detachments hang below the middle line, under their insertions.
        let down = bounds_of(window, "usage-bar-0-1-detached");
        assert_same(
            height(down),
            height(two),
            "two detachments are drawn as tall as two insertions",
        );
        assert!(
            f32::from(down.origin.y) + 0.01
                >= f32::from(four.origin.y) + f32::from(four.size.height),
            "the detachment starts where the insertion ends, at the middle line"
        );
        assert_same(
            f32::from(down.origin.x),
            f32::from(four.origin.x),
            "both bars are centred on the same week column",
        );
        assert!(
            window.debug_bounds("usage-bar-0-0-detached").is_none(),
            "a week with no detachments draws none"
        );

        // Nothing is labelled until a week is hovered.
        assert!(window.debug_bounds("usage-week-label-0-1").is_none());
        window.simulate_mouse_move(second.center(), None, gpui::Modifiers::none());
        assert!(
            window.debug_bounds("usage-week-label-0-1").is_some(),
            "hovering a week labels it with its date and counts"
        );

        // Moving to the next week moves the label: only one week is labelled.
        window.simulate_mouse_move(third.center(), None, gpui::Modifiers::none());
        assert!(
            window.debug_bounds("usage-week-label-0-2").is_some(),
            "the label follows the pointer"
        );
        assert!(
            window.debug_bounds("usage-week-label-0-1").is_none(),
            "and the week left behind is unlabelled"
        );
    }

    #[gpui::test]
    fn show_all_lists_the_rows_past_the_cap(cx: &mut TestAppContext) {
        let model = UsageModel::read(&many_components(10), UsageKind::Components);
        let (root, window) = open_section(cx, model);
        draw(&root, window);

        assert!(
            window.debug_bounds("usage-row-7").is_some(),
            "the eighth row is listed"
        );
        assert!(
            window.debug_bounds("usage-row-8").is_none(),
            "the ninth waits behind Show all"
        );
        let button = bounds_of(window, "usage-all");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window.debug_bounds("usage-row-8").is_some(),
            "Show all lists the rest"
        );
        assert!(window.debug_bounds("usage-row-9").is_some());
    }
}
