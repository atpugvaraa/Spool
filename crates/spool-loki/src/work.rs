//! Work folders: a branch as a project folder of its own, so an agent edits plain files without
//! touching the project someone has open, and several agents work side by side.
//!
//! Nobody has to say when they are done. [`Loki::collect`] makes save points of whatever changed
//! in the work folders, and brings a folder up to date when its branch moved on without it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use spool_source::manifest::Manifest;

use super::store::{damaged, json, make_folder};
use super::{at, checked_name, About, Loki, PointId, Result};

/// A branch and the folder to work on it in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Work {
    pub branch: String,
    pub folder: PathBuf,
}

/// A save point made from a work folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Collected {
    pub branch: String,
    pub point: PointId,
}

/// `work.json`: which branch a work folder is of, and the save point it was last level with.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Note {
    branch: String,
    level: PointId,
}

impl Loki {
    /// Start a branch from the folder as it is, for `by` to try `why` on, and make it a work
    /// folder. Without a `name` it is called after what it is for.
    pub fn start(&self, name: Option<&str>, why: &str, by: Option<&str>) -> Result<Work> {
        let name = match name {
            Some(name) => checked_name(name)?.to_owned(),
            None => name_from(why),
        };
        let mut held = self.hold(&About::named("Start"))?;
        self.save_current(&mut held.tree, &About::automatic())?;
        let name = held.tree.free_name(&name);
        let level = held.tree.branch(&held.tree.current)?.tip.clone();
        let branch = held.tree.add(&name, level.clone());
        branch.by = by.map(str::to_owned);
        branch.why = Some(why.trim().to_owned()).filter(|why| !why.is_empty());
        let place = self.work().join(branch.number.to_string());
        self.write_tree(&held.tree)?;
        make_folder(&self.work())?;
        make_folder(&place)?;
        let folder = self.work_folder(&place);
        self.apply(&folder, &self.point(&level)?.files)?;
        // Last: a work folder without its note was never finished, and is not looked at.
        self.write_note(&place, &name, &level)?;
        Ok(Work {
            branch: name,
            folder,
        })
    }

    /// The work folders there are.
    pub fn works(&self) -> Result<Vec<Work>> {
        let mut works = Vec::new();
        for place in self.places()? {
            if let Some(note) = self.read_note(&place)? {
                works.push(Work {
                    branch: note.branch,
                    folder: self.work_folder(&place),
                });
            }
        }
        Ok(works)
    }

    /// Make save points of what changed in the work folders.
    ///
    /// A folder something was written to less than `quiet` ago is left for later: its files may be
    /// half way through a change.
    pub fn collect(&self, quiet: Duration) -> Result<Vec<Collected>> {
        let mut collected = Vec::new();
        if !self.started() || self.places()?.is_empty() {
            return Ok(collected);
        }
        let mut held = self.hold(&About::default())?;
        for place in self.places()? {
            let Some(note) = self.read_note(&place)? else {
                continue;
            };
            let folder = self.work_folder(&place);
            let recent = |at: SystemTime| at.elapsed().is_ok_and(|ago| ago < quiet);
            if !folder.join("lamine.yaml").is_file() || newest(&folder).is_some_and(recent) {
                continue;
            }
            let branch = held.tree.branch(&note.branch)?.clone();
            list_layers(&folder);
            let files = self.scan(&folder, true)?.files;
            let tip = self.point(&branch.tip)?.files;
            if files == tip {
                self.write_note(&place, &note.branch, &branch.tip)?;
                continue;
            }
            let level = self.point(&note.level)?.files;
            if files == level {
                // Someone else moved the branch on: the folder follows.
                self.apply(&folder, &tip)?;
                self.write_note(&place, &note.branch, &branch.tip)?;
                continue;
            }
            let about = About {
                by: branch.by.clone(),
                ..About::automatic()
            };
            let mut name = note.branch.clone();
            if branch.tip != note.level {
                // Both went on from the same save point. Neither is thrown away: the folder's
                // side becomes a branch of its own.
                let tips = held.tree.branches.iter();
                let made = tips.filter(|(_, other)| other.number > branch.number);
                let mut made = made.map(|(name, other)| (name.clone(), other.tip.clone()));
                let again = made.find_map(|(name, tip)| {
                    let same = self.point(&tip).is_ok_and(|point| point.files == files);
                    same.then_some((name, tip))
                });
                if let Some((name, tip)) = again {
                    // This got as far as the branch the last time, and stopped.
                    self.write_note(&place, &name, &tip)?;
                    continue;
                }
                name = held.tree.free_name(&name);
                let new = held.tree.add(&name, note.level.clone());
                new.by.clone_from(&branch.by);
                new.why.clone_from(&branch.why);
            }
            let made = self.add_point(
                &mut held.tree,
                &name,
                note.level.clone(),
                &level,
                files,
                &about,
            )?;
            if let Some(point) = made {
                self.write_note(&place, &name, &point)?;
                collected.push(Collected {
                    branch: name,
                    point,
                });
            }
        }
        Ok(collected)
    }

