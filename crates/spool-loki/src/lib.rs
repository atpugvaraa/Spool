//! Loki: branches for designs. docs/11-loki.md has the words, the rules and why.
//!
//! The project folder always holds one branch as ordinary files. Everything else is in `.loki/`:
//!
//! ```text
//! .loki/
//!   objects/ab/cdef…     a file's bytes, compressed, named by their SHA-256
//!   points/<sha>.json    a save point: its files, its parents, its name
//!   tree.json            the branches, which one the folder holds, and a switch under way
//!   work/<n>/X.spool     a branch as a project folder of its own, for an agent to work in
//!   tmp/  lock
//! ```
//!
//! Objects and save points are only ever added. `tree.json` is the one file that is replaced, by
//! one rename and after everything it points to is on disk, so stopping at any moment leaves
//! either the state before or the state after.
//!
//! Switching replaces many files, which no single rename covers. It is written down in `tree.json`
//! first, and whoever opens the project next finishes it.

mod design;
mod store;
mod work;

use std::collections::btree_map::{BTreeMap, Entry};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use design::{changes_in_words, picture};
pub use store::{Files, Stored};
pub use work::{Collected, Work};

/// The branch a project starts with.
pub const TRUNK: &str = "trunk";

const VERSION: u32 = 1;

/// Why something could not be done. No work is lost: a switch that stops part way is finished the
/// next time the project is used.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{} is not a Spool project: it has no lamine.yaml", .0.display())]
    NotAProject(PathBuf),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{} is damaged: {why}", path.display())]
    Damaged { path: PathBuf, why: String },
    #[error("this project's branches were written by a newer Spool (format {0})")]
    Newer(u32),
    #[error("there is no branch named \"{0}\"")]
    NoBranch(String),
    #[error("there is already a branch named \"{0}\"")]
    Exists(String),
    #[error("a branch needs a name of 1 to 100 characters on one line")]
    BadName,
    #[error("\"{0}\" is the branch you are on. Switch to another one before pruning it")]
    OnIt(String),
    #[error("\"{0}\" is pruned. Regrow it first")]
    Pruned(String),
    #[error("no save point starts with \"{0}\"")]
    NoPoint(String),
    #[error("more than one save point starts with \"{0}\"")]
    Ambiguous(String),
    #[error("{0} cannot be stored: its name is not valid text")]
    NameNotText(PathBuf),
    #[error("this save point does not open as a design: {0}")]
    Unreadable(String),
    #[error("{0} is a link where Loki needs a file or a folder. Move it away and try again")]
    InTheWay(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// A save point's name, the hash of its contents.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PointId(String);

impl PointId {
    /// The whole name.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Enough of it to tell save points apart by eye.
    pub fn short(&self) -> &str {
        self.0.get(..8).unwrap_or(&self.0)
    }
}

/// The project as it was at one moment.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Point {
    pub name: String,
    /// When it was made (Unix seconds).
    pub time: u64,
    /// Who made it: a person or an agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What the changes were for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Made by itself rather than asked for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
    /// The save points it was made from: none for the first, two for a graft.
    pub parents: Vec<PointId>,
    pub files: Files,
}

/// What to write on a save point.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    /// Empty: worked out from what changed in the design ([`changes_in_words`]).
    pub name: String,
    pub by: Option<String>,
    pub why: Option<String>,
    pub auto: bool,
    /// Make one even when nothing changed since the last.
    pub even_if_same: bool,
    /// The newest save point of a branch whose changes are in the folder too.
    pub grafts: Option<PointId>,
}

impl About {
    pub fn named(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            ..Self::default()
        }
    }

    /// A save point nobody asked for, named after what changed.
    pub fn automatic() -> Self {
        Self {
            auto: true,
            ..Self::default()
        }
    }

    fn point(&self, parents: Vec<PointId>, files: Files) -> Point {
        Point {
            name: self.name.clone(),
            time: now(),
            by: self.by.clone(),
            why: self.why.clone(),
            auto: self.auto,
            parents: parents.into_iter().chain(self.grafts.clone()).collect(),
            files,
        }
    }
}

