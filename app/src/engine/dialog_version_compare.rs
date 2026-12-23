//! Comparing two versions of the file (`version.compare`): two saved versions, or a saved
//! version and the current file, with Dev Mode's compare pieces. The frame of the chosen (or
//! first) changed layer is shown in both versions, side by side or one over the other with a
//! slider, its changed layers outlined, next to the list of every changed layer and its property
//! changes. The two versions are picked at the bottom. Nothing is edited. Opened from a version's
//! menu in the version history panel.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/version_compare.rs`. The model is the
//! reference's: the open view, what it compared and the page or frame its images show. The
//! window is a GPUI element.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::branches;
use figcraft_engine::devcompare::{compare_docs, ChangeKind, Comparison};
use figcraft_engine::Session;
use gpui::{
    div, img, px, rgb, AnyElement, AppContext, Bounds, Context, InteractiveElement, IntoElement,
    ParentElement, Pixels, Point as GPoint, SharedString, StatefulInteractiveElement, Styled,
    Window,
};
use gpui_component::Selectable as _;
use serde_json::Value;

use super::dialog_branch::frame_of;
use super::i18n::{tr, trn};
use super::panel_dev_compare::{kind_color, Mode, Shot};
use crate::engine::ui::{self, Tone};
use crate::theme;

/// The open compare window. A side is a saved version's id, or `None` for the current file.
pub struct CompareView {
    pub from: Option<String>,
    pub to: Option<String>,
    pub mode: Mode,
    /// Where the overlay slider is (0 = all `to`, 1 = all `from`).
    pub split: f32,
    /// The layer whose frame the images show.
    selected: Option<NodeId>,
    /// The saved versions the pickers list, newest first.
    pub versions: Vec<VersionRow>,
    /// The designs there are to compare, by id, and the one on screen.
    designs: BTreeMap<String, Arc<Document>>,
    current: Option<Arc<Document>>,
    /// The comparison shown, when both sides could be read.
    pub comparison: Option<Comparison>,
    /// The frame the images show, and its renderings in the `from` and `to` documents.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
}

impl CompareView {
    /// A comparison of `from` against `to`, both `None` for the current file.
    pub fn new(from: Option<String>, to: Option<String>) -> Self {
        Self {
            from,
            to,
            mode: Mode::default(),
            split: 0.5,
            selected: None,
            versions: Vec::new(),
            designs: BTreeMap::new(),
            current: None,
            comparison: None,
            shots: None,
        }
    }

    /// Compare `a` against `b` and work out the frame the images show: the chosen layer's
    /// frame (or page), else the first changed layer's, else the first added or removed page,
    /// rendered in both documents with the changed layers marked.
    pub fn compared(&mut self, a: &Document, b: &Document) {
        let cmp = compare_docs(a, b);
        let target = self.selected.or_else(|| {
            cmp.changes
                .iter()
                .find(|change| change.depth > 0)
                .or(cmp.changes.first())
                .map(|change| change.id)
        });
        let shown = target.and_then(|id| subject(a, b, id));
        self.shots = shown.map(|frame| {
            let marks = |doc: &Document, old: bool| {
                cmp.changes
                    .iter()
                    .filter(|c| {
                        c.depth > 0
                            && (c.change == ChangeKind::Removed) == old
                            && inside(doc, c.id, frame)
                    })
                    .map(|c| (c.id, c.change))
                    .collect::<Vec<_>>()
            };
            (
                frame,
                Shot::new(a, frame, marks(a, true).into_iter()),
                Shot::new(b, frame, marks(b, false).into_iter()),
            )
        });
        self.comparison = Some(cmp);
    }

