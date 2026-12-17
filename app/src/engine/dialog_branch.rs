//! Branches in the UI: the banner on a branch tab ("Branch of <file>", Review and merge) and the
//! review dialog: the main file and the branch side by side (or one over the other) with Dev
//! Mode's compare pieces, the conflicts with a branch / main choice each, what changed on each
//! side, and Update from main / Merge. The Branches list is in the version history panel.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/branch_ui.rs`. The model is the reference's: the
//! open review's state, the cache of what it worked out from, and the frame lookup the images
//! use. The window is a GPUI element.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::branches::{self, BranchState, Review, Side, SideChanges};
use figcraft_engine::devcompare::ChangeKind;
use figcraft_engine::Session;
use gpui::{
    div, img, prelude::*, px, rgb, AnyElement, Context, Div, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use serde_json::{json, Value};

use super::dialog_version_compare::{split_at, SplitGhost};
use super::i18n::{trf, trn};
use super::panel_dev_compare::{Mode, Shot};
use crate::theme;

/// The open review dialog.
pub struct ReviewView {
    /// The main file's tab (its uid) and the branch.
    pub main: u64,
    pub id: String,
    pub mode: Mode,
    /// Where the overlay slider is (0 = all branch, 1 = all main).
    pub split: f32,
    /// The side chosen per conflict key.
    pub picks: BTreeMap<String, Side>,
    /// The layer whose frame the images show.
    selected: Option<NodeId>,
    hovered: Option<NodeId>,
    cache: Option<Cached>,
    /// The review being shown, when one is open.
    pub review: Option<Review>,
    /// The frame the images show, and the main file's and the branch's renderings of it.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
    /// The branch's document and the main file's, kept so a row click can render another frame.
    shown: Option<(Arc<Document>, Arc<Document>)>,
}

impl ReviewView {
    /// A review of branch `id` of the main file `main`, with nothing chosen yet.
    pub fn new(main: u64, id: String) -> Self {
        Self {
            main,
            id,
            mode: Mode::default(),
            split: 0.5,
            picks: BTreeMap::new(),
            selected: None,
            hovered: None,
            cache: None,
            review: None,
            shots: None,
            shown: None,
        }
    }

    /// Open the review of branch `id` of the file shown (or of the file a branch
    /// tab belongs to).
    pub fn open(session: &Session, id: Option<&str>) -> Option<Self> {
        let (mi, bi) = branches::locate(session, "branch.review", id).ok()?;
        let main = session.docs.get(mi)?;
        let branch = main.branches.get(bi)?;
        let mut view = Self::new(main.uid, branch.id.clone());
        if let Ok((review, head, main_doc)) = branches::review_with_documents(session, mi, bi) {
            view.shots_from(&head, &main_doc, &review);
            view.shown = Some((head, main_doc));
            view.review = Some(review);
        }
        Some(view)
    }

    /// The side chosen per conflict key, as `branch.updateFromMain` and
    /// `branch.merge` read it.
    pub fn resolutions(&self) -> Value {
        json!(self
            .picks
            .iter()
            .map(|(key, side)| (key.clone(), json!(side.name())))
            .collect::<serde_json::Map<_, _>>())
    }
}

/// What the dialog shows, built for one version of the main file and the branch.
struct Cached {
    /// The base, branch and main file it was built for (when one changes, it is built again).
    docs: [Arc<Document>; 3],
    /// The branch and the main file the review was worked out from, which the shots show: a
    /// branch made outside a live session shows what it adds under the ids merging gives it.
    shown: Option<(Arc<Document>, Arc<Document>)>,
    review: Result<Review, String>,
}

/// The top-level frame (a page's child) `id` is in, or `id` itself.
pub fn frame_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = id;
    for _ in 0..10_000 {
        let parent = doc.node(cur)?.parent?;
        if doc.node(parent)?.is_page() {
            return Some(cur);
        }
        cur = parent;
    }
    None
}

// ═══════════════════════════════════════════════════════════════════════════
// The window
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the branch review must be able to do.
pub trait BranchHost: Sized + 'static {
    /// Close the review.
    fn close_branch_review(&mut self, cx: &mut Context<Self>);
    /// Open the review of the branch the banner names.
    fn open_branch_review(&mut self, cx: &mut Context<Self>);
    /// Run a branch command (`branch.updateFromMain`, `branch.merge`) with the
    /// chosen resolutions. Returns whether it ran.
    fn run_branch(&mut self, command: &'static str, params: Value, cx: &mut Context<Self>) -> bool;
}

