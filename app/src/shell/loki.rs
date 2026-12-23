//! The shell's side of Loki (docs/11-loki.md): the open project's save points and branches.
//!
//! The panels, the compare window and the review work on the engine's own versions and branches,
//! which a `.spool` project has nowhere to keep. This module fills them from the project's Loki
//! and stores what is done to them there. Nobody has to save: work that has been still for
//! [`STILL`] is saved with a save point, and what an agent does in its work folder appears by
//! itself.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use figcraft_doc::{Document, NodeId};
use figcraft_engine::branches::{self, BranchState};
use figcraft_engine::Session;
use figcraft_format::{Branch, Version};
use gpui::Context;
use spool_loki::{About, Loki, PointId, Work};
use spool_source::manifest::AUTHORED_IDS;

use super::AppShell;
use crate::engine::source_edits::save_engine_document;
use crate::project_save::SaveOutcome;

/// How long work is left alone before it is saved, in seconds.
const STILL: f64 = 15.0;
/// How often the project is looked at.
const EVERY: Duration = Duration::from_secs(2);
/// The save points a branch's history shows. The rest are kept, and `spool-cli loki log` lists them.
// ponytail: each one is compiled when the project opens; compile on demand to show them all.
const SHOWN: usize = 30;

/// What a branch of the engine's is in Loki.
struct Kept {
    /// Its name there.
    name: String,
    /// Its newest save point when this app last looked.
    tip: PointId,
    /// The engine's document that save point holds.
    head: Arc<Document>,
    pruned: bool,
}

/// The open project's branches, as they are in Loki and in the engine.
pub(super) struct Grove {
    loki: Loki,
    /// The branch the project's own tab is of, and its newest save point.
    current: Option<(String, PointId)>,
    /// By the engine's id for the branch.
    kept: BTreeMap<String, Kept>,
    /// Save points already read.
    designs: BTreeMap<PointId, Arc<Document>>,
    touched: Option<SystemTime>,
    /// The revisions last seen, since when, and the ones that were last saved by themselves.
    stamp: Vec<u64>,
    since: f64,
    tried: Vec<u64>,
}

/// Anything that stopped a save, as the message to show.
#[derive(Debug)]
pub(super) struct Failed(String);

