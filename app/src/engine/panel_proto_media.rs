//! The Prototype tab's video parts: a video layer's playback options (autoplay,
//! loop, mute) and the settings of video actions.
//!
//! Ported from figcraft's `ui-egui/src/panels/proto_media.rs`. The model is the
//! same; the widgets are GPUI elements and every edit is an engine command:
//! playback runs `proto.videoPlayback`, and the action's video and seconds go
//! through [`ProtoCommand::set_action`] like every other prototype edit.
//!
//! # The model
//!
//! [`video_layers`] lists what a video action on a layer can play, and
//! [`video_action`] builds a video action of a kind from the current one.
//! [`playback_options`] is the three booleans the playback rows show.
//!
//! # The panel
//!
//! [`ProtoMediaPanel`] borrows the one session. Its
//! [`playback_section`](ProtoMediaPanel::playback_section) is the Fill-like
//! playback section of the selected video layers, and
//! [`video_fields`](ProtoMediaPanel::video_fields) is one video action's
//! settings: the layer it plays, and the seconds a skip takes.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::color::{PaintKind, VideoPlayback};
use figcraft_doc::proto::{Action, VideoOp, MAX_VIDEO_SECS};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::cmd::proto_video::{has_video, video_fills};
use figcraft_engine::Session;
use gpui::{div, prelude::*, px, rgb, AnyElement, Hsla, SharedString};
use serde_json::{json, Value};

use super::panel_proto_editor::{ProtoCommand, Slot};

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The layers with a video fill a video action on `node` can play: `node`
/// itself first, then the others in its top-level frame.
pub fn video_layers(doc: &Document, node: NodeId) -> Vec<NodeId> {
    let root = doc.top_level_frame(node).unwrap_or(node);
    let mut v: Vec<NodeId> = std::iter::once(node)
        .chain(doc.subtree(root))
        .filter(|i| has_video(doc, *i))
        .collect();
    v.dedup();
    v.truncate(400);
    v
}

/// A video action of the kind labelled `label` on `node` (it keeps the video
/// `cur` plays); `None` when `label` isn't a video action or there's no video
/// to play.
pub fn video_action(
    label: &str,
    doc: &Document,
    node: NodeId,
    cur: Option<&Action>,
) -> Option<Action> {
    let op = VideoOp::ALL.into_iter().find(|o| o.label() == label)?;
    let (dest, secs) = match cur {
        Some(Action::Video { dest, secs, .. }) if has_video(doc, *dest) => (*dest, *secs),
        _ => (video_layers(doc, node).first().copied()?, 0.0),
    };
    Some(Action::Video {
        dest,
        op,
        secs: action_secs(op, secs),
    })
}

/// The seconds a video action of `op` takes: a skip with no time yet is five
/// seconds, everything else keeps `secs`.
pub fn action_secs(op: VideoOp, secs: f64) -> f64 {
    if op.takes_secs() && secs == 0.0 {
        5.0
    } else {
        secs
    }
}

/// `secs` clamped into the range a video skip can be saved with; `None` when it
/// is not a finite number.
pub fn clamp_secs(secs: f64) -> Option<f64> {
    secs.is_finite().then(|| secs.clamp(0.0, MAX_VIDEO_SECS))
}

/// One of the three playback options a video fill shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlaybackOption {
    /// Whether the option is on.
    pub on: bool,
    /// The row's label.
    pub label: &'static str,
    /// The key the option has in `proto.videoPlayback`'s params.
    pub key: &'static str,
}

/// The playback options of `v`, in the order the rows show them.
pub fn playback_options(v: &VideoPlayback) -> [PlaybackOption; 3] {
    [
        PlaybackOption {
            on: v.autoplay,
            label: "Autoplay",
            key: "autoplay",
        },
        PlaybackOption {
            on: v.looping,
            label: "Loop",
            key: "loop",
        },
        PlaybackOption {
            on: v.muted,
            label: "Mute",
            key: "mute",
        },
    ]
}

/// The params of `proto.videoPlayback`: the layers, and the fill when the
/// target is one fill of one layer.
pub fn playback_params(sel: &[NodeId], index: Option<usize>) -> Value {
    match index {
        Some(k) => json!({ "ids": sel, "index": k }),
        None => json!({ "ids": sel }),
    }
}

/// `target` with `option` turned over: the params of the command a click on the
/// row runs.
pub fn toggled(target: &Value, option: PlaybackOption) -> Value {
    let mut p = target.clone();
    p[option.key] = json!(!option.on);
    p
}