/// The shared state a surface holds for the review.
pub type BranchHandle = Rc<RefCell<ReviewView>>;

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// A secondary action.
    Quiet,
    /// The window's main action.
    Primary,
}

/// One small text button: quiet until hovered, dimmed when it has no action.
fn button<T: BranchHost>(
    id: SharedString,
    label: &str,
    tone: Tone,
    on_click: Option<impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let enabled = on_click.is_some();
    let debug = id.clone();
    let mut out = div()
        .id(id)
        .debug_selector(move || debug.to_string())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .bg(rgb(match tone {
            Tone::Quiet => theme::tokens_now().field,
            Tone::Primary => theme::tokens_now().selected_row,
        }))
        .child(label.to_owned());
    if let Some(on_click) = on_click {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)));
    }
    out
}

/// One choice: a filled dot when on, its label, and the click that takes it.
fn radio<T: BranchHost>(
    id: SharedString,
    on: bool,
    label: &str,
    on_click: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let debug = id.clone();
    div()
        .id(id)
        .debug_selector(move || debug.to_string())
        .flex()
        .items_center()
        .gap_1()
        .px(px(28.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .child(
            div()
                .w(px(8.0))
                .h(px(8.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(if on {
                    theme::tokens_now().accent
                } else {
                    theme::BORDER_SOFT
                }))
                .bg(rgb(if on {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().bg
                })),
        )
        .child(label.to_owned())
        .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)))
}

/// One line of muted text.
fn note(text: &str) -> AnyElement {
    div()
        .px(px(16.0))
        .py_1()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
        .into_any_element()
}

/// One version's image, fitted into a pane, with its label and the changed
/// layers outlined over it (the hovered one heavier).
fn pane(shot: &Shot, label: &str, side: &'static str, hovered: Option<NodeId>) -> AnyElement {
    let (w, h) = shot.size();
    let scale = (240.0 / w).min(180.0 / h).min(2.0);
    let (x0, y0, _, _) = shot.area();
    let mut stack = div().relative().w(px(w * scale)).h(px(h * scale));
    stack = stack.child(match shot.image() {
        Some(image) => img(Arc::clone(image))
            .absolute()
            .size_full()
            .into_any_element(),
        None => div()
            .absolute()
            .size_full()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .into_any_element(),
    });
    for (id, kind, b) in shot.boxes() {
        let hot = hovered == Some(*id);
        let selector = if hot {
            format!("branch-review-mark-{}-hot", id.0)
        } else {
            format!("branch-review-mark-{}", id.0)
        };
        let mut mark = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .absolute()
            .left(px(((b.0 - x0) * f64::from(scale)) as f32))
            .top(px(((b.1 - y0) * f64::from(scale)) as f32))
            .w(px(((b.2 - b.0) * f64::from(scale)) as f32))
            .h(px(((b.3 - b.1) * f64::from(scale)) as f32))
            .border_color(rgb(super::panel_dev_compare::kind_color(*kind)));
        mark = if hot {
            mark.border_2()
        } else {
            mark.border_1()
        };
        stack = stack.child(mark);
    }
    div()
        .id(SharedString::from(format!("branch-review-image-{side}")))
        .debug_selector(move || format!("branch-review-image-{side}"))
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label.to_owned()),
        )
        .child(stack)
        .into_any_element()
}

/// A side with no rendering: its label and an empty box.
fn missing_image(label: &str, side: &'static str) -> AnyElement {
    div()
        .id(SharedString::from(format!("branch-review-image-{side}")))
        .debug_selector(move || format!("branch-review-image-{side}"))
        .flex()
        .flex_col()
        .items_center()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label.to_owned()),
        )
        .child(
            div()
                .w(px(240.0))
                .h(px(180.0))
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("No image"),
        )
        .into_any_element()
}

/// A section title with its count.
fn title(text: &str, n: usize) -> AnyElement {
    div()
        .h(px(32.0))
        .flex()
        .items_center()
        .px(px(16.0))
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text))
        .child(format!("{text} · {n}"))
        .into_any_element()
}

