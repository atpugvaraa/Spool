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

use std::cmp::Ordering;
use std::path::Path;

use figcraft_doc::FileKind;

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
    let name = MONTHS.get(month.saturating_sub(1) as usize).copied().unwrap_or("");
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