/// A named line of work.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    /// Its newest save point.
    pub tip: PointId,
    /// Never used twice in a project. New layers drawn on the branch take their ids from it, so
    /// two branches never give different layers the same id.
    #[serde(default)]
    pub number: u32,
    /// Who it was made for, when that was said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// What it was made to try.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Put away: out of the way, with everything it holds.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pruned: bool,
}

/// `tree.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Tree {
    version: u32,
    /// The branch the folder holds.
    current: String,
    branches: BTreeMap<String, Branch>,
    /// The branch the folder is being changed to, while it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    switching: Option<String>,
}

impl Tree {
    fn branch(&self, name: &str) -> Result<&Branch> {
        self.branches
            .get(name)
            .ok_or_else(|| Error::NoBranch(name.to_owned()))
    }

    /// Add a branch, or move an existing one to `tip`.
    fn add(&mut self, name: &str, tip: PointId) -> &mut Branch {
        let highest = self.branches.values().map(|branch| branch.number).max();
        let number = highest.map_or(0, |highest| highest + 1);
        let branch = self.branches.entry(name.to_owned());
        let branch = branch.or_insert_with(|| Branch {
            tip: tip.clone(),
            number,
            by: None,
            why: None,
            pruned: false,
        });
        branch.tip = tip;
        branch
    }

    /// `name`, or `name 2` and so on while there is a branch called that. Names that differ only
    /// in capitals read as the same branch.
    fn free_name(&self, name: &str) -> String {
        let taken = |name: &str| {
            let name = name.to_lowercase();
            self.branches.keys().any(|old| old.to_lowercase() == name)
        };
        let numbered = (2..).map(|n| format!("{name} {n}"));
        std::iter::once(name.to_owned())
            .chain(numbered)
            .find(|name| !taken(name))
            .unwrap_or_default()
    }
}

/// How the folder differs from its branch's newest save point.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl Changes {
    fn between(before: &Files, after: &Files) -> Self {
        let mut out = Self::default();
        for (path, file) in after {
            match before.get(path) {
                None => out.added.push(path.clone()),
                Some(old) if old != file => out.changed.push(path.clone()),
                Some(_) => {}
            }
        }
        out.removed = before
            .keys()
            .filter(|path| !after.contains_key(*path))
            .cloned()
            .collect();
        out
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.changed.is_empty() && self.removed.is_empty()
    }
}

/// Where a project stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    pub current: String,
    pub branches: BTreeMap<String, Branch>,
    /// What has changed since the current branch's newest save point.
    pub changes: Changes,
    /// Links and other things in the folder that are not files. They stay where they are,
    /// whatever branch the folder holds.
    pub not_stored: Vec<String>,
}

/// A project's branches.
#[derive(Clone, Debug)]
pub struct Loki {
    project: PathBuf,
}

/// Loki's folder, held against every other process while something is done.
struct Held {
    tree: Tree,
    /// The tree was made just now: the first save point holds the folder as it is.
    new: bool,
    _lock: File,
}

impl Loki {
    /// The branches of the project at `project`. Writes nothing.
    pub fn open(project: impl Into<PathBuf>) -> Result<Self> {
        // A work folder is part of the project it was made from.
        let project = work::project_of(project.into());
        if !project.join("lamine.yaml").is_file() {
            return Err(Error::NotAProject(project));
        }
        Ok(Self { project })
    }

    fn started(&self) -> bool {
        self.dir().join("tree.json").exists()
    }