/// The footer's status line for `review`, with `picks` chosen.
fn status(review: &Review, picks: &BTreeMap<String, Side>) -> String {
    let left = review
        .conflicts
        .iter()
        .filter(|conflict| !picks.contains_key(&conflict.key))
        .count();
    match (review.state == BranchState::Active, left) {
        (false, _) => "This branch was merged or archived.".to_owned(),
        (true, 0) if review.conflicts.is_empty() => "No conflicts.".to_owned(),
        (true, 0) => "Every conflict has a choice.".to_owned(),
        (true, n) => trn("{n} conflicts to resolve", n, &[]),
    }
}

/// One version's image at `w` by `h`, with its side's selector.
fn shot_image(shot: &Shot, side: &'static str, w: f32, h: f32) -> AnyElement {
    let selector = format!("branch-review-image-{side}");
    let content = match shot.image() {
        Some(image) => img(Arc::clone(image)).w(px(w)).h(px(h)).into_any_element(),
        None => div()
            .w(px(w))
            .h(px(h))
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .into_any_element(),
    };
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .child(content)
        .into_any_element()
}

/// The switch between the two compare modes.
fn mode_row<T: BranchHost>(state: &BranchHandle, cx: &mut Context<T>) -> AnyElement {
    let mode = state.borrow().mode;
    let mut row = div().flex().items_center().gap_2();
    for m in [Mode::SideBySide, Mode::Overlay] {
        let chosen = mode == m;
        let next = Rc::clone(state);
        let selector = format!("branch-mode-{}", m.label());
        row = row.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .px(px(8.0))
                .py(px(3.0))
                .rounded_md()
                .text_xs()
                .cursor_pointer()
                .text_color(rgb(if chosen {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_secondary
                }))
                .bg(rgb(if chosen {
                    theme::tokens_now().selected_row
                } else {
                    theme::tokens_now().field
                }))
                .child(m.label())
                .on_click(cx.listener(move |_host, _, _, cx| {
                    next.borrow_mut().mode = m;
                    cx.notify();
                })),
        );
    }
    row.into_any_element()
}