/// The command that gives the video action at `slot` the seconds `secs`, or
/// `None` when `secs` is not a finite number.
pub fn set_video_secs(slot: &Slot, dest: NodeId, op: VideoOp, secs: f64) -> Option<ProtoCommand> {
    let secs = clamp_secs(secs)?;
    Some(ProtoCommand::set_action(
        slot,
        Action::Video { dest, op, secs },
    ))
}

/// The command that gives the video action at `slot` the destination `dest`.
pub fn set_video_dest(slot: &Slot, dest: NodeId, op: VideoOp, secs: f64) -> ProtoCommand {
    ProtoCommand::set_action(slot, Action::Video { dest, op, secs })
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

/// What the panel remembers between frames.
#[derive(Clone, Debug, Default)]
pub struct ProtoMediaState {
    /// The action whose video layer list is open, if any.
    pub open: Option<Slot>,
}

/// The Prototype tab's video controls, over the one session.
#[derive(Clone)]
pub struct ProtoMediaPanel {
    /// The engine, shared with the rest of the editor.
    session: Rc<RefCell<Session>>,
    /// The dropdown open between frames.
    state: Rc<RefCell<ProtoMediaState>>,
}

impl ProtoMediaPanel {
    /// A panel reading `session`.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self {
            session,
            state: Rc::new(RefCell::new(ProtoMediaState::default())),
        }
    }

    /// Playback of the selected layers' video fills in a presented prototype,
    /// when they all have one; `None` otherwise.
    ///
    /// One layer with several video fills shows each fill's options on their
    /// own, topmost first as the Fill section lists them; otherwise one set of
    /// options covers every video fill.
    pub fn playback_section(&self) -> Option<AnyElement> {
        let read = read(&self.session)?;
        let doc = &read.doc;
        let sel = read.selection;
        if sel.is_empty() || !sel.iter().all(|i| has_video(doc, *i)) {
            return None;
        }
        let options =
            |id: NodeId, k: usize| match doc.node(id).and_then(|n| n.fills.get(k)).map(|p| &p.kind)
            {
                Some(PaintKind::Image(img)) => Some(img.video.clone()),
                _ => None,
            };
        let fills = match sel.as_slice() {
            [id] => video_fills(doc, *id),
            _ => Vec::new(),
        };
        let mut section = div()
            .flex()
            .flex_col()
            .w_full()
            .child(separator())
            .child(section_header("Video playback"));
        if fills.len() > 1 {
            for (n, k) in fills.iter().rev().enumerate() {
                let Some(v) = options(sel[0], *k) else {
                    continue;
                };
                section =
                    section
                        .child(sublabels(&format!("Video {}", n + 1)))
                        .child(playback_rows(
                            &self.session,
                            &v,
                            playback_params(&sel, Some(*k)),
                        ));
            }
        } else {
            let Some(v) = sel
                .first()
                .and_then(|i| options(*i, *video_fills(doc, *i).first()?))
            else {
                return None;
            };
            section = section.child(playback_rows(
                &self.session,
                &v,
                playback_params(&sel, None),
            ));
        }
        section = section.child(note(
            "Videos play without sound: Mute is saved, but nothing is heard either way.",
        ));
        Some(section.into_any_element())
    }

    /// A video action's settings: the video it plays, and the seconds a skip
    /// takes.
    pub fn video_fields(&self, slot: &Slot, dest: NodeId, op: VideoOp, secs: f64) -> AnyElement {
        let (name, layers) = {
            let session = self.session.borrow();
            let Ok(ds) = session.ds() else {
                return div().into_any_element();
            };
            let doc = &ds.doc;
            let name = doc
                .node(dest)
                .map_or_else(|| "Missing layer".to_owned(), |n| n.name.clone());
            let layers = video_layers(doc, slot.node)
                .into_iter()
                .map(|d| (d, doc.node(d).map_or_else(String::new, |n| n.name.clone())))
                .collect::<Vec<_>>();
            (name, layers)
        };
        let is_open = self.state.borrow().open.as_ref() == Some(&slot);
        let toggle_state = Rc::clone(&self.state);
        let toggle_slot = slot.clone();
        let button = div()
            .id(SharedString::from(format!(
                "proto-media-toggle-{}-{}",
                slot.node, slot.k
            )))
            .h(px(32.0))
            .w_full()
            .px_2()
            .flex()
            .items_center()
            .cursor_pointer()
            .border_1()
            .border_color(accent().alpha(0.5))
            .rounded_md()
            .child(name)
            .on_click(move |_, window, _| {
                let mut state = toggle_state.borrow_mut();
                state.open = if state.open.as_ref() == Some(&toggle_slot) {
                    None
                } else {
                    Some(toggle_slot.clone())
                };
                drop(state);
                window.refresh();
            });
        let mut fields = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_1()
            .child(sublabels("Video"))
            .child(button);
        if is_open {
            let mut menu = div()
                .flex()
                .flex_col()
                .w_full()
                .border_1()
                .border_color(accent().alpha(0.4))
                .rounded_md();
            for (d, n) in layers {
                let session = Rc::clone(&self.session);
                let open = Rc::clone(&self.state);
                let slot = slot.clone();
                let mark = if d == dest { format!("✓ {n}") } else { n };
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!("proto-media-layer-{d}")))
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .child(mark)
                        .on_click(move |_, window, _| {
                            run(&session, &set_video_dest(&slot, d, op, secs));
                            open.borrow_mut().open = None;
                            window.refresh();
                        }),
                );
            }
            fields = fields.child(menu);
        }
        if op.takes_secs() {
            let label = if op == VideoOp::SkipTo {
                "Time"
            } else {
                "Skip by"
            };
            let minus_session = Rc::clone(&self.session);
            let minus_slot = slot.clone();
            let minus = div()
                .id("proto-media-minus")
                .px_2()
                .cursor_pointer()
                .child("-")
                .on_click(move |_, window, _| {
                    if let Some(command) = set_video_secs(&minus_slot, dest, op, secs - 0.5) {
                        run(&minus_session, &command);
                        window.refresh();
                    }
                });
            let plus_session = Rc::clone(&self.session);
            let plus_slot = slot.clone();
            let plus = div()
                .id("proto-media-plus")
                .px_2()
                .cursor_pointer()
                .child("+")
                .on_click(move |_, window, _| {
                    if let Some(command) = set_video_secs(&plus_slot, dest, op, secs + 0.5) {
                        run(&plus_session, &command);
                        window.refresh();
                    }
                });
            fields = fields.child(
                div()
                    .h(px(32.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(label)
                    .child(minus)
                    .child(format!("{secs:.1} s"))
                    .child(plus),
            );
        }
        fields.into_any_element()
    }
}