    /// Where the project stands, or `None` before its first save point.
    pub fn status(&self) -> Result<Option<Status>> {
        if !self.started() {
            return Ok(None);
        }
        let held = self.hold(&About::default())?;
        let scan = self.scan(&self.project, false)?;
        let before = self.point(&held.tree.branch(&held.tree.current)?.tip)?;
        Ok(Some(Status {
            changes: Changes::between(&before.files, &scan.files),
            current: held.tree.current,
            branches: held.tree.branches,
            not_stored: scan.not_stored,
        }))
    }

    /// Make a save point of the folder on its branch. `None` when nothing has changed since the
    /// last one.
    pub fn save(&self, about: &About) -> Result<Option<PointId>> {
        let mut held = self.hold(about)?;
        if held.new {
            return Ok(Some(held.tree.branch(&held.tree.current)?.tip.clone()));
        }
        self.save_current(&mut held.tree, about)
    }

    /// Start a branch from the folder as it is, or from the save point `at`. The folder stays on
    /// the branch it is on.
    pub fn branch(&self, name: &str, at: Option<&PointId>) -> Result<PointId> {
        let name = checked_name(name)?;
        let mut held = self.hold(&About::named("Start"))?;
        if held.tree.free_name(name) != name {
            return Err(Error::Exists(name.to_owned()));
        }
        let tip = match at {
            Some(at) => {
                self.point(at)?;
                at.clone()
            }
            None => {
                self.save_current(&mut held.tree, &About::automatic())?;
                held.tree.branch(&held.tree.current)?.tip.clone()
            }
        };
        held.tree.add(name, tip.clone());
        self.write_tree(&held.tree)?;
        Ok(tip)
    }

    /// Start a branch from the current one's newest save point, under the first free name like
    /// `name`, with `number` when no branch had it.
    pub fn branch_as(&self, name: &str, number: u32) -> Result<(String, PointId)> {
        let mut held = self.hold(&About::named("Start"))?;
        let name = held.tree.free_name(checked_name(name)?);
        let tip = held.tree.branch(&held.tree.current)?.tip.clone();
        let free = held.tree.branches.values().all(|b| b.number != number);
        let branch = held.tree.add(&name, tip.clone());
        if free {
            branch.number = number;
        }
        self.write_tree(&held.tree)?;
        Ok((name, tip))
    }

    /// Change the folder to the branch `name`. Changes not in a save point yet become one on the
    /// branch being left, which is returned.
    pub fn switch(&self, name: &str) -> Result<Option<PointId>> {
        let mut held = self.hold(&About::named("Start"))?;
        let branch = held.tree.branch(name)?;
        if branch.pruned {
            return Err(Error::Pruned(name.to_owned()));
        }
        if held.tree.current == name {
            return Ok(None);
        }
        let files = self.point(&branch.tip)?.files;
        self.check_can_apply(&files)?;
        let saved = self.save_current(&mut held.tree, &About::automatic())?;
        held.tree.switching = Some(name.to_owned());
        self.write_tree(&held.tree)?;
        self.finish_switch(&mut held.tree)?;
        Ok(saved)
    }

    /// Put a branch away. It keeps everything and [`regrow`](Self::regrow) brings it back.
    pub fn prune(&self, name: &str) -> Result<()> {
        self.set_pruned(name, true)
    }

    /// Bring a pruned branch back.
    pub fn regrow(&self, name: &str) -> Result<()> {
        self.set_pruned(name, false)
    }

    fn set_pruned(&self, name: &str, pruned: bool) -> Result<()> {
        if !self.started() {
            return Err(Error::NoBranch(name.to_owned()));
        }
        let mut held = self.hold(&About::default())?;
        held.tree.branch(name)?;
        if pruned && held.tree.current == name {
            return Err(Error::OnIt(name.to_owned()));
        }
        if let Some(branch) = held.tree.branches.get_mut(name) {
            branch.pruned = pruned;
        }
        self.write_tree(&held.tree)
    }