/// The two versions over each other: the branch whole, the main left of the split, a line
/// between, and a rail that sets it.
fn overlay_panes<T: BranchHost>(
    main: &Shot,
    branch: &Shot,
    split: f32,
    state: &BranchHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let (w, h) = branch.size();
    let scale = (480.0 / w).min(360.0 / h).min(2.0);
    let (w, h) = (w * scale, h * scale);
    let split = split.clamp(0.0, 1.0);
    let stack = div()
        .id("branch-review-overlay")
        .debug_selector(|| "branch-review-overlay".to_owned())
        .relative()
        .w(px(w))
        .h(px(h))
        .child(shot_image(branch, "branch", w, h))
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .w(px(w * split))
                .h(px(h))
                .overflow_hidden()
                .child(shot_image(main, "main", w, h)),
        )
        .child(
            div()
                .absolute()
                .left(px(w * split))
                .top(px(0.0))
                .w(px(1.0))
                .h(px(h))
                .bg(rgb(theme::tokens_now().accent)),
        );
    let drag_state = Rc::clone(state);
    let drag_entity = cx.entity();
    let drag_ghost = cx.new(|_| SplitGhost);
    let mut rail = div()
        .id("branch-review-split")
        .debug_selector(|| "branch-review-split".to_owned())
        .flex()
        .items_center()
        .gap(px(1.0))
        .w(px(w))
        .h(px(10.0))
        .on_drag((), move |_, _, _, _| drag_ghost.clone())
        .on_drag_move::<()>(move |event, _window, app| {
            drag_state.borrow_mut().split = split_at(event.bounds, event.event.position);
            drag_entity.update(app, |_, cx| cx.notify());
        });
    for i in 0..=10 {
        let at = i as f32 / 10.0;
        let chosen = (at - split).abs() < 0.05;
        let state = Rc::clone(state);
        rail = rail.child(
            div()
                .id(SharedString::from(format!("branch-split-{i}")))
                .debug_selector(move || format!("branch-split-{i}"))
                .flex_1()
                .h(px(6.0))
                .rounded_full()
                .bg(rgb(if chosen {
                    theme::tokens_now().accent
                } else {
                    theme::BORDER_SOFT
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    state.borrow_mut().split = at;
                    cx.notify();
                })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(stack)
        .child(rail)
        .into_any_element()
}

/// The review window: conflicts with their choice, each side's changes, the
/// status and Update from main / Merge / Close.
///
/// The rendered comparison of the two versions is not drawn yet: it needs a
/// public constructor for Dev Mode's [`Shot`].
pub fn branch_review_dialog<T: BranchHost>(
    state: &BranchHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let view = state.borrow();
    let Some(review) = view.review.as_ref() else {
        return div().into_any_element();
    };
    let (id, picks, selected) = (view.id.clone(), view.picks.clone(), view.selected);
    let left = review
        .conflicts
        .iter()
        .filter(|conflict| !picks.contains_key(&conflict.key))
        .count();
    let ready = review.state == BranchState::Active && left == 0;
    let main_changed = !(review.main.layers.is_empty() && review.main.document.is_empty());

    let mut list = div()
        .id("branch-review-list")
        .debug_selector(|| "branch-review-list".to_owned())
        .flex()
        .flex_col()
        .max_h(px(420.0))
        .overflow_y_scroll();
    if !review.conflicts.is_empty() {
        list = list.child(title("Conflicts", review.conflicts.len()));
        for conflict in &review.conflicts {
            let label = match conflict.deleted_by {
                Some(Side::Branch) => trf(
                    "{name} · deleted on the branch",
                    &[("name", &conflict.name)],
                ),
                Some(Side::Main) => trf("{name} · deleted on main", &[("name", &conflict.name)]),
                None => trf(
                    "{name} · {property}",
                    &[("name", &conflict.name), ("property", &conflict.property)],
                ),
            };
            let is_selected = conflict.id.is_some() && conflict.id == selected;
            let mut row = div()
                .id(SharedString::from(format!(
                    "branch-conflict-{}",
                    conflict.key
                )))
                .px(px(16.0))
                .py_1()
                .text_xs()
                .text_color(rgb(if is_selected {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_secondary
                }))
                .child(label);
            if let Some(id) = conflict.id {
                let select_state = Rc::clone(state);
                let hover_state = Rc::clone(state);
                row = row
                    .cursor_pointer()
                    .on_hover(cx.listener(move |_host, hovered: &bool, _window, cx| {
                        let mut view = hover_state.borrow_mut();
                        if *hovered {
                            view.hovered = Some(id);
                        } else if view.hovered == Some(id) {
                            view.hovered = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        select_state.borrow_mut().select(id);
                        cx.notify();
                    }));
            }
            list = list.child(row);
            for (side, side_name, value) in [
                (Side::Branch, "Branch", &conflict.branch),
                (Side::Main, "Main", &conflict.main),
            ] {
                let pick_state = Rc::clone(state);
                let key = conflict.key.clone();
                let picked = picks.get(&conflict.key).copied() == Some(side);
                list = list.child(radio(
                    SharedString::from(format!("branch-pick-{}-{side_name}", conflict.key)),
                    picked,
                    &format!("{side_name}: {value}"),
                    move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                        pick_state.borrow_mut().picks.insert(key.clone(), side);
                        cx.notify();
                    },
                    cx,
                ));
            }
        }
        list = list.child(
            div()
                .h(px(1.0))
                .mx(px(16.0))
                .bg(rgb(theme::BORDER_SOFT))
                .into_any_element(),
        );
    }
    for (label, side) in [
        ("Changes on the branch", &review.branch),
        ("Changes on main", &review.main),
    ] {
        list = list.child(title(label, side.layers.len() + side.document.len()));
        if side.layers.is_empty() && side.document.is_empty() {
            list = list.child(note("None."));
        }
        for change in &side.layers {
            let is_selected = selected == Some(change.id);
            let select_state = Rc::clone(state);
            let hover_state = Rc::clone(state);
            let id = change.id;
            list = list.child(
                div()
                    .id(SharedString::from(format!("branch-change-{}", id.0)))
                    .debug_selector(move || format!("branch-change-{}", id.0))
                    .px(px(16.0))
                    .text_xs()
                    .cursor_pointer()
                    .text_color(rgb(theme::tokens_now().text))
                    .when(is_selected, |row| {
                        row.bg(rgb(theme::tokens_now().selected_row))
                    })
                    .on_hover(cx.listener(move |_host, hovered: &bool, _window, cx| {
                        let mut view = hover_state.borrow_mut();
                        if *hovered {
                            view.hovered = Some(id);
                        } else if view.hovered == Some(id) {
                            view.hovered = None;
                        }
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        select_state.borrow_mut().select(id);
                        cx.notify();
                    }))
                    .child(format!(
                        "{}{}",
                        "  ".repeat(change.depth.saturating_sub(1)),
                        change.name
                    )),
            );
            for line in &change.properties {
                list = list.child(
                    div()
                        .pl(px(28.0))
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(line.text.clone()),
                );
            }
        }
        for change in &side.document {
            list = list.child(
                div()
                    .px(px(16.0))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(change.what.clone()),
            );
        }
        if side.truncated {
            list = list.child(note("Only the first changed layers are listed."));
        }
    }

    let merge = {
        let state = Rc::clone(state);
        let id = id.clone();
        move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            let resolutions = state.borrow().resolutions();
            if host.run_branch(
                "branch.merge",
                json!({ "id": id, "resolutions": resolutions }),
                cx,
            ) {
                host.close_branch_review(cx);
            }
        }
    };
    let update = {
        let state = Rc::clone(state);
        move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            let resolutions = state.borrow().resolutions();
            if host.run_branch(
                "branch.updateFromMain",
                json!({ "id": id, "resolutions": resolutions }),
                cx,
            ) {
                state.borrow_mut().picks.clear();
                cx.notify();
            }
        }
    };
    let close = |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.close_branch_review(cx);
    };

    div()
        .id("branch-review-window")
        .debug_selector(|| "branch-review-window".to_owned())
        .flex()
        .flex_col()
        .w(px(560.0))
        .gap(px(8.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_sm()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rgb(theme::tokens_now().text))
                        .child("Review and merge"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(review.name.clone()),
                ),
        )
        .child(mode_row(state, cx))
        .child(match view.shots.as_ref() {
            Some((_, Some(main), Some(branch))) if view.mode == Mode::Overlay => {
                overlay_panes(main, branch, view.split, state, cx)
            }
            Some((_, Some(main), Some(branch))) => div()
                .flex()
                .items_start()
                .gap_4()
                .child(pane(main, "Main", "main", view.hovered))
                .child(pane(branch, "Branch", "branch", view.hovered))
                .into_any_element(),
            Some((_, main, branch)) if main.is_some() || branch.is_some() => {
                let mut row = div().flex().items_start().gap_4();
                match main {
                    Some(shot) => row = row.child(pane(shot, "Main", "main", view.hovered)),
                    None => row = row.child(missing_image("Main", "main")),
                }
                match branch {
                    Some(shot) => row = row.child(pane(shot, "Branch", "branch", view.hovered)),
                    None => row = row.child(missing_image("Branch", "branch")),
                }
                row.into_any_element()
            }
            _ => note("No layer changes to show."),
        })
        .child(list)
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(if left > 0 {
                            theme::tokens_now().danger
                        } else {
                            theme::tokens_now().text_secondary
                        }))
                        .child(status(review, &picks)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(button(
                            "branch-close".into(),
                            "Close",
                            Tone::Quiet,
                            Some(close),
                            cx,
                        ))
                        .child(button(
                            "branch-update".into(),
                            "Update from main",
                            Tone::Quiet,
                            (ready && main_changed).then_some(update),
                            cx,
                        ))
                        .child(button(
                            "branch-merge".into(),
                            "Merge into main",
                            Tone::Primary,
                            ready.then_some(merge),
                            cx,
                        )),
                ),
        )
        .into_any_element()
}

