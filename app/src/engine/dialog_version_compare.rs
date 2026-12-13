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
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::devcompare::{compare_docs, ChangeKind, Comparison};
use gpui::{
    div, img, px, rgb, AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use serde_json::Value;

use super::dialog_branch::frame_of;
use super::i18n::{tr, trn};
use super::panel_dev_compare::{kind_color, Mode, Shot};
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
    hovered: Option<NodeId>,
    cache: Option<Cached>,
    /// The saved versions the pickers list, newest first.
    pub versions: Vec<VersionRow>,
    /// The comparison shown, when both sides could be read.
    pub comparison: Option<Comparison>,
    /// The frame the images show, and its renderings in the `from` and `to` documents.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
    /// Which version picker's menu is open.
    picker: Option<Picker>,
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
            hovered: None,
            cache: None,
            versions: Vec::new(),
            comparison: None,
            shots: None,
            picker: None,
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

/// What the window shows, built for one pair of versions (and one state of the current file).
struct Cached {
    from: Option<String>,
    to: Option<String>,
    /// The two documents compared; `None` when a version can't be read.
    docs: Option<[Arc<Document>; 2]>,
    cmp: Option<Comparison>,
    /// The frame the shots show, and its renderings in the `from` and `to` documents.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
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

/// Which version picker's menu is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picker {
    From,
    To,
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

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// A secondary action.
    Quiet,
    /// The window's main action.
    Primary,
}

/// One small text button: quiet until hovered, dimmed when it has no action.
fn button<T: VersionCompareHost>(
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
            theme::TEXT
        } else {
            theme::TEXT_MUTED
        }))
        .bg(rgb(match tone {
            Tone::Quiet => theme::SURFACE_RAISED,
            Tone::Primary => theme::ACCENT_WASH,
        }))
        .child(label.to_owned());
    if let Some(on_click) = on_click {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
            .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)));
    }
    out
}

/// One line of muted text.
fn note(text: &str) -> AnyElement {
    div()
        .px(px(16.0))
        .py_1()
        .text_xs()
        .text_color(rgb(theme::TEXT_MUTED))
        .child(text.to_owned())
        .into_any_element()
}

/// One line of muted label text.
fn label(text: &str) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(theme::TEXT_SECONDARY))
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

/// One version's image, fitted into a pane, with its label.
fn pane(shot: &Shot, label: &str, selector: &'static str) -> AnyElement {
    let (w, h) = shot.size();
    let scale = (240.0 / w).min(180.0 / h).min(2.0);
    let content = match shot.image() {
        Some(image) => img(Arc::clone(image))
            .w(px(w * scale))
            .h(px(h * scale))
            .into_any_element(),
        None => div()
            .w(px(w * scale))
            .h(px(h * scale))
            .bg(rgb(theme::WINDOW))
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .into_any_element(),
    };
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
                .text_color(rgb(theme::TEXT_SECONDARY))
                .child(label.to_owned()),
        )
        .child(content)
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
                .text_color(rgb(theme::TEXT_MUTED))
                .child(label.to_owned()),
        )
        .child(
            div()
                .w(px(240.0))
                .h(px(180.0))
                .bg(rgb(theme::WINDOW))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme::TEXT_MUTED))
                .child("Not in this version"),
        )
        .into_any_element()
}

/// One row of a picker's menu.
fn option<T: VersionCompareHost>(
    index: usize,
    text: &str,
    chosen: bool,
    on_click: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(SharedString::from(format!("version-option-{index}")))
        .debug_selector(move || format!("version-option-{index}"))
        .px_2()
        .py_1()
        .text_xs()
        .text_color(rgb(if chosen {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
        .child(text.to_owned())
        .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)))
}