    /// The view [`requested`](Self::requested), with the file's versions and branches to pick
    /// from and the two sides drawn.
    pub fn open(session: &Session, data: &Value) -> Self {
        let mut view = Self::requested(data);
        let Ok(front) = session.ds() else {
            return view;
        };
        view.current = Some(Arc::clone(front.document_itself()));
        let main = front
            .branch_of
            .as_ref()
            .map_or(front.uid, |(main, _)| *main);
        if let Some(main) = session.docs.iter().find(|ds| ds.uid == main) {
            if main.uid != front.uid {
                view.add("main", "Main", 0, Arc::clone(main.document_itself()));
            }
        }
        for branch in branches::current(session, main) {
            let name = format!("Branch: {}", branch.name);
            view.add(&branch.id, &name, branch.time, branch.head);
        }
        for version in front.versions.iter().rev() {
            if let Ok(design) = version.document() {
                view.add(&version.id, &version.name, version.time, design);
            }
        }
        view.refresh();
        view
    }

    fn add(&mut self, id: &str, name: &str, time: u64, design: Arc<Document>) {
        self.versions.push((id.to_owned(), name.to_owned(), time));
        self.designs.insert(id.to_owned(), design);
    }

    /// Compare and draw the two sides as they are picked now.
    fn refresh(&mut self) {
        let side = |id: &Option<String>| match id {
            Some(id) => self.designs.get(id).cloned(),
            None => self.current.clone(),
        };
        if let (Some(from), Some(to)) = (side(&self.from), side(&self.to)) {
            self.compared(&from, &to);
        }
    }

    /// The frame the images show, and its two renderings.
    pub fn shots(&self) -> Option<&(NodeId, Option<Shot>, Option<Shot>)> {
        self.shots.as_ref()
    }

    /// The view `version.compare {show}` (or `ui.set`) asks for: `data` holds the `from` and
    /// `to` version ids (null: the current file).
    pub fn requested(data: &Value) -> Self {
        let side = |key: &str| {
            data.get(key)
                .and_then(Value::as_str)
                .filter(|side| *side != "current")
                .map(str::to_string)
        };
        Self::new(side("from"), side("to"))
    }
}

/// A saved version as the pickers list it: (id, name, when).
pub type VersionRow = (String, String, u64);

/// What the window asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Show this layer's frame.
    Show(NodeId),
    /// Compare this version on the `from` side (`None`: the current file).
    From(Option<String>),
    /// Compare this version on the `to` side.
    To(Option<String>),
    /// Close the window.
    Close,
}

/// What the images show for changed layer `id`: the whole page when it is a page, else the
/// top-level layer it is in (in the newer document `b`, or else the older `a`).
pub fn subject(a: &Document, b: &Document, id: NodeId) -> Option<NodeId> {
    if [a, b]
        .iter()
        .any(|doc| doc.node(id).is_some_and(figcraft_doc::Node::is_page))
    {
        return Some(id);
    }
    frame_of(b, id).or_else(|| frame_of(a, id))
}

/// Layer `id` is in `subject` (and isn't it).
pub fn inside(doc: &Document, id: NodeId, subject: NodeId) -> bool {
    let mut cur = id;
    for _ in 0..10_000 {
        match doc.node(cur).and_then(|node| node.parent) {
            Some(parent) if parent == subject => return true,
            Some(parent) => cur = parent,
            None => return false,
        }
    }
    false
}

/// How many layers changed, and how.
pub fn summary(cmp: &Comparison) -> String {
    if cmp.changes.is_empty() {
        return tr("No changes").to_owned();
    }
    let parts: Vec<String> = [
        (cmp.modified, "{n} changed"),
        (cmp.added, "{n} added"),
        (cmp.removed, "{n} removed"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, key)| trn(key, *n, &[]))
    .collect();
    trn(
        "{n} layers · {parts}",
        cmp.changes.len(),
        &[("parts", &parts.join(", "))],
    )
}

// ═══════════════════════════════════════════════════════════════════════════
// The window
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the compare window must be able to do.
pub trait VersionCompareHost: Sized + 'static {
    /// Close the window.
    fn close_version_compare(&mut self, cx: &mut Context<Self>);
}