/// What a branch tab's banner says.
#[derive(Clone, Debug, PartialEq)]
pub struct Banner {
    /// The main file's name.
    pub file: String,
    /// The branch's name.
    pub name: String,
    /// Whether the branch still takes changes (else it was merged or archived).
    pub active: bool,
}

impl Banner {
    /// The banner of branch `id` of file `main`, when both are open.
    pub fn for_branch(session: &Session, main: u64, id: &str) -> Option<Self> {
        let doc = session.docs.iter().find(|doc| doc.uid == main)?;
        let branch = doc.branches.iter().find(|branch| branch.id == id)?;
        Some(Self {
            file: doc.doc.name.clone(),
            name: branch.name.clone(),
            active: branch.state == BranchState::Active,
        })
    }

    /// The line under the branch's name.
    pub fn text(&self) -> String {
        if self.active {
            trf("Branch of {file}", &[("file", &self.file)])
        } else {
            trf(
                "Branch of {file} · merged or archived",
                &[("file", &self.file)],
            )
        }
    }
}

/// A branch tab's banner: the branch's name, the file it is a branch of and Review and merge.
pub fn branch_banner<T: BranchHost>(banner: &Banner, cx: &mut Context<T>) -> AnyElement {
    let review = move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.open_branch_review(cx);
    };
    div()
        .id("branch-banner")
        .debug_selector(|| "branch-banner".to_owned())
        .flex()
        .items_center()
        .gap_2()
        .h(px(24.0))
        .px(px(10.0))
        .bg(rgb(theme::tokens_now().field))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .child(
            div()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(format!("\u{201c}{}\u{201d}", banner.name)),
        )
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(banner.text()),
        )
        .child(button(
            "branch-banner-review".into(),
            "Review and merge",
            Tone::Primary,
            banner.active.then_some(review),
            cx,
        ))
        .into_any_element()
}