    /// Make a save point on a branch the folder is not on. `edit` is given a folder that holds the
    /// branch and changes it there. `None` when nothing changed.
    pub fn commit<E: From<Error>>(
        &self,
        name: &str,
        about: &About,
        edit: impl FnOnce(&Path) -> std::result::Result<(), E>,
    ) -> std::result::Result<Option<PointId>, E> {
        let mut held = self.hold(&About::named("Start"))?;
        let branch = held.tree.branch(name)?;
        if held.tree.current == name {
            return Err(Error::OnIt(name.to_owned()).into());
        }
        let parent = branch.tip.clone();
        let before = self.point(&parent)?.files;
        let folder = self.dir().join("tmp").join("edit.spool");
        self.apply(&folder, &before)?;
        edit(&folder)?;
        let files = self.scan(&folder, true)?.files;
        Ok(self.add_point(&mut held.tree, name, parent, &before, files, about)?)
    }

    /// Make the folder what the branch `name` holds, as a save point of the branch it is on.
    ///
    /// Only where nothing happened here since `name` was started: the result is then its files as
    /// they are, down to the byte. `None`, with nothing done, when something did.
    pub fn graft(&self, name: &str, about: &About) -> Result<Option<PointId>> {
        let mut held = self.hold(about)?;
        let from = held.tree.branch(name)?.tip.clone();
        let current = held.tree.current.clone();
        let here = held.tree.branch(&current)?.tip.clone();
        let before = self.point(&here)?.files;
        let level = self.base(&from, &here)?.as_ref() == Some(&here);
        if current == name || !level || self.scan(&self.project, true)?.files != before {
            return Ok(None);
        }
        let files = self.point(&from)?.files;
        self.check_can_apply(&files)?;
        let about = About {
            grafts: Some(from),
            ..about.clone()
        };
        // Stored together with the save point: if this stops here, the next use finishes it.
        held.tree.switching = Some(current.clone());
        let made = self.add_point(&mut held.tree, &current, here, &before, files, &about)?;
        self.finish_switch(&mut held.tree)?;
        Ok(made)
    }

    /// The newest save point both `a` and `b` came from.
    pub fn base(&self, a: &PointId, b: &PointId) -> Result<Option<PointId>> {
        let behind = |id: &PointId| -> Result<BTreeMap<PointId, u64>> {
            let mut found = BTreeMap::new();
            let mut next = vec![id.clone()];
            while let Some(id) = next.pop() {
                if let Entry::Vacant(new) = found.entry(id) {
                    let point = self.point(new.key())?;
                    next.extend(point.parents);
                    new.insert(point.time);
                }
            }
            Ok(found)
        };
        let (a, b) = (behind(a)?, behind(b)?);
        let mut shared: Vec<PointId> = a.into_keys().filter(|id| b.contains_key(id)).collect();
        // One that another shared one came from is not the newest, whatever the clocks said.
        let mut older = std::collections::BTreeSet::new();
        for id in &shared {
            older.extend(self.point(id)?.parents);
        }
        shared.retain(|id| !older.contains(id));
        Ok(shared.into_iter().max_by_key(|id| b.get(id).copied()))
    }

    /// A branch's save points, newest first: the one the folder holds when `name` is `None`.
    pub fn log(&self, name: Option<&str>) -> Result<Vec<(PointId, Point)>> {
        if !self.started() {
            return match name {
                Some(name) => Err(Error::NoBranch(name.to_owned())),
                None => Ok(Vec::new()),
            };
        }
        let held = self.hold(&About::default())?;
        let name = name.unwrap_or(&held.tree.current);
        let mut next = Some(held.tree.branch(name)?.tip.clone());
        let mut points = Vec::new();
        // The first parent is the branch's own line; a graft's second is where it came from.
        while let Some(id) = next {
            let point = self.point(&id)?;
            next = point.parents.first().cloned();
            points.push((id, point));
        }
        Ok(points)
    }