impl From<spool_loki::Error> for Failed {
    fn from(error: spool_loki::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<crate::project_save::SaveError> for Failed {
    fn from(error: crate::project_save::SaveError) -> Self {
        Self(error.to_string())
    }
}

impl Grove {
    fn design(&mut self, id: &PointId) -> Result<Arc<Document>, Failed> {
        if let Some(design) = self.designs.get(id) {
            return Ok(Arc::clone(design));
        }
        let design = Arc::new(self.loki.design(id)?);
        self.designs.insert(id.clone(), Arc::clone(&design));
        Ok(design)
    }

    /// The branch's newest save points as the engine's versions, oldest first.
    fn versions(&mut self, name: &str) -> Result<Vec<Version>, Failed> {
        let mut versions = Vec::new();
        for (id, point) in self.loki.log(Some(name))?.into_iter().take(SHOWN) {
            // One that does not open as a design, such as an agent's half-finished edit, stays
            // in Loki and is not shown.
            let Ok(design) = self.design(&id) else {
                continue;
            };
            let by = point.by.map(|by| format!("By {by}"));
            let about: Vec<String> = by.into_iter().chain(point.why).collect();
            let (name, about) = (&point.name, about.join(". "));
            let mut version = Version::new(id.as_str(), name, &about, point.time, design);
            version.auto = point.auto;
            versions.push(version);
        }
        versions.reverse();
        Ok(versions)
    }

    /// Bring the engine's versions and branches of the document in tab `uid` in line with Loki.
    /// What is unsaved in the engine stays.
    fn read(&mut self, session: &mut Session, uid: u64) -> Result<(), Failed> {
        let Some(status) = self.loki.status()? else {
            return Ok(());
        };
        let first = self.current.is_none();
        let own = status.branches.get(&status.current);
        let Some(own) = own.cloned() else {
            return Ok(());
        };
        self.current = Some((status.current.clone(), own.tip.clone()));
        let versions = self.versions(&status.current)?;
        let live = branches::current(session, uid);
        let mut all = Vec::new();
        let mut moved = Vec::new();
        for (name, branch) in &status.branches {
            if *name == status.current {
                continue;
            }
            let known = self.kept.iter().find(|(_, kept)| kept.name == *name);
            let id = known.map_or_else(|| format!("b{}", branch.number), |(id, _)| id.clone());
            let open = live.iter().find(|open| open.id == id);
            let kept = self.kept.get(&id);
            // Unsaved work in the app is not replaced: saving it goes on from the new save point.
            let edited = open
                .zip(kept)
                .is_some_and(|(open, kept)| !Arc::ptr_eq(&open.head, &kept.head));
            let same = kept.is_some_and(|kept| kept.tip == branch.tip);
            let head = match open.filter(|_| same || edited) {
                Some(open) => Arc::clone(&open.head),
                None => {
                    let Ok(design) = self.design(&branch.tip) else {
                        continue;
                    };
                    let mut head = Arc::unwrap_or_clone(design);
                    head.name.clone_from(name);
                    self.number_from(&mut head, branch.number);
                    let head = Arc::new(head);
                    moved.push((id.clone(), Arc::clone(&head)));
                    head
                }
            };
            let base = match open {
                Some(open) if same => Arc::clone(&open.base),
                _ => match self.loki.base(&branch.tip, &own.tip)? {
                    Some(base) => self.design(&base)?,
                    None => Arc::clone(&head),
                },
            };
            let grafted = || self.loki.base(&branch.tip, &own.tip).ok().flatten();
            let state = match branch.pruned {
                false => BranchState::Active,
                true if grafted().as_ref() == Some(&branch.tip) => BranchState::Merged,
                true => BranchState::Archived,
            };
            let time = self.loki.log(Some(name))?;
            let time = time.first().map_or(0, |(_, point)| point.time);
            if !edited {
                let kept = Kept {
                    name: name.clone(),
                    tip: branch.tip.clone(),
                    head: Arc::clone(&head),
                    pruned: branch.pruned,
                };
                self.kept.insert(id.clone(), kept);
            }
            all.push((
                branch.number,
                Branch {
                    versions: self.versions(name)?,
                    id,
                    name: name.clone(),
                    time,
                    client: branch.number,
                    state,
                    base,
                    head,
                },
            ));
        }
        all.sort_by_key(|(number, _)| *number);
        let Some(main) = session.docs.iter_mut().find(|ds| ds.uid == uid) else {
            return Ok(());
        };
        // Not through `versions_mut`: reading what is stored is not an unsaved change.
        main.versions = versions;
        main.branches = all.into_iter().map(|(_, branch)| branch).collect();
        if first && !main.is_dirty() {
            let mut doc = Arc::unwrap_or_clone(Arc::clone(&main.doc));
            self.number_from(&mut doc, own.number);
            // As the designs it will be compared with are.
            figcraft_engine::settle(&mut doc);
            main.doc = Arc::new(doc);
            main.mark_saved();
        }
        // A branch someone has open and an agent moved on.
        for (id, head) in moved {
            let tab = session.docs.iter_mut().find(|ds| {
                let of = ds.branch_of.as_ref();
                of.is_some_and(|(main, branch)| *main == uid && *branch == id)
            });
            if let Some(tab) = tab {
                tab.doc = head;
                tab.revision += 1;
                tab.mark_saved();
            }
        }
        Ok(())
    }

    /// New layers of a branch take ids no layer of it had in any save point read, and none another
    /// branch gives out.
    fn number_from(&self, doc: &mut Document, number: u32) {
        doc.set_client_id(number);
        let space = u64::from(number) << 32;
        let own = |id: &u64| (space..space + AUTHORED_IDS).contains(id);
        let seen = self.designs.values().flat_map(|design| design.ids());
        let highest = seen.map(|id| id.0).filter(own).max();
        doc.count_ids_from(NodeId(highest.unwrap_or(space) + 1));
    }
}

/// What saving did: the project's own files, and how many branches.
pub(super) struct Saved {
    outcome: SaveOutcome,
    branches: usize,
}

impl AppShell {
    /// Read the open project's save points and branches.
    pub(super) fn open_grove(&mut self) {
        self.grove = None;
        // A chat is about the project it was started in.
        self.ask.start_over();
        let Some(root) = self.project_root.as_ref() else {
            return;
        };
        // A fixture opened by a developer is a project without the name of one.
        let Ok(loki) = Loki::open(root) else {
            return;
        };
        self.grove = Some(Grove {
            touched: loki.touched(),
            loki,
            current: None,
            kept: BTreeMap::new(),
            designs: BTreeMap::new(),
            stamp: Vec::new(),
            since: 0.0,
            tried: Vec::new(),
        });
        self.read_grove();
    }

    fn read_grove(&mut self) {
        let (Some(grove), Some(uid)) = (self.grove.as_mut(), self.project_document) else {
            return;
        };
        if let Err(Failed(error)) = grove.read(&mut self.session.borrow_mut(), uid) {
            eprintln!("spool_loki could not read the branches: {error}");
            self.save_status = Some((format!("Could not read the branches: {error}").into(), true));
        }
    }

    /// Look at the project every little while, for as long as the window is open.
    pub(super) fn start_grove_clock(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(EVERY).await;
            if this.update(cx, |shell, cx| shell.tend(cx)).is_err() {
                break;
            }
        })
        .detach();
    }