/// `doc`'s rendering of frame `frame`, the layers of `changes` in it outlined, and the
/// conflicts as changed.
fn shot(
    doc: &Document,
    frame: NodeId,
    changes: &SideChanges,
    conflicts: &[NodeId],
) -> Option<Shot> {
    doc.node(frame)?;
    let marks = changes
        .layers
        .iter()
        .map(|change| (change.id, change.change))
        .chain(conflicts.iter().map(|id| (*id, ChangeKind::Changed)));
    Shot::new(
        doc,
        frame,
        marks.filter(|(id, _)| *id != frame && frame_of(doc, *id) == Some(frame)),
    )
}

impl ReviewView {
    /// Work out the frame the images show and render it in both versions: the chosen
    /// layer's frame, else the first conflict's or change's.
    pub fn shots_from(&mut self, head: &Arc<Document>, main: &Arc<Document>, review: &Review) {
        let first = review
            .conflicts
            .iter()
            .filter_map(|conflict| conflict.id)
            .chain(
                review
                    .branch
                    .layers
                    .iter()
                    .chain(&review.main.layers)
                    .map(|change| change.id),
            )
            .next();
        let target = self.selected.or(first);
        let frame = target.and_then(|id| frame_of(main, id).or_else(|| frame_of(head, id)));
        let conflicts: Vec<NodeId> = review.conflicts.iter().filter_map(|c| c.id).collect();
        self.shots = frame.map(|frame| {
            (
                frame,
                shot(main, frame, &review.main, &conflicts),
                shot(head, frame, &review.branch, &conflicts),
            )
        });
    }

