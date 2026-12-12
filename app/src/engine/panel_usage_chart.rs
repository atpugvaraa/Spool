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

use serde_json::Value;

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
