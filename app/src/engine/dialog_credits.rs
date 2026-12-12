//! The Credits dialog: the people and projects behind the editor.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/credits.rs`. This unit is the
//! model only: the types, the ordering and the formatting the dialog will draw
//! from. The GPUI drawing and its window tests come next.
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

use std::cmp::Ordering;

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