/// The compare window: the summary, every changed layer with its properties,
/// the two version pickers and Close.
///
/// The side-by-side renderings are not drawn yet: they need a public
/// constructor for Dev Mode's [`Shot`].
pub fn version_compare_dialog<T: VersionCompareHost>(
    state: &VersionCompareHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let view = state.borrow();
    let from_name = side_name(&view.versions, view.from.as_deref());
    let to_name = side_name(&view.versions, view.to.as_deref());
    let picker = view.picker;

    let summary_line = view
        .comparison
        .as_ref()
        .map_or_else(|| tr("This version can't be read.").to_owned(), summary);
    let mut list = div()
        .id("version-compare-list")
        .debug_selector(|| "version-compare-list".to_owned())
        .flex()
        .flex_col()
        .max_h(px(420.0))
        .overflow_y_scroll()
        .child(
            div()
                .px(px(16.0))
                .py_1()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::TEXT))
                .child(summary_line),
        );
    if let Some(cmp) = &view.comparison {
        for change in &cmp.changes {
            let depth = change.depth.saturating_sub(1);
            let chosen = view.selected == Some(change.id);
            let id = change.id;
            let pick_state = Rc::clone(state);
            list = list.child(
                div()
                    .id(SharedString::from(format!("version-change-{}", id.0)))
                    .debug_selector(move || format!("version-change-{}", id.0))
                    .px(px(16.0))
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .text_color(rgb(if chosen {
                        theme::TEXT
                    } else {
                        theme::TEXT_SECONDARY
                    }))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(rgb(kind_color(change.change))),
                    )
                    .child(format!("{}{}", "  ".repeat(depth), change.name))
                    .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                        pick_state.borrow_mut().selected = Some(id);
                        cx.notify();
                    })),
            );
            for line in &change.properties {
                list = list.child(
                    div()
                        .pl(px(28.0))
                        .text_xs()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(line.text.clone()),
                );
            }
        }
        if cmp.truncated {
            list = list.child(note(&format!(
                "Only the first {} changed layers are listed.",
                figcraft_engine::devcompare::MAX_CHANGES
            )));
        }
    }

    let mut menu = picker.map(|which| {
        let chosen = match which {
            Picker::From => view.from.is_none(),
            Picker::To => view.to.is_none(),
        };
        let current_state = Rc::clone(state);
        let mut menu = div()
            .id("version-compare-menu")
            .debug_selector(|| "version-compare-menu".to_owned())
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER_SOFT))
            .bg(rgb(theme::SURFACE_RAISED))
            .child(option(
                0,
                "Current version",
                chosen,
                move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                    let mut view = current_state.borrow_mut();
                    match which {
                        Picker::From => view.from = None,
                        Picker::To => view.to = None,
                    }
                    view.picker = None;
                    cx.notify();
                },
                cx,
            ));
        for (index, (id, name, _)) in view.versions.iter().enumerate() {
            let chosen = match which {
                Picker::From => view.from.as_deref() == Some(id.as_str()),
                Picker::To => view.to.as_deref() == Some(id.as_str()),
            };
            let option_state = Rc::clone(state);
            let chosen_id = id.clone();
            menu = menu.child(option(
                index + 1,
                name,
                chosen,
                move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                    let mut view = option_state.borrow_mut();
                    match which {
                        Picker::From => view.from = Some(chosen_id.clone()),
                        Picker::To => view.to = Some(chosen_id.clone()),
                    }
                    view.picker = None;
                    cx.notify();
                },
                cx,
            ));
        }
        menu
    });

    let open_picker = |which: Picker| {
        let state = Rc::clone(state);
        move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            let mut view = state.borrow_mut();
            view.picker = if view.picker == Some(which) {
                None
            } else {
                Some(which)
            };
            cx.notify();
        }
    };
    let close = |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.close_version_compare(cx);
    };

    div()
        .id("version-compare-window")
        .debug_selector(|| "version-compare-window".to_owned())
        .flex()
        .flex_col()
        .w(px(560.0))
        .gap(px(8.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::SURFACE))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::TEXT))
                .child("Compare versions"),
        )
        .child(match view.shots.as_ref() {
            Some((_, Some(from), Some(to))) => div()
                .flex()
                .items_start()
                .gap_4()
                .child(pane(from, &from_name, "version-compare-image-from"))
                .child(pane(to, &to_name, "version-compare-image-to"))
                .into_any_element(),
            Some((_, from, to)) if from.is_some() || to.is_some() => {
                let mut row = div().flex().items_start().gap_4();
                match from {
                    Some(shot) => {
                        row = row.child(pane(shot, &from_name, "version-compare-image-from"))
                    }
                    None => row = row.child(missing(&from_name, "version-compare-image-from")),
                }
                match to {
                    Some(shot) => row = row.child(pane(shot, &to_name, "version-compare-image-to")),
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
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(label("From"))
                        .child(button(
                            "version-compare-from".into(),
                            &from_name,
                            Tone::Quiet,
                            Some(open_picker(Picker::From)),
                            cx,
                        ))
                        .child(label("To"))
                        .child(button(
                            "version-compare-to".into(),
                            &to_name,
                            Tone::Quiet,
                            Some(open_picker(Picker::To)),
                            cx,
                        )),
                )
                .child(button(
                    "version-compare-close".into(),
                    "Close",
                    Tone::Quiet,
                    Some(close),
                    cx,
                )),
        )
        .children(menu.take())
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

    #[gpui::test]
    fn the_window_lists_the_changes_and_closes(cx: &mut gpui::TestAppContext) {
        let (a, b) = two_documents();
        let mut view = CompareView::new(None, None);
        view.compared(&a, &b);
        let (root, window) = cx.add_window_view(|_, _| Host::new(view));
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
        click(window, "version-compare-close");
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }

    #[gpui::test]
    fn a_picker_chooses_a_version(cx: &mut gpui::TestAppContext) {
        let mut view = CompareView::new(None, None);
        view.versions = vec![("v1".to_owned(), "Version 1".to_owned(), 0)];
        let (root, window) = cx.add_window_view(|_, _| Host::new(view));
        draw(&root, window);
        click(window, "version-compare-from");
        draw(&root, window);
        click(window, "version-option-1");
        assert_eq!(
            root.read_with(cx, |host, _| host.state.borrow().from.clone()),
            Some("v1".to_owned())
        );
    }
}