    /// Take Loki's folder, starting it with a save point called `first` when there is none, and
    /// finish a switch that was interrupted.
    fn hold(&self, first: &About) -> Result<Held> {
        let lock = self.lock()?;
        if self.started() {
            let mut tree = self.read_tree()?;
            if tree.switching.is_some() {
                self.rescue_edits(&mut tree)?;
                self.finish_switch(&mut tree)?;
            }
            return Ok(Held {
                tree,
                new: false,
                _lock: lock,
            });
        }
        let mut first = first.clone();
        if first.name.is_empty() {
            first.name = "Start".to_owned();
        }
        let files = self.scan(&self.project, true)?.files;
        let tip = self.write_point(&first.point(Vec::new(), files))?;
        let mut tree = Tree {
            version: VERSION,
            current: TRUNK.to_owned(),
            branches: BTreeMap::new(),
            switching: None,
        };
        tree.add(TRUNK, tip);
        self.write_tree(&tree)?;
        Ok(Held {
            tree,
            new: true,
            _lock: lock,
        })
    }

    /// Save the folder on the current branch, unless its newest save point already holds it.
    fn save_current(&self, tree: &mut Tree, about: &About) -> Result<Option<PointId>> {
        let current = tree.current.clone();
        let parent = tree.branch(&current)?.tip.clone();
        let files = self.scan(&self.project, true)?.files;
        let before = self.point(&parent)?.files;
        self.add_point(tree, &current, parent, &before, files, about)
    }

    /// Move a branch on to a new save point holding `files`, unless they are what it holds.
    fn add_point(
        &self,
        tree: &mut Tree,
        branch: &str,
        parent: PointId,
        before: &Files,
        files: Files,
        about: &About,
    ) -> Result<Option<PointId>> {
        if *before == files && about.grafts.is_none() && !about.even_if_same {
            return Ok(None);
        }
        let mut about = about.clone();
        if about.name.is_empty() {
            about.name = self.name_for(before, &files);
        }
        let tip = self.write_point(&about.point(vec![parent], files))?;
        tree.add(branch, tip.clone());
        self.write_tree(tree)?;
        Ok(Some(tip))
    }

    /// Make the folder what `tree.switching` names, then say it is.
    fn finish_switch(&self, tree: &mut Tree) -> Result<()> {
        let Some(to) = tree.switching.clone() else {
            return Ok(());
        };
        let files = self.point(&tree.branch(&to)?.tip)?.files;
        self.apply(&self.project, &files)?;
        tree.current = to;
        tree.switching = None;
        self.write_tree(tree)
    }

    /// Before an interrupted switch is finished: files edited since it stopped are in no save
    /// point, and finishing would replace them. The folder then becomes a branch of its own.
    fn rescue_edits(&self, tree: &mut Tree) -> Result<()> {
        let files = self.scan(&self.project, true)?.files;
        let mut tips = Vec::new();
        for branch in tree.branches.values() {
            tips.push(self.point(&branch.tip)?.files);
        }
        let known = |(path, file): (&String, &Stored)| {
            tips.iter().any(|files| files.get(path) == Some(file))
        };
        if files.iter().all(known) {
            return Ok(());
        }
        let name = tree.free_name("rescued");
        let about = About::named("Edits made while a switch was interrupted");
        let parent = tree.branch(&tree.current)?.tip.clone();
        let tip = self.write_point(&about.point(vec![parent], files))?;
        tree.add(&name, tip);
        self.write_tree(tree)
    }
}

fn checked_name(name: &str) -> Result<&str> {
    let name = name.trim();
    let length = name.chars().count();
    if length == 0 || length > 100 || name.chars().any(char::is_control) {
        return Err(Error::BadName);
    }
    Ok(name)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or_default()
}

/// The error for a failed operation on `path`.
fn at(path: &Path) -> impl FnOnce(io::Error) -> Error + '_ {
    move |source| Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

#[cfg(test)]
mod tests;