/// The shared state a surface holds for the window.
pub type VersionCompareHandle = Rc<RefCell<CompareView>>;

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

/// One line of muted label text.
fn label(text: &str) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text.to_owned())
        .into_any_element()
}

/// The name a side shows: the version's, or the current file.
fn side_name(versions: &[VersionRow], side: Option<&str>) -> String {
    side.and_then(|id| versions.iter().find(|(version, ..)| version == id))
        .map_or_else(
            || tr("Current version").to_owned(),
            |(_, name, _)| name.clone(),
        )
}

/// Where a version is drawn: its top-left and the screen points per page unit.
#[derive(Clone, Copy)]
struct Place {
    /// Top-left, in the image area's coordinates.
    min: (f32, f32),
    /// Screen points per page unit.
    scale: f32,
}

impl Place {
    /// A `size` (page units) fitted and centred in `r` (x, y, width, height), at most 200%.
    fn fit(r: (f32, f32, f32, f32), size: (f32, f32)) -> Self {
        let scale = (r.2 / size.0).min(r.3 / size.1).clamp(1e-3, 2.0);
        let w = size.0 * scale;
        let h = size.1 * scale;
        Self {
            min: (r.0 + (r.2 - w) / 2.0, r.1 + (r.3 - h) / 2.0),
            scale,
        }
    }

    /// Page point → screen, for `shot`.
    fn at(self, shot: &Shot, x: f64, y: f64) -> (f32, f32) {
        let (x0, y0, ..) = shot.area();
        (
            self.min.0 + (x - x0) as f32 * self.scale,
            self.min.1 + (y - y0) as f32 * self.scale,
        )
    }
}

/// The room one design has in the compare and review windows, and how wide those are.
pub(crate) const PANE: (f32, f32) = (500.0, 420.0);
pub(crate) const WINDOW: f32 = PANE.0 * 2.0 + 16.0 + 28.0;

/// The shot's image, or an empty box of its size when it has none.
fn image_element(shot: &Shot, w: f32, h: f32) -> AnyElement {
    match shot.image() {
        Some(image) => img(Arc::clone(image)).w(px(w)).h(px(h)).into_any_element(),
        None => div()
            .w(px(w))
            .h(px(h))
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .into_any_element(),
    }
}

/// The changed layers of `shot`, outlined where they are on the image.
fn outlines(shot: &Shot, place: Place, side: &'static str) -> AnyElement {
    let mut out = div()
        .id(SharedString::from(format!(
            "version-compare-outlines-{side}"
        )))
        .debug_selector(move || format!("version-compare-outlines-{side}"))
        .absolute()
        .left(px(0.0))
        .top(px(0.0))
        .size_full();
    for (id, kind, b) in shot.boxes() {
        let a = place.at(shot, b.0, b.1);
        let z = place.at(shot, b.2, b.3);
        out = out.child(
            div()
                .id(SharedString::from(format!(
                    "version-outline-{side}-{}",
                    id.0
                )))
                .debug_selector(move || format!("version-outline-{side}-{}", id.0))
                .absolute()
                .left(px(a.0.min(z.0)))
                .top(px(a.1.min(z.1)))
                .w(px((a.0 - z.0).abs()))
                .h(px((a.1 - z.1).abs()))
                .border_1()
                .border_color(rgb(kind_color(*kind))),
        );
    }
    out.into_any_element()
}

/// One version's image, fitted into a pane, with its label and its outlined layers.
fn pane(shot: &Shot, label: &str, side: &'static str) -> AnyElement {
    let (w, h) = shot.size();
    let scale = (PANE.0 / w).min(PANE.1 / h).min(2.0);
    let (w, h) = (w * scale, h * scale);
    let place = Place::fit((0.0, 0.0, w, h), shot.size());
    div()
        .id(SharedString::from(format!("version-compare-image-{side}")))
        .debug_selector(move || format!("version-compare-image-{side}"))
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
        .child(
            div()
                .relative()
                .w(px(w))
                .h(px(h))
                .child(image_element(shot, w, h))
                .child(outlines(shot, place, side)),
        )
        .into_any_element()
}

