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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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
}
