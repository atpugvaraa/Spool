//! Closing a tab: nothing unsaved goes without a question, and the last one leaves Home.

use std::path::Path;

use figcraft_doc::FileKind;
use gpui::{AppContext as _, Context, PromptLevel};
use spool_loki::About;

use super::{to_project, AppShell};

/// Where a new file goes unless someone says otherwise.
pub(super) fn usual_folder() -> std::path::PathBuf {
    if cfg!(test) {
        // A test leaves nothing on the Desktop of the person running it.
        let thread = std::thread::current().id();
        return std::env::temp_dir().join(format!("spool-new-{}-{thread:?}", std::process::id()));
    }
    std::env::home_dir().unwrap_or_default().join("Desktop")
}

/// The folder and file name a file called `name` is offered when it is first saved. A design is a
/// `.spool` project; a board, which one cannot hold yet, is a file of the engine's.
fn suggestion(name: &str, kind: FileKind) -> (std::path::PathBuf, String) {
    let name = name.replace(['/', '\\', ':'], "-");
    let ending = match kind {
        FileKind::Design => "spool",
        FileKind::Board => "figcraft",
    };
    (usual_folder(), format!("{name}.{ending}"))
}

impl AppShell {
    /// Close the tab `params` names by `index`, or the one in front. `force` drops what is unsaved.
    ///
    /// The open project saves itself first, as it does while it is open. Any other file with
    /// unsaved changes is asked about.
    pub(super) fn close_tab(&mut self, params: &serde_json::Value, cx: &mut Context<Self>) {
        let force = params.get("force").and_then(serde_json::Value::as_bool) == Some(true);
        let index = params.get("index").and_then(serde_json::Value::as_u64);
        let index = index.and_then(|index| usize::try_from(index).ok());
        let front = self.session.borrow().active;
        let uid = {
            let session = self.session.borrow();
            let tab = session.docs.get(index.unwrap_or(front));
            tab.map(|tab| tab.uid)
        };
        let Some(uid) = uid else {
            return;
        };
        if !force && Some(uid) == self.project_document {
            if let Err(error) = self.keep(&About::automatic()) {
                eprintln!("spool_close could not save the project: {error:?}");
            }
        }
        let unsaved = {
            let session = self.session.borrow();
            let tab = session.docs.iter().find(|tab| tab.uid == uid);
            // A branch's edits are in the file it is a branch of, which stays open.
            tab.filter(|tab| tab.branch_of.is_none())
                .filter(|tab| figcraft_engine::branches::needs_copy(&session, tab))
                .map(|tab| (tab.doc.name.clone(), tab.doc.kind))
        };
        match unsaved {
            Some((name, kind)) if !force => self.ask_before_closing(uid, &name, kind, cx),
            _ => self.finish_closing(uid, cx),
        }
    }

    fn ask_before_closing(&mut self, uid: u64, name: &str, kind: FileKind, cx: &mut Context<Self>) {
        let Some(window) = self.window_handle else {
            return;
        };
        let question = format!("Save “{name}” before closing?");
        let detail = if Some(uid) == self.project_document {
            "Some of its changes could not be written to the project. Save as keeps them in a \
             file of their own."
        } else {
            "It has changes that are not saved anywhere."
        };
        let (folder, suggested) = suggestion(name, kind);
        // After this click has been handled: the window cannot be asked while it is in use.
        cx.spawn(async move |this, cx| {
            let answer = cx.update_window(window, |_, window, cx| {
                let answers = ["Save as…", "Don't save", "Cancel"];
                window.prompt(PromptLevel::Warning, &question, Some(detail), &answers, cx)
            });
            let Ok(answer) = answer else { return };
            match answer.await {
                Ok(0) => {
                    let path = this.update(cx, |_, cx| {
                        cx.prompt_for_new_path(&folder, Some(suggested.as_str()))
                    });
                    let Ok(path) = path else { return };
                    let Ok(Ok(Some(path))) = path.await else {
                        return;
                    };
                    let _ = this.update(cx, |shell, cx| {
                        shell.save_as(uid, &path, true, cx);
                    });
                }
                Ok(1) => {
                    let _ = this.update(cx, |shell, cx| shell.finish_closing(uid, cx));
                }
                _ => {}
            }
        })
        .detach();
    }

