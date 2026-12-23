//! What is on disk: objects, save points, `tree.json`, and the project's own files.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{at, Error, Loki, Point, PointId, Result, Tree, VERSION};

/// A stored file: the hash its bytes are kept under, and how many there are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    hash: String,
    pub size: u64,
}

/// A project's files by path, with `/` between folders on every platform.
pub type Files = BTreeMap<String, Stored>;

/// What a project folder holds.
#[derive(Default)]
pub(super) struct Scan {
    pub files: Files,
    pub not_stored: Vec<String>,
}

/// Names that are never part of a design, in any folder. Compared without case, because on macOS
/// and Windows `.LOKI` is `.loki`.
fn ignored(name: &str) -> bool {
    [".loki", ".git", ".ds_store", "thumbs.db"].contains(&name.to_lowercase().as_str())
}

impl Loki {
    pub(super) fn dir(&self) -> PathBuf {
        self.project.join(".loki")
    }

    /// Wait for any other process to finish with `.loki/`, then keep others out until the file is
    /// dropped. The system lets go of it if this process dies.
    pub(super) fn lock(&self) -> Result<File> {
        for folder in ["", "objects", "points", "tmp"] {
            make_folder(&self.dir().join(folder))?;
        }
        let path = self.dir().join("lock");
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(at(&path))?;
        lock.lock().map_err(at(&path))?;
        // What a process that died was writing: nothing points at it.
        let _ = std::fs::remove_file(self.writing());
        Ok(lock)
    }

    /// The one file being written: beside the project's files, not among them, and on the same
    /// disk so it can be renamed.
    fn writing(&self) -> PathBuf {
        self.dir().join("tmp").join("writing")
    }

    /// Write `bytes` to `path` so that it is either all there or not there at all.
    pub(super) fn write_whole(&self, path: &Path, bytes: &[u8]) -> Result<()> {
        let tmp = self.writing();
        let write = || -> io::Result<()> {
            step()?;
            let mut file = File::create(&tmp)?;
            file.write_all(bytes)?;
            if let Ok(old) = std::fs::metadata(path) {
                file.set_permissions(old.permissions())?;
            }
            // On disk before anything points to it, also across a power cut.
            file.sync_all()?;
            drop(file);
            step()?;
            std::fs::rename(&tmp, path)?;
            #[cfg(unix)]
            if let Some(folder) = path.parent() {
                File::open(folder)?.sync_all()?;
            }
            Ok(())
        };
        write().map_err(at(path))
    }

    fn object_path(&self, hash: &str) -> PathBuf {
        let (folder, name) = hash.split_at(2.min(hash.len()));
        self.dir().join("objects").join(folder).join(name)
    }

    fn put(&self, bytes: &[u8]) -> Result<Stored> {
        let stored = Stored {
            hash: hash(bytes),
            size: bytes.len() as u64,
        };
        let path = self.object_path(&stored.hash);
        if !path.exists() {
            if let Some(folder) = path.parent() {
                make_folder(folder)?;
            }
            let mut packed = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
            let packed = packed
                .write_all(bytes)
                .and_then(|()| packed.finish())
                .map_err(at(&path))?;
            self.write_whole(&path, &packed)?;
        }
        Ok(stored)
    }

