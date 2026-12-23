//! Recovery copies: unsaved work that outlives the process.
//!
//! While the editor runs, every document with unsaved changes is written to a folder of this
//! run's own, beside the preferences, a couple of seconds after it last changed. The copy goes
//! when the document is saved or its tab is closed. Anything else that ends the run — a crash, a
//! kill, a quit with unsaved changes — leaves it, and the next run offers it back.
//!
//! A run holds a lock on its folder. The system lets go of it when the process ends, however it
//! ends, so a folder whose lock can be taken belongs to a run that is over.
//!
//! The copy is the engine's document, not the project's source: unsaved work includes edits the
//! source cannot hold. The project itself is never written from here.

use std::collections::HashMap;
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_format::{Branch, Version};

/// How long after a change its copy is written, at most.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// A copy left behind, to offer back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Left {
    copy: PathBuf,
    /// The document's name.
    pub name: String,
    /// The project it was open as, if it was one.
    pub project: Option<PathBuf>,
}

impl Left {
    /// The file `file.recover` reads.
    pub fn path(&self) -> &Path {
        &self.copy
    }
}

/// One open document, as a copy of it would be written now.
pub struct Open {
    uid: u64,
    /// It holds something closing it would lose.
    unsaved: bool,
    project: Option<PathBuf>,
    name: String,
    page: NodeId,
    doc: Arc<Document>,
    versions: Vec<Version>,
    branches: Vec<Branch>,
}

/// The documents open in `session`, `project` being the tab and folder of the open project.
///
/// A branch tab is not one of its own: its edits are in the document it is a branch of.
pub fn open_documents(session: &Session, project: Option<(u64, &Path)>) -> Vec<Open> {
    let documents = session.docs.iter().filter(|ds| ds.branch_of.is_none());
    documents
        .map(|ds| {
            let folder = project.filter(|(uid, _)| *uid == ds.uid);
            let branches = figcraft_engine::branches::current(session, ds.uid);
            // Saving a project writes its source, which has no place for branches or named
            // versions: those stay unsaved however often it is saved.
            let unwritable = !branches.is_empty() || ds.versions.iter().any(|v| !v.auto);
            Open {
                uid: ds.uid,
                unsaved: ds.is_dirty() || (folder.is_some() && unwritable),
                project: folder.map(|(_, root)| root.to_path_buf()),
                name: ds.document_itself().name.clone(),
                page: ds.page,
                doc: ds.document_itself().clone(),
                versions: ds.versions.clone(),
                branches,
            }
        })
        .collect()
}

/// What a copy holds, for telling whether the document has moved on since.
struct Held {
    docs: Vec<Arc<Document>>,
    labels: Vec<String>,
}

impl Held {
    fn of(open: &Open) -> Self {
        let mut docs = vec![Arc::clone(&open.doc)];
        let mut labels = vec![open.name.clone(), format!("{:?}", open.project)];
        let label = |v: &Version| format!("{} {} {}", v.id, v.name, v.description);
        labels.extend(open.versions.iter().map(label));
        for branch in &open.branches {
            docs.push(Arc::clone(&branch.head));
            docs.push(Arc::clone(&branch.base));
            labels.push(format!("{} {} {:?}", branch.id, branch.name, branch.state));
            labels.extend(branch.versions.iter().map(label));
        }
        Self { docs, labels }
    }