    /// Take in what others did to the project, and save what has been still for a while.
    fn tend(&mut self, cx: &mut Context<Self>) {
        // Busy with a command, or half way through a click: the next turn comes soon.
        if self
            .session
            .try_borrow()
            .map_or(true, |s| s.click_pending())
        {
            return;
        }
        let Some(grove) = self.grove.as_mut() else {
            return;
        };
        let touched = grove.loki.touched();
        if touched != grove.touched {
            if let Err(error) = grove.loki.collect(EVERY) {
                eprintln!("spool_loki could not collect: {error}");
            }
            // A folder still being written to is looked at again.
            let recent = |at: SystemTime| at.elapsed().is_ok_and(|ago| ago < EVERY * 2);
            if !touched.is_some_and(recent) {
                grove.touched = grove.loki.touched();
            }
            if self.follow_folder(cx) {
                return;
            }
            self.read_grove();
            cx.notify();
        }
        let (Some(grove), Some(uid)) = (self.grove.as_mut(), self.project_document) else {
            return;
        };
        let session = self.session.borrow();
        let Some(main) = session.docs.iter().find(|ds| ds.uid == uid) else {
            return;
        };
        let stamp = branches::stamp(&session, main);
        let unsaved = branches::needs_copy(&session, main);
        drop(session);
        let now = super::now_seconds();
        if stamp != grove.stamp {
            grove.stamp = stamp;
            grove.since = now;
        } else if unsaved && now - grove.since >= STILL && grove.tried != stamp {
            grove.tried = stamp;
            if let Err(Failed(error)) = self.keep(&About::automatic()) {
                self.save_status = Some((format!("Not saved: {error}").into(), true));
            }
            cx.notify();
        }
    }

    /// The project's folder was changed by something else, such as `spool-cli loki switch`: open
    /// what it holds now. What was unsaved is saved on the branch it was made on first.
    fn follow_folder(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(grove) = self.grove.as_ref() else {
            return false;
        };
        let (Some((was, tip)), Ok(Some(now))) = (grove.current.clone(), grove.loki.status()) else {
            return false;
        };
        let there = now.branches.get(&now.current).map(|branch| &branch.tip);
        if now.current == was && there == Some(&tip) {
            return false;
        }
        let unsaved = {
            let session = self.session.borrow();
            let mut tabs = session.docs.iter();
            let main = tabs.find(|ds| Some(ds.uid) == self.project_document);
            main.filter(|ds| ds.is_dirty())
                .map(|ds| Arc::clone(ds.document_itself()))
        };
        if let Some(unsaved) = unsaved {
            if now.current == was {
                // The same branch, moved on: the next save goes on from there.
                return false;
            }
            let write = |folder: &Path| -> Result<(), Failed> {
                save_engine_document(folder, &unsaved)?;
                Ok(())
            };
            if let Err(Failed(error)) = grove.loki.commit(&was, &About::automatic(), write) {
                // Nothing is replaced while there is work that could not be put away.
                let message = format!("Your changes to {was} could not be saved: {error}");
                self.save_status = Some((message.into(), true));
                return false;
            }
        }
        let root = self.project_root.clone();
        if let Some(root) = root {
            self.open_path(&root.to_string_lossy(), cx);
        }
        true
    }