    pub(super) fn get(&self, stored: &Stored) -> Result<Vec<u8>> {
        let path = self.object_path(&stored.hash);
        let file = File::open(&path).map_err(at(&path))?;
        let mut bytes = Vec::new();
        // One byte past the size is enough to see it is wrong, however far it would unpack.
        flate2::read::ZlibDecoder::new(file)
            .take(stored.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(at(&path))?;
        if bytes.len() as u64 != stored.size || hash(&bytes) != stored.hash {
            return Err(damaged(&path, "its contents do not match its name"));
        }
        Ok(bytes)
    }

    pub(super) fn write_point(&self, point: &Point) -> Result<PointId> {
        let bytes = json(point, &self.dir())?;
        let id = PointId(hash(&bytes));
        let path = self.point_path(&id);
        if !path.exists() {
            self.write_whole(&path, &bytes)?;
        }
        Ok(id)
    }

    fn point_path(&self, id: &PointId) -> PathBuf {
        self.dir().join("points").join(format!("{}.json", id.0))
    }

    pub(super) fn point(&self, id: &PointId) -> Result<Point> {
        // Ids are read from `tree.json`, and a project can come from anyone.
        if !is_hash(&id.0) {
            return Err(Error::NoPoint(id.0.clone()));
        }
        let path = self.point_path(id);
        let bytes = std::fs::read(&path).map_err(at(&path))?;
        if hash(&bytes) != id.0 {
            return Err(damaged(&path, "its contents do not match its name"));
        }
        let point: Point =
            serde_json::from_slice(&bytes).map_err(|error| damaged(&path, &error.to_string()))?;
        for (name, stored) in &point.files {
            if !is_inside(name) || !is_hash(&stored.hash) {
                return Err(damaged(&path, &format!("it names a file {name:?}")));
            }
            if parents(name).any(|folder| point.files.contains_key(folder)) {
                return Err(damaged(&path, &format!("{name:?} is inside another file")));
            }
        }
        Ok(point)
    }

    /// The one save point whose name starts with `prefix`.
    pub fn find(&self, prefix: &str) -> Result<PointId> {
        let folder = self.dir().join("points");
        let mut found = None;
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|name| name.strip_suffix(".json")) else {
                continue;
            };
            if !prefix.is_empty() && name.starts_with(prefix) {
                if found.is_some() {
                    return Err(Error::Ambiguous(prefix.to_owned()));
                }
                found = Some(PointId(name.to_owned()));
            }
        }
        found.ok_or_else(|| Error::NoPoint(prefix.to_owned()))
    }

    pub(super) fn read_tree(&self) -> Result<Tree> {
        #[derive(Deserialize)]
        struct Format {
            version: u32,
        }
        let path = self.dir().join("tree.json");
        let bytes = std::fs::read(&path).map_err(at(&path))?;
        let bad = |error: serde_json::Error| damaged(&path, &error.to_string());
        // The version first: a newer format may have fields this one does not know.
        let Format { version } = serde_json::from_slice(&bytes).map_err(bad)?;
        if version > VERSION {
            return Err(Error::Newer(version));
        }
        let mut tree: Tree = serde_json::from_slice(&bytes).map_err(bad)?;
        // The first Loki did not number its branches.
        let mut numbers = std::collections::BTreeSet::new();
        for branch in tree.branches.values_mut() {
            while !numbers.insert(branch.number) {
                branch.number += 1;
            }
        }
        Ok(tree)
    }

    pub(super) fn write_tree(&self, tree: &Tree) -> Result<()> {
        let path = self.dir().join("tree.json");
        self.write_whole(&path, &json(tree, &path)?)
    }

    /// Read every file of the project in `root`, storing each one when `store` is set.
    // ponytail: reads and hashes everything each time; keep sizes and times if a project is slow.
    pub(super) fn scan(&self, root: &Path, store: bool) -> Result<Scan> {
        let mut scan = Scan::default();
        let mut folders = vec![(root.to_path_buf(), String::new())];
        while let Some((folder, inside)) = folders.pop() {
            for entry in std::fs::read_dir(&folder).map_err(at(&folder))? {
                let entry = entry.map_err(at(&folder))?;
                let path = entry.path();
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    return Err(Error::NameNotText(path));
                };
                if ignored(name) {
                    continue;
                }
                let name = format!("{inside}{name}");
                let kind = entry.file_type().map_err(at(&path))?;
                if kind.is_dir() {
                    folders.push((path, format!("{name}/")));
                } else if kind.is_file() {
                    let bytes = std::fs::read(&path).map_err(at(&path))?;
                    let stored = if store {
                        self.put(&bytes)?
                    } else {
                        Stored {
                            hash: hash(&bytes),
                            size: bytes.len() as u64,
                        }
                    };
                    scan.files.insert(name, stored);
                } else {
                    scan.not_stored.push(name);
                }
            }
        }
        scan.not_stored.sort();
        Ok(scan)
    }

    /// Everything that could stop [`apply`](Self::apply) half way, before any file is touched.
    pub(super) fn check_can_apply(&self, files: &Files) -> Result<()> {
        check_links(&self.scan(&self.project, false)?.not_stored, files)?;
        for stored in files.values() {
            self.get(stored)?;
        }
        Ok(())
    }

    /// Make the files of the project in `root` exactly `files`. Every file there now must be in a
    /// save point, or be of no use.
    ///
    /// Doing it again after stopping part way gives the same result.
    pub(super) fn apply(&self, root: &Path, files: &Files) -> Result<()> {
        make_folder(root)?;
        let Scan {
            files: now,
            not_stored,
        } = self.scan(root, false)?;
        // Again here: a switch being finished was checked by another run, or by nobody.
        check_links(&not_stored, files)?;
        // Removals first: a new file can need a removed one's place, as a folder or in capitals.
        for name in now.keys().filter(|name| !files.contains_key(*name)) {
            let path = root.join(name);
            step().map_err(at(&path))?;
            std::fs::remove_file(&path).map_err(at(&path))?;
            for folder in parents(name) {
                // Stops at the first folder that still holds something.
                let folder = root.join(folder);
                let _ = std::fs::remove_file(folder.join(".DS_Store"));
                if step().and_then(|()| std::fs::remove_dir(folder)).is_err() {
                    break;
                }
            }
        }
        for (name, stored) in files {
            if now.get(name) == Some(stored) {
                continue;
            }
            let path = root.join(name);
            if let Some(folder) = path.parent().filter(|folder| !folder.is_dir()) {
                step().map_err(at(folder))?;
                std::fs::create_dir_all(folder).map_err(at(folder))?;
            }
            self.write_whole(&path, &self.get(stored)?)?;
        }
        Ok(())
    }
}