    /// Shows `id`'s frame in the images, when the review has the documents to render it.
    pub fn select(&mut self, id: NodeId) {
        self.selected = Some(id);
        if let (Some(review), Some((head, main))) = (self.review.clone(), self.shown.clone()) {
            self.shots_from(&head, &main, &review);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    #[test]
    fn a_layer_belongs_to_its_top_level_frame() {
        let mut doc = Document::new("branch");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let group = doc
            .create(frame, NodeKind::Group, "Group", 10.0, 10.0, 50.0, 50.0)
            .expect("a group");
        let layer = doc
            .create(group, NodeKind::Rectangle, "Rect", 20.0, 20.0, 10.0, 10.0)
            .expect("a layer");
        assert_eq!(frame_of(&doc, layer), Some(frame), "through the group");
        assert_eq!(frame_of(&doc, group), Some(frame));
        assert_eq!(frame_of(&doc, frame), Some(frame), "a frame is its own");
        assert_eq!(frame_of(&doc, page), None, "a page has no frame above it");
    }

    #[test]
    fn a_missing_node_has_no_frame() {
        let doc = Document::new("branch");
        assert_eq!(frame_of(&doc, NodeId(9999)), None);
    }

    #[test]
    fn the_picks_are_the_resolutions_the_commands_read() {
        let mut view = ReviewView::new(7, "b1".to_owned());
        assert_eq!(view.resolutions(), json!({}));
        view.picks.insert("k1".to_owned(), Side::Branch);
        view.picks.insert("k2".to_owned(), Side::Main);
        assert_eq!(view.resolutions(), json!({"k1": "branch", "k2": "main"}));
    }

    // ── The window, in a real window ─────────────────────────────────────────

    use figcraft_engine::branches::{ConflictRow, SideChanges};
    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext};

    fn review() -> Review {
        Review {
            id: "b1".to_owned(),
            name: "Branch one".to_owned(),
            state: BranchState::Active,
            branch: SideChanges {
                layers: Vec::new(),
                document: Vec::new(),
                truncated: false,
            },
            main: SideChanges {
                layers: Vec::new(),
                document: Vec::new(),
                truncated: false,
            },
            conflicts: Vec::new(),
        }
    }

    /// A surface for the window to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: BranchHandle,
        asked: Rc<RefCell<Vec<(&'static str, Value)>>>,
        closed: Rc<RefCell<bool>>,
        ran: Rc<RefCell<bool>>,
    }

    impl Host {
        fn new(review: Review) -> Self {
            let state = Rc::new(RefCell::new(ReviewView::new(1, "b1".to_owned())));
            state.borrow_mut().review = Some(review);
            Self {
                state,
                asked: Rc::new(RefCell::new(Vec::new())),
                closed: Rc::new(RefCell::new(false)),
                ran: Rc::new(RefCell::new(true)),
            }
        }
    }

    impl BranchHost for Host {
        fn close_branch_review(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn open_branch_review(&mut self, _cx: &mut Context<Self>) {}

        fn run_branch(
            &mut self,
            command: &'static str,
            params: Value,
            cx: &mut Context<Self>,
        ) -> bool {
            self.asked.borrow_mut().push((command, params));
            cx.notify();
            *self.ran.borrow()
        }
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            branch_review_dialog(&self.state, cx)
        }
    }

    /// Draw the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(700.0), px(600.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the window draws.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the window draws {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    #[gpui::test]
    fn an_unconflicted_branch_merges(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host::new(review()));
        draw(&root, window);
        click(window, "branch-merge");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "one command");
        assert_eq!(asked[0].0, "branch.merge");
        assert_eq!(asked[0].1["id"], "b1");
        assert_eq!(asked[0].1["resolutions"], json!({}));
        assert!(
            root.read_with(cx, |host, _| *host.closed.borrow()),
            "the window closes after the merge"
        );
    }

    #[gpui::test]
    fn a_failed_merge_keeps_the_window_open(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host::new(review()));
        window.update(|_, app| root.update(app, |host, _| *host.ran.borrow_mut() = false));
        draw(&root, window);
        click(window, "branch-merge");
        assert!(
            !root.read_with(cx, |host, _| *host.closed.borrow()),
            "a refused merge does not close the window"
        );
    }

    #[gpui::test]
    fn a_conflict_needs_a_choice_before_merging(cx: &mut gpui::TestAppContext) {
        let mut review = review();
        review.conflicts.push(ConflictRow {
            key: "k".to_owned(),
            id: None,
            name: "Rect".to_owned(),
            property: "opacity".to_owned(),
            branch: "0.5".to_owned(),
            main: "1".to_owned(),
            deleted_by: None,
        });
        let (root, window) = cx.add_window_view(|_, _| Host::new(review));
        draw(&root, window);
        // The first click is blocked by the conflict: only the second asks.
        click(window, "branch-merge");
        click(window, "branch-pick-k-Branch");
        draw(&root, window);
        click(window, "branch-merge");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "a conflict blocks the merge");
        assert_eq!(
            asked[0].1["resolutions"],
            json!({"k": "branch"}),
            "the chosen side is the resolution"
        );
    }

    #[gpui::test]
    fn a_row_click_shows_that_layers_frame(cx: &mut gpui::TestAppContext) {
        use figcraft_engine::devcompare::LayerChange;

        let mut main = Document::new("main");
        let page = main.pages[0];
        let mut frames = Vec::new();
        for k in 0..2 {
            let frame = main
                .create(
                    page,
                    NodeKind::Frame,
                    &format!("Frame{k}"),
                    0.0,
                    0.0,
                    100.0,
                    100.0,
                )
                .expect("a frame");
            let child = main
                .create(
                    frame,
                    NodeKind::Rectangle,
                    &format!("Rect{k}"),
                    10.0,
                    10.0,
                    10.0,
                    10.0,
                )
                .expect("a layer");
            frames.push((frame, child));
        }
        // The branch is the same file with changes: the ids line up.
        let head = main.clone();
        let mut review = review();
        for (i, (_, child)) in frames.iter().enumerate() {
            review.branch.layers.push(LayerChange {
                id: *child,
                name: format!("Rect{i}"),
                type_name: "RECTANGLE",
                change: ChangeKind::Changed,
                depth: 1,
                layers: 1,
                properties: Vec::new(),
            });
        }
        let head = Arc::new(head);
        let main = Arc::new(main);
        let mut view = ReviewView::new(1, "b1".to_owned());
        view.review = Some(review.clone());
        view.shots_from(&head, &main, &review);
        view.shown = Some((head, main));
        view.hovered = Some(frames[1].1);
        assert_eq!(
            view.shots.as_ref().map(|shots| shots.0),
            Some(frames[0].0),
            "the first change shows first"
        );
        let host = Host {
            state: Rc::new(RefCell::new(view)),
            asked: Rc::new(RefCell::new(Vec::new())),
            closed: Rc::new(RefCell::new(false)),
            ran: Rc::new(RefCell::new(true)),
        };
        let (root, window) = cx.add_window_view(|_, _| host);
        draw(&root, window);
        let first: &'static str =
            Box::leak(format!("branch-review-mark-{}", frames[0].1 .0).into_boxed_str());
        assert!(
            window.debug_bounds(first).is_some(),
            "the shown frame's changed layer is marked"
        );
        let hot: &'static str =
            Box::leak(format!("branch-review-mark-{}-hot", frames[1].1 .0).into_boxed_str());
        assert!(
            window.debug_bounds(hot).is_none(),
            "the hovered layer is not in the shown frame yet"
        );
        let selector: &'static str =
            Box::leak(format!("branch-change-{}", frames[1].1 .0).into_boxed_str());
        click(window, selector);
        let shown = window.update(|_, app| {
            root.read_with(app, |host, _| {
                host.state.borrow().shots.as_ref().map(|shots| shots.0)
            })
        });
        assert_eq!(
            shown,
            Some(frames[1].0),
            "the clicked row's frame is the one shown"
        );
        assert!(
            window.debug_bounds(hot).is_some(),
            "and the hovered layer is marked hot in it"
        );
    }

    #[gpui::test]
    fn the_review_images_render_both_versions(cx: &mut gpui::TestAppContext) {
        let mut main = Document::new("main");
        let mut head = Document::new("branch");
        let mut pair: Option<(NodeId, NodeId)> = None;
        for doc in [&mut main, &mut head] {
            let page = doc.pages[0];
            let frame = doc
                .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
                .expect("a frame");
            let child = doc
                .create(frame, NodeKind::Rectangle, "Rect", 10.0, 10.0, 10.0, 10.0)
                .expect("a layer");
            pair = Some((frame, child));
        }
        let (_, child) = pair.expect("a pair");
        let mut review = review();
        review.conflicts.push(ConflictRow {
            key: "k".to_owned(),
            id: Some(child),
            name: "Rect".to_owned(),
            property: "opacity".to_owned(),
            branch: "0.5".to_owned(),
            main: "1".to_owned(),
            deleted_by: None,
        });
        let mut view = ReviewView::new(1, "b1".to_owned());
        view.review = Some(review.clone());
        view.shots_from(&Arc::new(head), &Arc::new(main), &review);
        let host = Host {
            state: Rc::new(RefCell::new(view)),
            asked: Rc::new(RefCell::new(Vec::new())),
            closed: Rc::new(RefCell::new(false)),
            ran: Rc::new(RefCell::new(true)),
        };
        let (root, window) = cx.add_window_view(|_, _| host);
        draw(&root, window);
        assert!(
            window.debug_bounds("branch-review-image-main").is_some(),
            "the main file's rendering"
        );
        assert!(
            window.debug_bounds("branch-review-image-branch").is_some(),
            "the branch's rendering"
        );
        // The overlay mode draws them over each other, with the split rail.
        click(window, "branch-mode-Overlay");
        draw(&root, window);
        assert!(
            window.debug_bounds("branch-review-overlay").is_some(),
            "the two versions over each other"
        );
        assert!(
            window.debug_bounds("branch-review-split").is_some(),
            "the split rail is under it"
        );
        click(window, "branch-split-3");
        let split =
            window.update(|_, app| root.read_with(app, |host, _| host.state.borrow().split));
        assert!(
            (split - 0.3).abs() < 1e-6,
            "a segment sets the split: {split}"
        );
    }

    #[test]
    fn a_banner_says_which_file_the_branch_is_of() {
        let active = Banner {
            file: "Board.fig".to_owned(),
            name: "Feature".to_owned(),
            active: true,
        };
        assert_eq!(active.text(), "Branch of Board.fig");
        let archived = Banner {
            active: false,
            ..active
        };
        assert!(
            archived.text().contains("merged or archived"),
            "{}",
            archived.text()
        );
    }

    #[test]
    fn a_file_without_that_branch_has_no_banner() {
        let session = Session::new();
        let uid = session.ds().expect("a document").uid;
        assert!(Banner::for_branch(&session, uid, "nope").is_none());
        assert!(
            Banner::for_branch(&session, uid + 1, "nope").is_none(),
            "no such file"
        );
    }
}