    /// When anything outside the project's own files last changed here, for noticing that another
    /// program did something without reading it all.
    pub fn touched(&self) -> Option<SystemTime> {
        let tree = std::fs::metadata(self.dir().join("tree.json")).ok()?;
        let places = self.places().ok()?;
        let works = places.iter().filter_map(|place| newest(place));
        works.chain(tree.modified().ok()).max()
    }

    fn work(&self) -> PathBuf {
        self.dir().join("work")
    }

    /// The folder for each work folder and its note, in order.
    fn places(&self) -> Result<Vec<PathBuf>> {
        let work = self.work();
        if !work.exists() {
            return Ok(Vec::new());
        }
        make_folder(&work)?;
        let entries = std::fs::read_dir(&work).map_err(at(&work))?.flatten();
        let mut places: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
        places.retain(|place| make_folder(place).is_ok());
        places.sort();
        Ok(places)
    }

    /// Named like the project, so it is one: the app and the command line open it.
    fn work_folder(&self, place: &Path) -> PathBuf {
        place.join(self.project.file_name().unwrap_or("work.spool".as_ref()))
    }

    fn read_note(&self, place: &Path) -> Result<Option<Note>> {
        let path = place.join("work.json");
        let Ok(bytes) = std::fs::read(&path) else {
            return Ok(None);
        };
        let note = serde_json::from_slice(&bytes);
        note.map(Some)
            .map_err(|error| damaged(&path, &error.to_string()))
    }

    fn write_note(&self, place: &Path, branch: &str, level: &PointId) -> Result<()> {
        let note = Note {
            branch: branch.to_owned(),
            level: level.clone(),
        };
        if self.read_note(place)?.as_ref() == Some(&note) {
            return Ok(());
        }
        let path = place.join("work.json");
        self.write_whole(&path, &json(&note, &path)?)
    }
}

/// Bring `lamine.yaml` in line with the markup, which says what layers there are: whoever writes
/// a page does not have to list them too.
///
/// A folder this cannot be done for is left as it is, and reading the design says what is wrong.
fn list_layers(folder: &Path) {
    let Some(sources) = pages(folder, folder) else {
        return;
    };
    let path = folder.join("lamine.yaml");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let Ok(listed) = Manifest::from_yaml(&text) else {
        return;
    };
    let Ok(next) = spool_source::reader::adopt(&listed, &sources) else {
        return;
    };
    if next == listed || next.nodes.is_empty() {
        return;
    }
    let written = Manifest::merge_into(&text, &next).or_else(|_| next.to_yaml());
    if let Ok(written) = written {
        // Its own copy of the design: if this is cut short, the next look does it again.
        let _ = std::fs::write(&path, written);
    }
}

/// The HTML files in `folder`, by their path from `root`.
fn pages(root: &Path, folder: &Path) -> Option<BTreeMap<String, String>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let (path, kind) = (entry.path(), entry.file_type().ok()?);
        if kind.is_dir() && entry.file_name() != ".loki" {
            found.append(&mut pages(root, &path)?);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "html" || e == "htm") {
            let name = path.strip_prefix(root).ok()?.to_str()?.replace('\\', "/");
            found.insert(name, std::fs::read_to_string(&path).ok()?);
        }
    }
    Some(found)
}

/// The project a work folder is part of, or `path` when it is not one.
pub(super) fn project_of(path: PathBuf) -> PathBuf {
    let whole = std::path::absolute(&path).unwrap_or_else(|_| path.clone());
    // X.spool/.loki/work/<n>/X.spool
    let mut up = whole.ancestors().skip(2);
    let is =
        |folder: Option<&Path>, name: &str| folder.and_then(Path::file_name) == Some(name.as_ref());
    if is(up.next(), "work") && is(up.next(), ".loki") {
        if let Some(project) = up.next() {
            return project.to_path_buf();
        }
    }
    path
}

/// A branch name out of a sentence: "Make the hero bolder and warmer" is "Make the hero bolder and".
fn name_from(why: &str) -> String {
    let words = why.split(|c: char| c.is_whitespace() || c.is_control());
    let mut name = String::new();
    for word in words.filter(|word| !word.is_empty()).take(5) {
        if name.chars().count() + word.chars().count() > 40 {
            break;
        }
        if !name.is_empty() {
            name.push(' ');
        }
        name.push_str(word);
    }
    let name = name.trim_end_matches(|c: char| c.is_ascii_punctuation());
    if name.is_empty() {
        "Idea".to_owned()
    } else {
        name.to_owned()
    }
}

/// When the newest file or folder in `folder` changed.
fn newest(folder: &Path) -> Option<SystemTime> {
    let own = std::fs::metadata(folder).ok()?.modified().ok();
    let entries = std::fs::read_dir(folder).ok()?.flatten();
    let inside = entries.filter_map(|entry| {
        if entry.file_type().ok()?.is_dir() {
            newest(&entry.path())
        } else {
            entry.metadata().ok()?.modified().ok()
        }
    });
    inside.chain(own).max()
}