/// A drag's own preview: the split rail draws none, so it is empty.
pub(crate) struct SplitGhost;

impl gpui::Render for SplitGhost {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Where a pointer at `position` sets the split: its share of `bounds`' width, kept in
/// `0..=1` (a rail with no width keeps the middle). Shared with the branch review's split.
pub(crate) fn split_at(bounds: Bounds<Pixels>, position: GPoint<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    if width <= 0.0 {
        return 0.5;
    }
    ((f32::from(position.x) - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

/// The two versions over each other: `to` whole, `from` left of the split, a line between.
fn overlay<T: VersionCompareHost>(
    from: &Shot,
    to: &Shot,
    split: f32,
    state: &VersionCompareHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let (w, h) = to.size();
    let scale = ((PANE.0 * 2.0) / w).min(PANE.1 / h).min(2.0);
    let (w, h) = (w * scale, h * scale);
    let split = split.clamp(0.0, 1.0);
    let stack = div()
        .id("version-compare-overlay")
        .debug_selector(|| "version-compare-overlay".to_owned())
        .relative()
        .w(px(w))
        .h(px(h))
        .child(image_element(to, w, h))
        .child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(0.0))
                .w(px(w * split))
                .h(px(h))
                .overflow_hidden()
                .child(image_element(from, w, h)),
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
    // The split: a segmented rail, and a drag along it for anything between the segments.
    let drag_state = Rc::clone(state);
    let drag_entity = cx.entity();
    let drag_ghost = cx.new(|_| SplitGhost);
    let mut rail = div()
        .id("version-compare-split")
        .debug_selector(|| "version-compare-split".to_owned())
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
                .id(SharedString::from(format!("version-compare-split-{i}")))
                .debug_selector(move || format!("version-compare-split-{i}"))
                .flex_1()
                .h(px(6.0))
                .rounded_full()
                .bg(rgb(if chosen {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().border
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    state.borrow_mut().split = at;
                    cx.notify();
                })),
        );
    }
    swiftui_rs::prelude::VStack::new()
        .spacing(4.0)
        .stretch()
        .child(stack)
        .child(rail)
        .into_any_element()
}

/// A side the comparison has no rendering of: its label and an empty box.
fn missing(label: &str, selector: &'static str) -> AnyElement {
    div()
        .id(selector)
        .debug_selector(move || selector.to_owned())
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
                .w(px(PANE.0))
                .h(px(PANE.1))
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Not in this version"),
        )
        .into_any_element()
}

/// A version picker's rows: "Current version" and each saved version, with the chosen one
/// checked. Picking a row hands it to `set` on the shared view.
fn picker_options<T: VersionCompareHost>(
    state: &VersionCompareHandle,
    versions: &[VersionRow],
    chosen: Option<&str>,
    set: impl Fn(&mut CompareView, Option<String>) + 'static,
) -> Vec<ui::MenuOption<T>> {
    let set = Rc::new(set);
    let current = Rc::clone(state);
    let set_current = Rc::clone(&set);
    let mut options = vec![ui::option(
        "version-option-0",
        "Current version",
        move |_: &mut T, cx| {
            let mut view = current.borrow_mut();
            set_current(&mut view, None);
            view.refresh();
            cx.notify();
        },
    )
    .checked(chosen.is_none())];
    for (index, (id, name, _)) in versions.iter().enumerate() {
        let shared = Rc::clone(state);
        let set_side = Rc::clone(&set);
        let chosen_id = id.clone();
        options.push(
            ui::option(
                format!("version-option-{}", index + 1),
                name.clone(),
                move |_: &mut T, cx| {
                    let mut view = shared.borrow_mut();
                    set_side(&mut view, Some(chosen_id.clone()));
                    view.refresh();
                    cx.notify();
                },
            )
            .checked(chosen == Some(id.as_str())),
        );
    }
    options
}