/// Refuse to write `files` through a link, which can lead anywhere on the disk.
fn check_links(links: &[String], files: &Files) -> Result<()> {
    for link in links {
        let on_the_way = |name: &String| {
            name == link
                || parents(name).any(|folder| folder == link)
                || parents(link).any(|folder| folder == name)
        };
        if files.keys().any(on_the_way) {
            return Err(Error::InTheWay(link.clone()));
        }
    }
    Ok(())
}

/// One of Loki's own folders, made if it is not there. A link is refused: a project can come from
/// anyone, and Loki writes and removes files in here.
pub(super) fn make_folder(folder: &Path) -> Result<()> {
    match std::fs::symlink_metadata(folder) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => Err(Error::InTheWay(folder.display().to_string())),
        Err(_) => {
            step().map_err(at(folder))?;
            std::fs::create_dir(folder).map_err(at(folder))
        }
    }
}

/// The folders `name` is in, innermost first.
fn parents(name: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(name.rsplit_once('/'), |(folder, _)| folder.rsplit_once('/'))
        .map(|(folder, _)| folder)
}

/// Whether a path from a save point stays in the project and out of Loki's own folder.
fn is_inside(name: &str) -> bool {
    name.split('/').all(|part| {
        let elsewhere = cfg!(windows) && part.contains(['\\', ':']);
        !part.is_empty() && part != "." && part != ".." && !ignored(part) && !elsewhere
    })
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(super) fn json(value: &impl Serialize, path: &Path) -> Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|error| damaged(path, &error.to_string()))
}

pub(super) fn damaged(path: &Path, why: &str) -> Error {
    Error::Damaged {
        path: path.to_path_buf(),
        why: why.to_owned(),
    }
}

/// Called before every change to the disk, so a test can stop at each one.
#[cfg(not(test))]
fn step() -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
pub(super) use stopping::step;

#[cfg(test)]
pub(super) mod stopping {
    use std::cell::Cell;
    use std::io;

    thread_local! {
        /// How many more changes happen before everything stops.
        pub static LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    pub fn step() -> io::Result<()> {
        LEFT.with(|left| match left.get() {
            0 => Err(io::Error::other("stopped here")),
            n => {
                left.set(n - 1);
                Ok(())
            }
        })
    }
}
