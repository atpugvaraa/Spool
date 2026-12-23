//! The shell's side of recovery copies: when they are written, and offering them back.

use gpui::{div, prelude::*, px, rgb, Context};

use super::{AppShell, PathBuf};
use crate::engine::ui::{self, Tone};
use crate::recovery::{self, Left, Recovery};
use crate::theme;

/// Where recovery copies are kept: beside the preferences.
pub(super) fn folder() -> Option<PathBuf> {
    super::preferences_path()?
        .parent()
        .map(|folder| folder.join("Recovery"))
}

impl AppShell {
    /// Keep recovery copies in `root` from now on, and offer back what earlier runs left there.
    pub(crate) fn start_recovery(&mut self, root: &std::path::Path, cx: &mut Context<Self>) {
        match Recovery::start(root) {
            Ok(recovery) => self.recovery = Some(recovery),
            Err(error) => {
                eprintln!("spool_recovery failed to start: {error}");
                return;
            }
        }
        self.offered = self.left_behind();
        // An idle window draws no frames, so the copies have a clock of their own.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(recovery::EVERY).await;
            let Ok(jobs) = this.update(cx, |shell, _| shell.recovery_jobs()) else {
                break;
            };
            if jobs.is_empty() {
                continue;
            }
            let written = cx
                .background_executor()
                .spawn(async move { jobs.into_iter().try_for_each(recovery::Job::run) })
                .await;
            if let Err(error) = written {
                let told = this.update(cx, |shell, cx| shell.recovery_failed(&error, cx));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        // A quit, or the window closing, with changes newer than the last copy.
        self.observations.push(cx.on_app_quit(|shell, _| {
            shell.ask.stop();
            shell.write_recovery_now();
            async {}
        }));
        self.observations.push(cx.on_release(|shell, _| {
            shell.write_recovery_now();
        }));
    }

    fn recovery_jobs(&mut self) -> Vec<recovery::Job> {
        let Some(recovery) = self.recovery.as_mut() else {
            return Vec::new();
        };
        let project = self.project_document.zip(self.project_root.as_deref());
        // Busy with a command: the next turn comes soon.
        let Ok(session) = self.session.try_borrow() else {
            return Vec::new();
        };
        recovery.update(recovery::open_documents(&session, project))
    }

    /// Write every copy that is due, here and now. False when one could not be.
    fn write_recovery_now(&mut self) -> bool {
        let written = self
            .recovery_jobs()
            .into_iter()
            .try_for_each(recovery::Job::run);
        if let Err(error) = &written {
            eprintln!("spool_recovery failed to write: {error}");
            if let Some(recovery) = self.recovery.as_mut() {
                recovery.retry();
            }
        }
        written.is_ok()
    }

    fn recovery_failed(&mut self, error: &std::io::Error, cx: &mut Context<Self>) {
        eprintln!("spool_recovery failed to write: {error}");
        if let Some(recovery) = self.recovery.as_mut() {
            recovery.retry();
        }
        let message = format!("Unsaved work is not being backed up: {error}");
        self.save_status = Some((message.into(), true));
        cx.notify();
    }

    fn left_behind(&self) -> Vec<Left> {
        self.recovery
            .as_ref()
            .map(Recovery::left)
            .unwrap_or_default()
    }

    /// The open documents are about to be replaced: what is unsaved in them stays as copies.
    pub(super) fn leave_documents(&mut self) {
        self.write_recovery_now();
        if let Some(recovery) = self.recovery.as_mut() {
            recovery.leave();
        }
    }

    /// Offer the copies that belong with the project just opened: its own, and files of none.
    pub(super) fn offer_recovery(&mut self) {
        let root = self.project_root.clone();
        let mut left = self.left_behind();
        left.retain(|left| left.project.is_none() || left.project == root);
        self.offered = left;
    }

    /// Open the copy `left` with its changes unsaved, in its project when it is of one.
    fn restore(&mut self, left: &Left, cx: &mut Context<Self>) {
        if let Some(project) = &left.project {
            if self.project_root.as_ref() != Some(project) {
                self.open_path(&project.to_string_lossy(), cx);
            }
        }
        // The copy takes the place of the project as it was opened from disk.
        let replaces = self
            .project_document
            .filter(|_| left.project.is_some() && left.project == self.project_root);
        if replaces.is_some() {
            self.leave_documents();
        }
        let recovered = self
            .session
            .borrow_mut()
            .execute("file.recover", &serde_json::json!({ "path": left.path() }));
        if let Err(error) = recovered {
            self.save_status = Some((format!("Could not restore it: {error}").into(), true));
            cx.notify();
            return;
        }
        {
            let mut session = self.session.borrow_mut();
            let uid = session.ds().map(|ds| ds.uid).ok();
            if let Some(old) = replaces {
                session.docs.retain(|ds| {
                    ds.uid != old && ds.branch_of.as_ref().is_none_or(|(main, _)| *main != old)
                });
                self.project_document = uid;
            }
            session.active = session
                .docs
                .iter()
                .position(|ds| Some(ds.uid) == uid)
                .unwrap_or_default();
        }
        self.home_open = false;
        // It is open and unsaved again, so it is copied again before the old copy goes.
        if self.write_recovery_now() {
            self.forget(left);
        }
        self.engine_canvas.update(cx, |canvas, cx| {
            canvas.fit_on_next_paint();
            cx.notify();
        });
        self.engine_layers.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// Restore the first copy offered, as its button does.
    #[cfg(test)]
    pub(crate) fn test_restore_first(&mut self, cx: &mut Context<Self>) {
        if let Some(left) = self.offered.first().cloned() {
            self.restore(&left, cx);
        }
    }

    fn forget(&mut self, left: &Left) {
        if let Some(recovery) = self.recovery.as_mut() {
            recovery.discard(left);
        }
        self.offered = self.left_behind();
    }

    /// The offer: each copy with Restore and Discard, and Later, which keeps them all.
    pub(super) fn recovery_prompt(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        if self.offered.is_empty() {
            return div().into_any_element();
        }
        let t = theme::tokens_now();
        let rows = self.offered.iter().enumerate().map(|(index, left)| {
            // A project's document is named by the engine; people know it by its folder.
            let (name, place) = match &left.project {
                Some(project) => (
                    project
                        .file_stem()
                        .map_or_else(|| left.name.clone(), |s| s.to_string_lossy().into_owned()),
                    project.display().to_string(),
                ),
                None => (left.name.clone(), "Not saved anywhere yet".to_owned()),
            };
            let (restored, discarded) = (left.clone(), left.clone());
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().text_sm().child(name))
                        .child(
                            div()
                                .truncate()
                                .text_xs()
                                .text_color(rgb(t.text_tertiary))
                                .child(place),
                        ),
                )
                .child(
                    ui::button(format!("recovery-discard-{index}"), "Discard", Tone::Quiet)
                        .on_click(cx.listener(move |shell, _, _, cx| {
                            shell.forget(&discarded);
                            cx.notify();
                        })),
                )
                .child(
                    ui::button(
                        format!("recovery-restore-{index}"),
                        "Restore",
                        Tone::Primary,
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| shell.restore(&restored, cx))),
                )
        });
        let card = div()
            .id("recovery-prompt")
            .debug_selector(|| "recovery-prompt".to_owned())
            .w(px(460.0))
            .max_h(px(480.0))
            .overflow_y_scroll()
            .p(px(16.0))
            .rounded_lg()
            .bg(rgb(t.panel))
            .border_1()
            .border_color(rgb(t.border))
            .text_color(rgb(t.text))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child("Spool kept your unsaved work"),
            )
            .children(rows)
            .child(div().flex().justify_end().child(
                ui::button("recovery-later", "Later", Tone::Quiet).on_click(cx.listener(
                    |shell, _, _, cx| {
                        shell.offered.clear();
                        cx.notify();
                    },
                )),
            ));
        div()
            .id("recovery-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::hsla(0.0, 0.0, 0.0, 0.4))
            .child(card)
            .into_any_element()
    }
}