/// The session's document and selection, read once.
struct Read {
    /// The document.
    doc: Arc<Document>,
    /// The selected layers.
    selection: Vec<NodeId>,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        selection: ds.selection.clone(),
    })
}

/// Run a prototype command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, command: &ProtoCommand) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(command.id, &command.params) {
        eprintln!(
            "spool_engine_command_failed id={} error={error}",
            command.id
        );
    }
}

/// Autoplay, Loop and Mute checkboxes showing `v`; a click runs
/// `proto.videoPlayback` with `target` (the layers, and the fill when it is
/// one) and the option turned over.
fn playback_rows(
    session: &Rc<RefCell<Session>>,
    v: &VideoPlayback,
    target: Value,
) -> impl IntoElement {
    let mut rows = div().flex().flex_col().w_full();
    for (i, option) in playback_options(v).into_iter().enumerate() {
        let session = Rc::clone(session);
        let target = target.clone();
        rows = rows.child(
            div()
                .id(SharedString::from(format!("proto-media-playback-{i}")))
                .h(px(28.0))
                .w_full()
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .child(checkbox(option))
                .on_click(move |_, window, _| {
                    run(
                        &session,
                        &ProtoCommand::new("proto.videoPlayback", toggled(&target, option)),
                    );
                    window.refresh();
                }),
        );
    }
    rows
}

// ---------------------------------------------------------------------------
// The widgets
// ---------------------------------------------------------------------------

/// The prototype accent: the same colour the wires use.
fn accent() -> Hsla {
    Hsla::from(rgb(crate::theme::tokens_now().accent))
}

/// White: the check mark is read on the accent.
fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

/// A separator between sections.
fn separator() -> impl IntoElement {
    div().w_full().h(px(1.0)).bg(accent().alpha(0.25))
}

/// A section's heading.
fn section_header(label: &str) -> impl IntoElement {
    div().w_full().py_1().text_sm().child(label.to_owned())
}

/// A group's small heading.
fn sublabels(label: &str) -> impl IntoElement {
    div().w_full().pt_1().text_xs().child(label.to_owned())
}

/// A section's explanatory note.
fn note(label: &str) -> impl IntoElement {
    div().w_full().py_1().text_xs().child(label.to_owned())
}

/// A checkbox row's box and label.
fn checkbox(option: PlaybackOption) -> impl IntoElement {
    let mark: AnyElement = if option.on {
        div()
            .w(px(14.0))
            .h(px(14.0))
            .rounded_sm()
            .bg(accent())
            .flex()
            .items_center()
            .justify_center()
            .text_color(white())
            .child("✓")
            .into_any_element()
    } else {
        div()
            .w(px(14.0))
            .h(px(14.0))
            .rounded_sm()
            .border_1()
            .border_color(accent())
            .into_any_element()
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(mark)
        .child(option.label)
}