/// Side by side, or over each other with a slider.
fn mode_row<T: VersionCompareHost>(
    mode: Mode,
    state: &VersionCompareHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let modes = [Mode::SideBySide, Mode::Overlay];
    let next = Rc::clone(state);
    let mut group = gpui_component::button::ButtonGroup::new("version-compare-mode").on_click(
        cx.listener(move |_: &mut T, picked: &Vec<usize>, _, cx| {
            if let Some(&index) = picked.last() {
                next.borrow_mut().mode = modes[index];
                cx.notify();
            }
        }),
    );
    for m in modes {
        let button = ui::button(
            format!("version-mode-{}", m.label()),
            m.label(),
            Tone::Quiet,
        );
        group = group.child(button.selected(mode == m));
    }
    div().flex().child(group).into_any_element()
}

/// The compare window: the two designs, the changed layers, the two pickers and Close.
///
/// A difference is shown, not described: the pictures are the window, and the list only says which
/// layers to look at.
pub fn version_compare_dialog<T: VersionCompareHost>(
    state: &VersionCompareHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let view = state.borrow();
    let from_name = side_name(&view.versions, view.from.as_deref());
    let to_name = side_name(&view.versions, view.to.as_deref());

    let summary_line = view
        .comparison
        .as_ref()
        .map_or_else(|| tr("This version can't be read.").to_owned(), summary);
    let mut list = div()
        .id("version-compare-list")
        .debug_selector(|| "version-compare-list".to_owned())
        .flex()
        .flex_col()
        .max_h(px(200.0))
        .overflow_y_scroll()
        .child(
            div()
                .px(px(16.0))
                .py_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(summary_line),
        );
    if let Some(cmp) = &view.comparison {
        let mut layers = div().flex().flex_wrap().gap(px(6.0)).px(px(16.0)).py_1();
        for change in &cmp.changes {
            let chosen = view.selected == Some(change.id);
            let id = change.id;
            let pick_state = Rc::clone(state);
            layers = layers.child(
                div()
                    .id(SharedString::from(format!("version-change-{}", id.0)))
                    .debug_selector(move || format!("version-change-{}", id.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .h(px(24.0))
                    .rounded_full()
                    .bg(rgb(if chosen {
                        theme::tokens_now().selected_row
                    } else {
                        theme::tokens_now().bg
                    }))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(
                        div()
                            .size(px(6.0))
                            .rounded_full()
                            .bg(rgb(kind_color(change.change))),
                    )
                    .child(change.name.clone())
                    .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                        let mut view = pick_state.borrow_mut();
                        view.selected = Some(id);
                        view.refresh();
                        cx.notify();
                    })),
            );
        }
        list = list.child(layers);
        if cmp.truncated {
            list = list.child(note(&format!(
                "Only the first {} changed layers are listed.",
                figcraft_engine::devcompare::MAX_CHANGES
            )));
        }
    }

    let from_dropdown = ui::dropdown(
        "version-compare-from",
        from_name.clone(),
        picker_options(state, &view.versions, view.from.as_deref(), |view, side| {
            view.from = side;
        }),
        cx,
    );
    let to_dropdown = ui::dropdown(
        "version-compare-to",
        to_name.clone(),
        picker_options(state, &view.versions, view.to.as_deref(), |view, side| {
            view.to = side;
        }),
        cx,
    );
    let close = |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.close_version_compare(cx);
    };

    div()
        .id("version-compare-window")
        .debug_selector(|| "version-compare-window".to_owned())
        .flex()
        .flex_col()
        .w(px(WINDOW))
        .gap(px(8.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child("Compare"),
        )
        .child(mode_row(view.mode, state, cx))
        .child(match view.shots.as_ref() {
            Some((_, Some(from), Some(to))) if view.mode == Mode::Overlay => {
                let both = overlay(from, to, view.split, state, cx);
                div().flex().justify_center().child(both).into_any_element()
            }
            Some((_, Some(from), Some(to))) => div()
                .flex()
                .items_start()
                .gap_4()
                .child(pane(from, &from_name, "from"))
                .child(pane(to, &to_name, "to"))
                .into_any_element(),
            Some((_, from, to)) if from.is_some() || to.is_some() => {
                let mut row = div().flex().items_start().gap_4();
                match from {
                    Some(shot) => row = row.child(pane(shot, &from_name, "from")),
                    None => row = row.child(missing(&from_name, "version-compare-image-from")),
                }
                match to {
                    Some(shot) => row = row.child(pane(shot, &to_name, "to")),
                    None => row = row.child(missing(&to_name, "version-compare-image-to")),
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
                    swiftui_rs::prelude::HStack::new()
                        .spacing(8.0)
                        .overflow_visible()
                        .child(label("From"))
                        .child(div().w(px(170.0)).child(from_dropdown))
                        .child(label("To"))
                        .child(div().w(px(170.0)).child(to_dropdown)),
                )
                .child(ui::action(
                    "version-compare-close",
                    "Close",
                    Tone::Quiet,
                    Some(close),
                    cx,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;
    use serde_json::json;

    fn doc_with_frame() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new("compare");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let layer = doc
            .create(frame, NodeKind::Rectangle, "Rect", 10.0, 10.0, 10.0, 10.0)
            .expect("a layer");
        (doc, frame, layer)
    }

    #[test]
    fn a_request_reads_the_two_sides() {
        let view = CompareView::requested(&json!({"from": "v1", "to": "v2"}));
        assert_eq!(view.from.as_deref(), Some("v1"));
        assert_eq!(view.to.as_deref(), Some("v2"));
        let view = CompareView::requested(&json!({"from": "current", "to": null}));
        assert_eq!(view.from, None, "the current file is no version id");
        assert_eq!(view.to, None);
    }

    #[test]
    fn a_layer_shows_its_frame_and_a_page_shows_itself() {
        let (doc, frame, layer) = doc_with_frame();
        let other = Document::new("other");
        assert_eq!(subject(&doc, &other, layer), Some(frame), "found in `a`");
        assert_eq!(subject(&other, &doc, layer), Some(frame), "found in `b`");
        let page = doc.pages[0];
        assert_eq!(
            subject(&doc, &other, page),
            Some(page),
            "a page is its own subject"
        );
        assert_eq!(subject(&doc, &other, NodeId(9999)), None);
    }

    #[test]
    fn inside_walks_to_the_subject_but_not_through_it() {
        let (doc, frame, layer) = doc_with_frame();
        assert!(inside(&doc, layer, frame));
        assert!(!inside(&doc, frame, frame), "a frame is not inside itself");
        assert!(
            inside(&doc, layer, doc.pages[0]),
            "the page holds the frame"
        );
        assert!(!inside(&doc, NodeId(9999), frame));
    }

    #[test]
    fn no_changes_says_so() {
        let a = Document::new("a");
        let b = Document::new("b");
        assert_eq!(
            summary(&figcraft_engine::devcompare::compare_docs(&a, &b)),
            "No changes"
        );
    }

    // ── The window, in a real window ─────────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext};

    /// A surface for the window to live on.
    struct Host {
        state: VersionCompareHandle,
        closed: Rc<RefCell<bool>>,
    }

    impl Host {
        fn new(view: CompareView) -> Self {
            Self {
                state: Rc::new(RefCell::new(view)),
                closed: Rc::new(RefCell::new(false)),
            }
        }
    }

    impl VersionCompareHost for Host {
        fn close_version_compare(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            version_compare_dialog(&self.state, cx)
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

    /// Two documents that differ by one added layer.
    fn two_documents() -> (Document, Document) {
        let a = Document::new("a");
        let mut b = Document::new("b");
        let page = b.pages[0];
        b.create(page, NodeKind::Rectangle, "Rect", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        (a, b)
    }

    #[test]
    fn a_pointer_sets_the_split_by_its_share_of_the_rail() {
        let bounds = Bounds::new(
            gpui::point(px(10.0), px(0.0)),
            gpui::size(px(200.0), px(10.0)),
        );
        assert!((split_at(bounds, gpui::point(px(110.0), px(5.0))) - 0.5).abs() < 1e-6);
        assert_eq!(
            split_at(bounds, gpui::point(px(0.0), px(5.0))),
            0.0,
            "past the left end"
        );
        assert_eq!(
            split_at(bounds, gpui::point(px(300.0), px(5.0))),
            1.0,
            "past the right end"
        );
        let empty = Bounds::new(gpui::point(px(0.0), px(0.0)), gpui::size(px(0.0), px(10.0)));
        assert_eq!(
            split_at(empty, gpui::point(px(1.0), px(1.0))),
            0.5,
            "a rail with no width keeps the middle"
        );
    }

    #[gpui::test]
    fn the_window_lists_the_changes_and_closes(cx: &mut gpui::TestAppContext) {
        let (a, b) = two_documents();
        let mut view = CompareView::new(None, None);
        view.compared(&a, &b);
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new(view));
        draw(&root, window);
        assert!(window.debug_bounds("version-compare-list").is_some());
        assert!(
            window.debug_bounds("version-compare-image-to").is_some(),
            "the added layer renders in the newer version"
        );
        assert!(
            window.debug_bounds("version-compare-image-from").is_some(),
            "the older version shows the missing side"
        );
        assert!(
            window.debug_bounds("version-compare-outlines-to").is_some(),
            "the added layer is outlined in the newer version"
        );
        click(window, "version-compare-close");
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }

    /// Two documents with the same layer, renamed in the newer one: it exists on both sides.
    fn changed_documents() -> (Document, Document) {
        let mut a = Document::new("a");
        let mut b = Document::new("b");
        let page_a = a.pages[0];
        a.create(page_a, NodeKind::Rectangle, "Rect", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        let page_b = b.pages[0];
        let rect = b
            .create(page_b, NodeKind::Rectangle, "Rect", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        b.node_mut(rect).expect("the layer").name = "Renamed".to_owned();
        (a, b)
    }

    #[gpui::test]
    fn the_overlay_mode_draws_both_versions_over_each_other(cx: &mut gpui::TestAppContext) {
        let (a, b) = changed_documents();
        let mut view = CompareView::new(None, None);
        view.compared(&a, &b);
        view.mode = Mode::Overlay;
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new(view));
        draw(&root, window);
        assert!(
            window.debug_bounds("version-compare-overlay").is_some(),
            "both versions are drawn in one place"
        );
        click(window, "version-compare-split-3");
        assert!(
            (root.read_with(cx, |host, _| host.state.borrow().split) - 0.3).abs() < 1e-6,
            "a segment sets the split"
        );
    }

    #[gpui::test]
    fn a_picker_chooses_a_version(cx: &mut gpui::TestAppContext) {
        let mut view = CompareView::new(None, None);
        view.versions = vec![("v1".to_owned(), "Version 1".to_owned(), 0)];
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new(view));
        draw(&root, window);
        click(window, "version-compare-from");
        // An open popover redraws through the root, not a fresh window.draw.
        root.update(window, |_, cx| cx.notify());
        window.run_until_parked();
        click(window, "version-option-1");
        assert_eq!(
            root.read_with(cx, |host, _| host.state.borrow().from.clone()),
            Some("v1".to_owned())
        );
    }
}