    /// Save the project and make save points of everything that changed in it and its branches.
    pub(super) fn keep(&mut self, about: &About) -> Result<Saved, Failed> {
        let (Some(root), Some(uid)) = (self.project_root.clone(), self.project_document) else {
            return Err(Failed("no project is open".to_owned()));
        };
        let (doc, dirty, live, asked) = {
            let session = self.session.borrow();
            let main = session.docs.iter().find(|ds| ds.uid == uid);
            let main = main.ok_or_else(|| Failed("its tab is closed".to_owned()))?;
            // A version the user saved in the panel, which Loki does not have yet.
            let loki_id = |id: &str| id.len() == 64;
            let new = main.versions.iter().rev();
            let new = new.clone().find(|v| !v.auto && !loki_id(&v.id));
            (
                Arc::clone(main.document_itself()),
                main.is_dirty(),
                branches::current(&session, uid),
                new.map(|v| (v.name.clone(), v.description.clone())),
            )
        };
        let mut about = about.clone();
        if let Some((name, why)) = asked {
            about = About {
                name,
                why: Some(why).filter(|why| !why.is_empty()),
                even_if_same: true,
                ..About::default()
            };
        }
        let mut whole = true;
        let mut stored = 0;
        let mut grafts = Vec::new();
        let mut grafted = false;
        let mut write = |folder: &Path, doc: &Document| -> Result<SaveOutcome, Failed> {
            let outcome = save_engine_document(folder, doc)?;
            // Anything the source could not hold is still unsaved work.
            whole &= outcome.unsupported.is_empty() && outcome.notes.is_empty();
            Ok(outcome)
        };
        if let Some(grove) = self.grove.as_mut() {
            // The project as it was before Spool first wrote to it.
            if grove.loki.status()?.is_none() {
                grove.loki.save(&About::automatic())?;
            }
            for branch in &live {
                if !grove.kept.contains_key(&branch.id) {
                    let (name, tip) = grove.loki.branch_as(&branch.name, branch.client)?;
                    let kept = Kept {
                        name,
                        tip,
                        head: Arc::clone(&branch.base),
                        pruned: false,
                    };
                    grove.kept.insert(branch.id.clone(), kept);
                }
                let Some(kept) = grove.kept.get_mut(&branch.id) else {
                    continue;
                };
                if !Arc::ptr_eq(&kept.head, &branch.head) {
                    let about = About {
                        name: String::new(),
                        even_if_same: false,
                        ..about.clone()
                    };
                    let head = &branch.head;
                    let made = grove
                        .loki
                        .commit(&kept.name, &about, |folder| write(folder, head).map(|_| ()))?;
                    kept.head = Arc::clone(head);
                    if let Some(tip) = made {
                        kept.tip = tip;
                        stored += 1;
                    }
                }
                if branch.state == BranchState::Merged && !kept.pruned {
                    grafts.push((kept.name.clone(), kept.tip.clone()));
                }
            }
        }
        // Merged into a design nobody touched since: the branch's own files are the result.
        // Writing the document into the old ones would put them another way.
        if let ([(name, tip)], Some(grove)) = (grafts.as_slice(), self.grove.as_mut()) {
            if dirty && super::to_project::same(&*grove.design(tip)?, &doc) {
                grafted = grove.loki.graft(name, &about)?.is_some();
            }
        }
        // Without unsaved changes there is nothing to write, and nothing is read either.
        let outcome = if (dirty && !grafted) || self.grove.is_none() {
            write(&root, &doc)?
        } else {
            SaveOutcome {
                written: Vec::new(),
                unsupported: Vec::new(),
                notes: Vec::new(),
            }
        };
        if let Some(grove) = self.grove.as_mut() {
            if !grafted {
                grove.loki.save(&About {
                    grafts: grafts.pop().map(|(_, tip)| tip),
                    ..about
                })?;
            }
            for branch in &live {
                let Some(kept) = grove.kept.get_mut(&branch.id) else {
                    continue;
                };
                let pruned = branch.state != BranchState::Active;
                if pruned != kept.pruned {
                    match pruned {
                        true => grove.loki.prune(&kept.name)?,
                        false => grove.loki.regrow(&kept.name)?,
                    }
                    kept.pruned = pruned;
                }
            }
            grove.touched = grove.loki.touched();
        }
        if whole {
            let mut session = self.session.borrow_mut();
            let ours = session.docs.iter_mut().filter(|ds| {
                let of = ds.branch_of.as_ref();
                ds.uid == uid || of.is_some_and(|(main, _)| *main == uid)
            });
            ours.for_each(figcraft_engine::DocState::mark_saved);
        }
        self.read_grove();
        Ok(Saved {
            outcome,
            branches: stored,
        })
    }