    fn same(&self, other: &Self) -> bool {
        self.labels == other.labels
            && self.docs.len() == other.docs.len()
            && self
                .docs
                .iter()
                .zip(&other.docs)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// The newest turn taken for each document: a slow write never replaces a later one, nor brings
/// back a copy that was removed meanwhile.
type Turns = Arc<Mutex<HashMap<u64, u64>>>;

/// A copy to write. Encoding takes a while for a large document, so this can run on any thread.
pub struct Job {
    open: Open,
    copy: PathBuf,
    turn: u64,
    turns: Turns,
}

impl Job {
    /// Write the copy, unless a later turn has been taken for its document.
    pub fn run(self) -> io::Result<()> {
        let mut doc = (*self.open.doc).clone();
        doc.current_page = Some(self.open.page);
        let bytes = figcraft_format::save_bytes_with_history(
            &doc,
            None,
            &self.open.versions,
            &self.open.branches,
        )
        .map_err(io::Error::other)?;
        let about = serde_json::json!({"name": self.open.name, "project": self.open.project});
        let turns = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        if turns.get(&self.open.uid) != Some(&self.turn) {
            return Ok(());
        }
        // What the copy is of goes first: a copy is never there without it.
        figcraft_format::write_file_atomic(&about_path(&self.copy), about.to_string().as_bytes())?;
        figcraft_format::write_file_atomic(&self.copy, &bytes)
    }
}

/// A folder of copies, held by the run that owns it.
struct Folder {
    path: PathBuf,
    lock: File,
}

impl Folder {
    /// The folder at `path`, if no run holds it.
    fn take(path: PathBuf) -> io::Result<Option<Self>> {
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => Ok(Some(Self { path, lock })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// The copies in it.
    fn copies(&self) -> Vec<PathBuf> {
        let mut copies: Vec<PathBuf> = std::fs::read_dir(&self.path)
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|ext| ext == "figcraft"))
            .collect();
        copies.sort();
        copies
    }

    /// Let go of it, removing it when it holds no copy.
    fn release(self) {
        let empty = self.copies().is_empty();
        let Self { path, lock } = self;
        drop(lock);
        if empty {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

/// This run's copies, and the ones earlier runs left.
pub struct Recovery {
    own: Option<Folder>,
    earlier: Vec<Folder>,
    /// What each document's copy holds; `None` when it is to be written again regardless.
    held: HashMap<u64, Option<Held>>,
    turns: Turns,
    turn: u64,
}

impl Recovery {
    /// Start keeping copies under `root`, taking over what finished runs left there.
    pub fn start(root: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(root)?;
        // Runs start one at a time, so none is mistaken for finished before it holds its lock.
        let starting = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("starting"))?;
        starting.lock()?;
        let mut earlier = Vec::new();
        for entry in std::fs::read_dir(root)?.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            match Folder::take(entry.path()) {
                Ok(Some(folder)) if folder.copies().is_empty() => folder.release(),
                Ok(Some(folder)) => earlier.push(folder),
                Ok(None) => {}
                Err(error) => eprintln!("spool_recovery skipped a folder: {error}"),
            }
        }
        let since = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let path = root.join(format!("{}-{}", since.as_nanos(), std::process::id()));
        make_private_dir(&path)?;
        let own = Folder::take(path)?;
        Ok(Self {
            own,
            earlier,
            held: HashMap::new(),
            turns: Turns::default(),
            turn: 0,
        })
    }

    /// Bring the copies in line with the `open` documents: the ones to write are returned, and
    /// the copy of a document that was saved or closed is removed.
    pub fn update(&mut self, open: Vec<Open>) -> Vec<Job> {
        let Some(folder) = self.own.as_ref().map(|own| own.path.clone()) else {
            return Vec::new();
        };
        let kept: Vec<u64> = open.iter().filter(|o| o.unsaved).map(|o| o.uid).collect();
        let gone: Vec<u64> = self
            .held
            .keys()
            .copied()
            .filter(|uid| !kept.contains(uid))
            .collect();
        for uid in gone {
            self.held.remove(&uid);
            self.take_turn(uid);
            let turns = Arc::clone(&self.turns);
            // Held while removing, so a write that already checked its turn finishes first.
            let _turns = turns.lock().unwrap_or_else(PoisonError::into_inner);
            remove(&copy_path(&folder, uid));
        }
        let mut jobs = Vec::new();
        for open in open.into_iter().filter(|open| open.unsaved) {
            let now = Held::of(&open);
            let held = self.held.get(&open.uid).and_then(Option::as_ref);
            if held.is_some_and(|held| held.same(&now)) {
                continue;
            }
            self.held.insert(open.uid, Some(now));
            jobs.push(Job {
                copy: copy_path(&folder, open.uid),
                turn: self.take_turn(open.uid),
                turns: Arc::clone(&self.turns),
                open,
            });
        }
        jobs
    }

    /// The write of a copy failed: it is tried again at the next update.
    pub fn retry(&mut self) {
        self.held.values_mut().for_each(|held| *held = None);
    }

    /// The open documents are about to be replaced. Their copies stay, to be offered back.
    pub fn leave(&mut self) {
        self.held.clear();
    }

    /// The copies no open document stands behind, oldest run first.
    pub fn left(&self) -> Vec<Left> {
        let held: Vec<PathBuf> = match &self.own {
            Some(own) => self
                .held
                .keys()
                .map(|uid| copy_path(&own.path, *uid))
                .collect(),
            None => Vec::new(),
        };
        self.earlier
            .iter()
            .chain(&self.own)
            .flat_map(Folder::copies)
            .filter(|copy| !held.contains(copy))
            .map(|copy| {
                let about = std::fs::read(about_path(&copy))
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .unwrap_or(serde_json::Value::Null);
                let text = |key: &str| about.get(key).and_then(serde_json::Value::as_str);
                Left {
                    name: text("name").unwrap_or("Untitled").to_owned(),
                    project: text("project").map(PathBuf::from),
                    copy,
                }
            })
            .collect()
    }

    /// Remove a copy that was restored or is not wanted.
    pub fn discard(&mut self, left: &Left) {
        remove(&left.copy);
    }

    fn take_turn(&mut self, uid: u64) -> u64 {
        self.turn += 1;
        self.turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(uid, self.turn);
        self.turn
    }
}

impl Drop for Recovery {
    fn drop(&mut self) {
        for folder in self.own.take().into_iter().chain(self.earlier.drain(..)) {
            folder.release();
        }
    }
}

fn copy_path(folder: &Path, uid: u64) -> PathBuf {
    folder.join(format!("{uid}.figcraft"))
}

/// The file that says what a copy is of.
fn about_path(copy: &Path) -> PathBuf {
    copy.with_extension("json")
}

fn remove(copy: &Path) {
    let _ = std::fs::remove_file(copy);
    let _ = std::fs::remove_file(about_path(copy));
}

/// A folder only its user can read: it holds their unsaved designs.
fn make_private_dir(path: &Path) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn root(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("spool-recovery-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    /// A session with one edited document.
    fn edited() -> Session {
        let mut session = Session::default();
        session.execute("file.new", &json!({})).expect("a file");
        session
            .execute(
                "node.create",
                &json!({"type": "rectangle", "width": 10, "height": 10}),
            )
            .expect("a layer");
        session
    }

    fn write(recovery: &mut Recovery, session: &Session) -> usize {
        let jobs = recovery.update(open_documents(session, None));
        let count = jobs.len();
        for job in jobs {
            job.run().expect("a copy");
        }
        count
    }

    #[test]
    fn a_finished_run_leaves_its_unsaved_work_and_a_running_one_is_left_alone() {
        let root = root("left");
        let mut first = Recovery::start(&root).expect("recovery");
        assert_eq!(write(&mut first, &edited()), 1);
        let second = Recovery::start(&root).expect("recovery");
        assert_eq!(second.left(), [], "the first run still has it open");
        drop(second);
        // The lock goes with the process, so ending the run is all a crash is here.
        drop(first);
        let third = Recovery::start(&root).expect("recovery");
        let left = third.left();
        assert_eq!(left.len(), 1);
        let mut session = Session::default();
        session
            .execute("file.recover", &json!({"path": left[0].path()}))
            .expect("the copy opens");
        assert!(session.ds().expect("a document").is_dirty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_unchanged_document_is_not_written_again_and_a_saved_one_loses_its_copy() {
        let root = root("saved");
        let mut recovery = Recovery::start(&root).expect("recovery");
        let mut session = edited();
        assert_eq!(write(&mut recovery, &session), 1);
        assert_eq!(write(&mut recovery, &session), 0, "nothing changed");
        session
            .execute("file.markSaved", &json!({}))
            .expect("saved");
        assert_eq!(write(&mut recovery, &session), 0);
        drop(recovery);
        let next = Recovery::start(&root).expect("recovery");
        assert_eq!(next.left(), []);
        drop(next);
        let folders = std::fs::read_dir(&root).expect("the folder").flatten();
        let folders = folders.filter(|entry| entry.path().is_dir()).count();
        assert_eq!(folders, 0, "no empty folder stays behind");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_slow_write_never_replaces_a_later_one_or_brings_back_a_removed_copy() {
        let root = root("slow");
        let mut recovery = Recovery::start(&root).expect("recovery");
        let mut session = edited();
        let slow = recovery.update(open_documents(&session, None));
        session
            .execute("file.rename", &json!({"name": "Later"}))
            .expect("renamed");
        write(&mut recovery, &session);
        for job in slow {
            job.run().expect("skipped");
        }
        recovery.leave();
        let left = recovery.left();
        assert_eq!(left[0].name, "Later");
        // The same with a removal: `leave` forgot the document, so it is written afresh first.
        let slow = recovery.update(open_documents(&session, None));
        session
            .execute("file.markSaved", &json!({}))
            .expect("saved");
        write(&mut recovery, &session);
        for job in slow {
            job.run().expect("skipped");
        }
        assert_eq!(recovery.left(), []);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_failed_write_is_tried_again_and_the_document_is_still_known_to_be_open() {
        let root = root("retry");
        let mut recovery = Recovery::start(&root).expect("recovery");
        let session = edited();
        assert_eq!(write(&mut recovery, &session), 1);
        recovery.retry();
        assert_eq!(recovery.left(), [], "an open document is not offered back");
        assert_eq!(write(&mut recovery, &session), 1, "written again");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Saving a project writes its source, which has nowhere to put a branch.
    #[test]
    fn a_projects_branch_is_kept_after_the_project_is_saved() {
        let root = root("branch");
        let mut recovery = Recovery::start(&root).expect("recovery");
        let mut session = edited();
        let uid = session.ds().expect("a document").uid;
        session
            .execute("branch.create", &json!({"name": "Bolder"}))
            .expect("a branch");
        session
            .execute(
                "node.create",
                &json!({"type": "ellipse", "width": 5, "height": 5}),
            )
            .expect("a layer on the branch");
        if let Some(main) = session.docs.iter_mut().find(|ds| ds.uid == uid) {
            main.mark_saved();
        }
        let project = Path::new("/project.spool");
        let open = open_documents(&session, Some((uid, project)));
        let unsaved = open.iter().filter(|open| open.unsaved).count();
        assert_eq!(unsaved, 1, "the branch tab is not a document of its own");
        for job in recovery.update(open) {
            job.run().expect("a copy");
        }
        recovery.leave();
        let left = recovery.left();
        assert_eq!(left[0].project.as_deref(), Some(project));
        let mut next = Session::default();
        next.execute("file.recover", &json!({"path": left[0].path()}))
            .expect("the copy opens");
        let branch = &next.ds().expect("a document").branches[0];
        assert_eq!(branch.name, "Bolder");
        let nodes = |doc: &Document| doc.nodes().count();
        assert_eq!(
            nodes(&branch.head),
            nodes(&branch.base) + 1,
            "with its edit"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