    /// Save the tab in front, a file of its own rather than the project's, where it was saved
    /// before or where the user says.
    pub(super) fn save_own_file(&mut self, cx: &mut Context<Self>) {
        let front = {
            let session = self.session.borrow();
            // A branch is saved with the file it is a branch of.
            let main = session
                .docs
                .get(figcraft_engine::branches::file_tab(&session));
            main.map(|tab| {
                let doc = &tab.doc;
                (tab.uid, doc.name.clone(), doc.kind, tab.path.clone())
            })
        };
        let Some((uid, name, kind, path)) = front else {
            return;
        };
        if let Some(path) = path {
            let saved = self
                .session
                .borrow_mut()
                .execute("file.save", &serde_json::json!({}));
            self.tell_saved(&path, saved.map(|_| ()));
            cx.notify();
            return;
        }
        self.ask_where(uid, suggestion(&name, kind), false, cx);
    }

    /// Ask where to save tab `uid`, save it there, and close it after when it was being closed.
    fn ask_where(
        &mut self,
        uid: u64,
        (folder, name): (std::path::PathBuf, String),
        closing: bool,
        cx: &mut Context<Self>,
    ) {
        let path = cx.prompt_for_new_path(&folder, Some(name.as_str()));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(path))) = path.await {
                let _ = this.update(cx, |shell, cx| shell.save_as(uid, &path, closing, cx));
            }
        })
        .detach();
    }

    /// Save tab `uid` at `path`, as the project or the file its name says.
    fn save_as(&mut self, uid: u64, path: &Path, closing: bool, cx: &mut Context<Self>) {
        let saved = if !to_project::is_project(path) {
            self.save_tab_as(uid, path)
        } else {
            let made = if closing {
                let session = self.session.borrow();
                let tab = session.docs.iter().find(|tab| tab.uid == uid);
                let design = tab.map(|tab| std::sync::Arc::clone(tab.document_itself()));
                drop(session);
                design.map_or(Ok(()), |design| to_project::write(&design, path))
            } else {
                self.make_project(uid, path, cx)
            };
            match made {
                Ok(()) => {
                    self.tell_saved(&path.display().to_string(), Ok(()));
                    true
                }
                Err(why) => {
                    self.offer_file_instead(uid, &why, closing, cx);
                    false
                }
            }
        };
        if saved && closing {
            self.finish_closing(uid, cx);
        }
        cx.notify();
    }

    /// The design cannot be a project: say why, and offer the engine's file, which holds it all.
    fn offer_file_instead(&mut self, uid: u64, why: &str, closing: bool, cx: &mut Context<Self>) {
        let Some(window) = self.window_handle else {
            return;
        };
        let name = {
            let session = self.session.borrow();
            let tab = session.docs.iter().find(|tab| tab.uid == uid);
            tab.map(|tab| tab.doc.name.clone()).unwrap_or_default()
        };
        let question = format!("“{name}” was not saved");
        let detail = format!("The reason: {why}. A .figcraft file keeps everything.");
        let place = suggestion(&name, FileKind::Board);
        cx.spawn(async move |this, cx| {
            let answer = cx.update_window(window, |_, window, cx| {
                let answers = ["Save as .figcraft…", "Cancel"];
                window.prompt(PromptLevel::Warning, &question, Some(&detail), &answers, cx)
            });
            let Ok(answer) = answer else { return };
            if answer.await == Ok(0) {
                let _ = this.update(cx, |shell, cx| shell.ask_where(uid, place, closing, cx));
            }
        })
        .detach();
    }

    fn tell_saved(&mut self, path: &str, saved: Result<(), figcraft_engine::EngineError>) {
        self.save_status = Some(match saved {
            Ok(()) => (format!("Saved to {path}").into(), false),
            Err(error) => (format!("Not saved: {error}").into(), true),
        });
    }

    fn save_tab_as(&mut self, uid: u64, path: &std::path::Path) -> bool {
        let mut session = self.session.borrow_mut();
        let Some(index) = session.docs.iter().position(|tab| tab.uid == uid) else {
            return false;
        };
        session.active = index;
        let saved = session.execute("file.saveAs", &serde_json::json!({ "path": path }));
        drop(session);
        let done = saved.is_ok();
        self.tell_saved(&path.display().to_string(), saved.map(|_| ()));
        done
    }

    /// Take the tab away. What was to be kept of it has been.
    fn finish_closing(&mut self, uid: u64, cx: &mut Context<Self>) {
        let index = {
            let session = self.session.borrow();
            session.docs.iter().position(|tab| tab.uid == uid)
        };
        let Some(index) = index else {
            return;
        };
        let close = serde_json::json!({ "index": index, "force": true });
        self.run_engine_command("file.close", close, cx);
        if Some(uid) == self.project_document {
            self.project_document = None;
            self.project_root = None;
            self.grove = None;
            // The next launch does not reopen what was closed.
            self.preferences.project = None;
            if let Some(file) = super::preferences_path() {
                let _ = super::write_preferences(&file, &self.preferences);
            }
        }
        if self.session.borrow().docs.is_empty() {
            self.home_open = true;
        }
        cx.notify();
    }
}