    /// A branch of the project as it is now, for an agent to work on, and its save point.
    pub(super) fn start_work(&mut self, why: &str, by: &str) -> Result<(Work, PointId), String> {
        if self.grove.is_none() {
            return Err(
                "Open or make a project first. An agent works on a copy of its files.".into(),
            );
        }
        self.keep(&About::automatic())
            .map_err(|Failed(error)| format!("The project could not be saved first: {error}"))?;
        let Some(grove) = self.grove.as_ref() else {
            return Err("The project was closed.".into());
        };
        let start = || {
            let work = grove.loki.start(None, why, Some(by))?;
            let status = grove.loki.status()?;
            let tip =
                status.and_then(|status| Some(status.branches.get(&work.branch)?.tip.clone()));
            Ok((work, tip))
        };
        match start() {
            Ok((work, Some(tip))) => Ok((work, tip)),
            Ok((_, None)) => Err("The branch is gone.".into()),
            Err(Failed(error)) => Err(format!("A branch could not be made: {error}")),
        }
    }

    /// Whether `branch` is still being worked on: neither merged nor pruned.
    pub(super) fn is_growing(&self, branch: &str) -> bool {
        let mut kept = self.grove.iter().flat_map(|grove| grove.kept.values());
        // One an agent has not changed yet was not read.
        kept.find(|kept| kept.name == branch)
            .is_none_or(|kept| !kept.pruned)
    }

    /// Take in what an agent did on `branch` since its save point `tip`: the engine's id for the
    /// branch and its new save point, or nothing when it changed nothing.
    pub(super) fn finish_work(
        &mut self,
        branch: &str,
        tip: &PointId,
    ) -> Result<Option<(String, PointId)>, String> {
        let Some(grove) = self.grove.as_ref() else {
            return Ok(None);
        };
        let look = || {
            grove.loki.collect(Duration::ZERO)?;
            let status = grove.loki.status()?;
            let now = status.and_then(|status| Some(status.branches.get(branch)?.tip.clone()));
            Ok(now)
        };
        let now =
            look().map_err(|Failed(error)| format!("The changes could not be read: {error}"))?;
        let Some(now) = now.filter(|now| now != tip) else {
            return Ok(None);
        };
        if let Err(error) = grove.loki.design(&now) {
            return Err(format!(
                "The change cannot be shown: {error}\nAsk for it to be fixed, or start a new chat."
            ));
        }
        self.read_grove();
        let kept = self.grove.iter().flat_map(|grove| &grove.kept);
        let id = kept.into_iter().find(|(_, kept)| kept.name == branch);
        Ok(id.map(|(id, _)| (id.clone(), now)))
    }

    /// Save the project on request, and say what happened.
    pub(super) fn save_and_tell(&mut self) -> (String, bool) {
        let saved = match self.keep(&About::default()) {
            Ok(saved) => saved,
            Err(Failed(error)) => return (format!("Save failed: {error}"), true),
        };
        let mut parts = Vec::new();
        if !saved.outcome.written.is_empty() {
            parts.push(format!("Saved {} file(s)", saved.outcome.written.len()));
        }
        match saved.branches {
            0 => {}
            1 => parts.push("Saved the branch".to_owned()),
            n => parts.push(format!("Saved {n} branches")),
        }
        let left: BTreeSet<&str> = saved
            .outcome
            .unsupported
            .iter()
            .map(|edit| edit.node.as_str())
            .collect();
        if !left.is_empty() {
            let left: Vec<&str> = left.into_iter().collect();
            parts.push(format!("not saved: {}", left.join(", ")));
        }
        // The notes are project-level facts the save wants the user to know. They are not
        // failures, so they are not counted as such.
        parts.extend(saved.outcome.notes);
        if parts.is_empty() {
            parts.push("No changes to save".to_owned());
        }
        (parts.join("; "), false)
    }

    /// Bring a pruned branch back.
    pub(super) fn regrow(&mut self, id: &str, cx: &mut Context<Self>) {
        {
            let mut session = self.session.borrow_mut();
            let Ok((main, branch)) = branches::locate(&session, "branch.open", Some(id)) else {
                return;
            };
            if let Some(branch) = session.docs[main].branches_mut().get_mut(branch) {
                branch.state = BranchState::Active;
            }
        }
        if self.grove.is_some() {
            if let Err(Failed(error)) = self.keep(&About::automatic()) {
                self.save_status = Some((format!("Not saved: {error}").into(), true));
            }
        }
        cx.notify();
    }

    /// One turn of the clock, with the work as still as it has to be, for the window tests.
    #[cfg(test)]
    pub(crate) fn test_tend(&mut self, cx: &mut Context<Self>) {
        self.tend(cx);
        if let Some(grove) = self.grove.as_mut() {
            grove.since = f64::MIN;
        }
        self.tend(cx);
    }
}
